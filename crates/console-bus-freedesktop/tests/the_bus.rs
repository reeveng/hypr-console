//! The one thing the byte arrays cannot say: that a real bus agrees.
//!
//! Everything in `messages` is arithmetic and is tested against itself, which
//! proves the reader and the writer are the same opinion and proves nothing
//! about whether the opinion is right. A wire format is an agreement with
//! someone else, so this takes a name on the session bus that is actually
//! running, has `busctl` call it, and answers -- which puts a second
//! implementation on the other end of every byte in both directions.
//!
//! Where there is no session bus there is nothing to disagree with, and the
//! test says so and stops. That is a machine without a desktop rather than a
//! fault: the wire is still held by everything above.

use console_core_iteration::reject::*;
use std::error::Error;
use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;

use console_bus_freedesktop::connection::{Bus, ConnectionError, NameRequestResult, Receiver, Sender};
use console_bus_freedesktop::connection::{Effect, LocalBus};
use console_bus_freedesktop::messages::{Kind, Message, Value};
use console_device_external_programs::Program;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_operating_system::{run_shared, unix_stream};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};

const PATH: &str = "/console/Bus";

const HEARD: &str = "heard: hello";

fn bus() -> Result<Option<Bus>, ConnectionError> {
  match Bus::session().run(&mut LocalBus) {
    Ok(bus) => Ok(Some(bus)),
    Err(ConnectionError::Nowhere) => Ok(None),
    Err(why) => Err(why),
  }
}

struct ShutdownReceiver(UnixStream);

impl Drop for ShutdownReceiver {
  fn drop(&mut self) {
    let _closed = run_shared(unix_stream::close_direction(Shutdown::Both), &self.0);
  }
}

fn answering<Reply: Send + 'static>(
  bus: Bus,
  member: &'static str,
  respond: impl Fn(Message) -> Result<(Message, Reply), Never> + Send + 'static,
) -> io::Result<Fiber<ShutdownReceiver, Reply, ConnectionError>> {
  let Ok((receiver, sender)) = bus.split();
  let socket = run_shared(Receiver::shutdown_handle(), &receiver)?;

  LocalThreads::run(Fiber::start(ShutdownReceiver(socket), move || {
    let report = iterate(receiver, |mut listening| {
      let request = match Receiver::receive().run(&mut listening) {
        Ok(request) => request,
        Err(fault) => return Ok(Step::Halt(Err(fault))),
      };

      Ok(
        match (
          request.kind,
          request.member.as_deref().reject(|name| *name != member),
        ) {
          (Kind::Call, Some(_)) => {
            let Ok((answer, value)) = respond(request);
            let sent = run_shared(Sender::say(&answer), &sender);

            Step::Halt(sent.map(|_serial| value))
          }
          (Kind::Call, None) | (Kind::Answer | Kind::ErrorReply | Kind::Signal, _) => {
            Step::Again(listening)
          }
        },
      )
    });

    match report {
      Ok(Ok(value)) => Exit::Success(value),
      Ok(Err(fault)) => Exit::Failure(Cause::Fail(fault)),
      Err(_endless) => Exit::Failure(Cause::Fail(ConnectionError::Ended)),
    }
  }))
}

#[test]
fn a_name_taken_here_is_a_name_the_bus_says_we_have() -> Result<(), Box<dyn Error>> {
  let session = bus()?;

  let mut bus = match session {
    Some(bus_2) => bus_2,
    None => return Ok(()),
  };

  let Ok(unique) = bus.unique_name();
  let named = unique.to_string();

  assert!(
    named.starts_with(':'),
    "the bus named this connection {named:?}"
  );
  assert_eq!(
    Bus::request_name("console.Bus.Asked").run(&mut bus),
    Ok(NameRequestResult::PrimaryOwner)
  );

  let Ok(busctl) = Program::Busctl.name();
  let listing = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(busctl);
      prepared_command
    }
    .args(["--user", "list"]),
  )?;
  let listed = String::from_utf8(listing.stdout)?;

  assert!(
    listed.contains("console.Bus.Asked"),
    "the bus does not list the name we took"
  );

  Ok(())
}

#[test]
fn a_call_from_someone_else_is_read_and_the_answer_is_read_back() -> Result<(), Box<dyn Error>> {
  let session = bus()?;

  let mut bus = match session {
    Some(bus_2) => bus_2,
    None => return Ok(()),
  };

  assert_eq!(
    Bus::request_name("console.Bus.Answering").run(&mut bus),
    Ok(NameRequestResult::PrimaryOwner)
  );

  let worker = answering(bus, "Asked", |message| {
    let value = match message.values.first().map(Value::text) {
      Some(Ok(Some(value))) => value,
      Some(Ok(None)) | None => "",
    };
    let Ok(answer) = message.answering();
    let Ok(reply) = answer.carrying("s", vec![Value::Word(format!("heard: {value}"))]);

    Ok((reply, ()))
  })?;

  let Ok(busctl) = Program::Busctl.name();

  let called = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(busctl);
      prepared_command
    }
    .args([
      "--user",
      "call",
      "console.Bus.Answering",
      PATH,
      "console.Bus",
      "Asked",
      "s",
      "hello",
    ]),
  )?;

  let printed = String::from_utf8(called.stdout)?;
  let complained = String::from_utf8(called.stderr)?;

  assert!(called.status.success(), "busctl value: {complained}");
  assert!(printed.contains(HEARD), "busctl read back {printed:?}");

  match worker.join() {
    Exit::Success(()) => Ok(()),
    Exit::Failure(fault) => Err(Box::from(format!("answering the call went wrong: {fault}"))),
  }
}

#[test]
fn a_call_with_a_dictionary_in_it_arrives_whole() -> Result<(), Box<dyn Error>> {
  let session = bus()?;

  let mut bus = match session {
    Some(bus_2) => bus_2,
    None => return Ok(()),
  };

  assert_eq!(
    Bus::request_name("console.Bus.Hinted").run(&mut bus),
    Ok(NameRequestResult::PrimaryOwner)
  );

  let worker = answering(bus, "Hinted", |message| {
    let Ok(answer) = message.answering();
    let Ok(reply) = answer.carrying("", Vec::new());

    Ok((reply, message.values))
  })?;

  let Ok(busctl) = Program::Busctl.name();

  let called = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(busctl);
      prepared_command
    }
    .args([
      "--user",
      "call",
      "console.Bus.Hinted",
      PATH,
      "console.Bus",
      "Hinted",
      "sa{sv}i",
      "Console",
      "2",
      "urgency",
      "y",
      "2",
      "value",
      "i",
      "40",
      "7",
    ]),
  )?;

  let complained = String::from_utf8(called.stderr)?;
  assert!(called.status.success(), "busctl value: {complained}");

  let value = match worker.join() {
    Exit::Success(value) => value,
    Exit::Failure(fault) => {
      return Err(Box::from(format!("answering the call went wrong: {fault}")));
    }
  };

  let (console, hints, seven) = match value.as_slice() {
    [console, hints, seven] => (console, hints, seven),
    other => return Err(Box::from(format!("the call came back as {other:?}"))),
  };

  let Ok(listed) = hints.listed();
  let hints_2 = listed.ok_or(format!("the hints came back as {hints:?}"))?;

  assert_eq!(console.text(), Ok(Some("Console")));
  assert_eq!(seven, &Value::Signed32(7));
  assert_eq!(hints_2.len(), 2);

  let Ok(urgency) = prepare_urgency(hints_2);

  assert_eq!(urgency, Some(2));

  Ok(())
}

#[cfg(test)]
fn prepare_urgency(hints_2: &[Value]) -> Result<Option<i64>, Never> {
  let mut urgency = None;

  for hint in hints_2 {
    let Ok(pair) = hint.pair();

    let (name, value_2) = match pair {
      Some(pair_2) => pair_2,
      None => continue,
    };

    match name.text() {
      Ok(Some("urgency")) => {
        let Ok(counted) = value_2.counted();

        urgency = counted;
      }
      Ok(Some(_)) | Ok(None) => {}
    }
  }

  Ok(urgency)
}
