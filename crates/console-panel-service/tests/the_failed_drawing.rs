//! The real host must not acknowledge a frame when no compositor can draw it.
//! Each parallel host needs private socket paths, even within one test process.

use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_core_time::Duration;
use std::error::Error;
use std::io::{self, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use console_operating_system::program_lifetime::alongside;
use console_panel_user_interface::handoff::{self, Request};
use console_operating_system_waiting::clock::LiveClock;
use console_operating_system_waiting::{Schedule, until_some_handed_result};

fn check_host_replies(who: &str, expected: &[&str]) -> Result<(), Box<dyn Error>> {
  let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::private("panel"),
  )?;
  let Ok(here) = TemporaryPath::directory(folder, |_, fault| {
    console_core_logging::warn!("removing failed drawing fixture: {fault}")
  });
  let runtime = here.join("r");

  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::create_folders(runtime.join("console")),
  )?;

  let Ok(mut starting) =
    console_device_external_programs::command_for(env!("CARGO_BIN_EXE_console-panels"));
  starting
    .env("XDG_RUNTIME_DIR", &runtime)
    .env("HOME", &here)
    .env("XDG_STATE_HOME", here.join("state"))
    .env("WAYLAND_DISPLAY", here.join("missing-compositor"));

  let host = console_operating_system::Effect::run(alongside(), &mut starting)?;
  let mut stream = connect_to_host(&runtime.join("console"))?;
  send_request(&mut stream, who)?;
  let outcome = check_replies(stream, expected);
  drop(host);
  outcome
}

#[doc = "The primary listener binds before font discovery. The resident listener binds after it, when the host can start handling requests."]
fn connect_to_host(directory: &Path) -> Result<UnixStream, Box<dyn Error>> {
  let socket = directory.join(handoff::SOCKET);
  let mut ready = directory.join(handoff::RESIDENT_SOCKET);
  let Ok(patience) = Schedule::of(Duration::from_secs(30));
  let Ok(mut clock) = LiveClock::started();
  let connected = console_operating_system_waiting::Effect::run(
    until_some_handed_result(patience, &mut ready, |at| connect_if_ready(at, &socket)),
    &mut clock,
  )?;

  let stream = connected.ok_or("the panel listener did not become ready")?;
  stream.set_read_timeout(Some(Duration::from_secs(5)))?;

  Ok(stream)
}

fn connect_if_ready(ready: &Path, socket: &Path) -> io::Result<Option<UnixStream>> {
  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::metadata(ready),
  ) {
    Ok(_) => try_connect(socket),
    Err(fault) => match (fault.kind() == io::ErrorKind::NotFound, fault) {
      (true, _) => Ok(None),
      (false, other) => Err(other),
    },
  }
}

fn try_connect(at: &Path) -> io::Result<Option<UnixStream>> {
  use console_operating_system::unix_stream::{LocalSocket, connect};

  match LocalSocket::run(connect(at)) {
    Ok(stream) => Ok(Some(stream)),
    Err(fault) => match (
      fault.kind() == io::ErrorKind::NotFound,
      fault.kind() == io::ErrorKind::ConnectionRefused,
    ) {
      (true, _) | (false, true) => Ok(None),
      (false, false) => Err(fault),
    },
  }
}

fn send_request(stream: &mut UnixStream, who: &str) -> io::Result<()> {
  let request = Request {
    who: who.to_owned(),
    from: "test".to_string(),
    pressed: None,
    exec: Duration::ZERO,
    tells: None,
    arguments: Vec::new(),
  };
  let Ok(said) = handoff::serialize(&request);

  writeln!(stream, "{said}")
}

fn check_replies(stream: UnixStream, expected: &[&str]) -> Result<(), Box<dyn Error>> {
  let mut reading = BufReader::new(stream);
  let Ok(mut frame) = console_core_bounded_reads::Line::new(
    handoff::REQUEST_BYTES,
    console_core_bounded_reads::LineEnding::Required,
  );

  for milestone in expected {
    let arrived = console_core_bounded_reads::Effect::run(frame.read(), &mut reading)?;
    (arrived == Some(milestone.as_bytes()))
      .then_some(())
      .ok_or_else(|| io::Error::other(format!("expected {milestone:?}, received {arrived:?}")))?;
    let Ok(()) = frame.clear();
  }

  Ok(())
}

#[test]
fn an_accepted_request_that_cannot_draw_reports_failure_instead_of_drawn()
-> Result<(), Box<dyn Error>> {
  check_host_replies("calculator", &[handoff::ACCEPTED, handoff::FAILED])
}

#[test]
fn the_host_refuses_a_private_panel_before_accepting_a_stand_in() -> Result<(), Box<dyn Error>> {
  check_host_replies(handoff::CLIPBOARD, &[handoff::FAILED])
}
