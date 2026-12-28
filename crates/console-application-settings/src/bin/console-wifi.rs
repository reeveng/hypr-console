//! The machine, moved onto whichever of the Wi-Fi networks it knows is doing
//! better, or the Wi-Fi tab as a command.
//!
//!     console-wifi
//!     console-wifi on | off | list | scan | share
//!     console-wifi join NAME
//!     console-wifi join NAME -    (read one password line from a pipe)
//!     console-wifi forget NAME
//!
//! With no words this is the roaming daemon the unit starts. With words it is
//! the same requests the Wi-Fi tab makes.
//!
//! What decides is `console_application_settings::wifi::better`; this is the part that
//! needs a machine. It wakes when NetworkManager says a scan finished, reads
//! the list that scan left behind rather than asking for another -- a scan of
//! its own would be heard as the next scan finishing, and it would never stop
//! -- asks the driver how fast the link in use is receiving, and asks
//! NetworkManager to join the network the decision named.
//!
//! Nothing here waits on a clock. On a weak link the supplicant scans every
//! half minute by itself and on a strong one every few minutes, which is how
//! soon a network going bad is left and how soon a router walked up to is
//! noticed.
//!
//! What it remembers is the networks it left for being slow and how strong
//! they were then, for as long as it runs. That is what keeps a five gigahertz
//! network that is loud and slow from being joined at every scan.

use std::process::{ExitCode, ExitStatus, Output};
use std::sync::mpsc::sync_channel;

use console_application_settings::wifi::{self, DEVICES, IN_RANGE, KNOWN, Left, Receiving, Why};
use console_application_settings_network::command;
use console_core_external_programs::{Effect, LocalPrograms, Program, Programs};
use console_core_never::Never;
use console_events_client::again::{scanned, subscribe};
use console_events_client::subscription::{CallbackService, LocalSubscriptions};
use console_notifications_client::LocalNotifications;
use console_notifications_client::saying::{Delivery, journal};
use console_program_contract::EventGroup;

#[path = "console-wifi/roaming.rs"]
#[doc = "Uses no services."]
mod roaming;
use console_core_state_machine::SingleEffectMachine;
use roaming::{Request, Roaming, Scan, Work};

fn main() -> ExitCode {
  let Ok(words) = console_application_settings::command::arguments(std::env::args());
  let Ok(code) = chosen(&words);

  code
}

fn chosen(words: &[String]) -> Result<ExitCode, Never> {
  match words {
    [] => serve()
      .provide_with(
        LocalNotifications::acquire().map(|notices| (LocalSubscriptions, LocalPrograms, notices)),
      )
      .run(&mut ()),
    [_first, ..] => {
      console_core_arguments::run_main(&command::COMMAND, words, command::request, |request| {
        command::carry(&request).map(console_application_settings::command::Lines)
      })
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn serve<Events: CallbackService, Commands: Programs, Journal: Delivery>()
-> impl Effect<ExitCode, Never, (Events, Commands, Journal)> {
  |(events, programs, delivery): &mut (Events, Commands, Journal)| {
    listen(events, programs, delivery)
  }
}

fn listen<Events: CallbackService, Commands: Programs, Journal: Delivery>(
  events: &mut Events,
  programs: &mut Commands,
  delivery: &mut Journal,
) -> Result<ExitCode, Never> {
  let (say, heard) = sync_channel(1);
  let Ok(_subscription) = subscribe(&EventGroup::Wifi, scanned, say).run(events);
  let Ok(initial) = Roaming::initialize(&(), None);
  let mut state = initial.state;

  #[cfg_attr(
    dylint_lib = "explicit055_no_unbounded_loop",
    expect(
      explicit055_no_unbounded_loop,
      reason = "the Wi-Fi service receives until its event subscription disconnects; timers cannot trigger scans or cause the service to expire"
    )
  )]
  for () in heard.iter() {
    let Ok(next) = advance(state, programs, delivery);
    state = next;
  }

  eprintln!("the event pool stopped saying anything, so there is nothing left to wake for");

  Ok(ExitCode::FAILURE)
}

fn advance<Commands: Programs, Journal: Delivery>(
  state: roaming::State,
  programs: &mut Commands,
  delivery: &mut Journal,
) -> Result<roaming::State, Never> {
  let scan = Roaming::respond(state, Request::Scanned, 2, |work| {
    move |context: &mut (&mut Commands, &mut Journal)| perform_work(context, work)
  });
  let driven = scan.run(&mut (programs, delivery));

  Ok(match driven {
    Ok(next) => next,
    Err(pending) => {
      let Ok(reset) = Roaming::handle(pending.state, Request::Failed);

      reset.state
    }
  })
}

fn perform_work<Commands: Programs, Journal: Delivery>(
  context: &mut (&mut Commands, &mut Journal),
  work: Work,
) -> Result<Request, Never> {
  let reply = match work {
    Work::Inspect => look(context.0).map(Request::Observed),
    Work::Join(chosen) => join(chosen, context.0, context.1).map(|()| Request::Joined),
  };

  Ok(match reply {
    Ok(request) => request,
    Err(fault) => {
      eprintln!("{fault}");

      Request::Failed
    }
  })
}

#[derive(Debug)]
enum Unasked {
  Failed {
    asked: String,
    status: ExitStatus,
    said: String,
  },
  NotFound(&'static str, std::io::Error),
  InvalidText(String, std::string::FromUtf8Error),
}

impl std::fmt::Display for Unasked {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unasked::Failed {
        asked,
        status,
        said,
      } => write!(to, "{asked} said {status}: {said}"),
      Unasked::NotFound(program, fault) => write!(to, "no {program} to ask: {fault}"),
      Unasked::InvalidText(asked, fault) => write!(to, "{asked} returned invalid UTF-8: {fault}"),
    }
  }
}

impl std::error::Error for Unasked {}

fn look(programs: &mut impl Programs) -> Result<Scan, Unasked> {
  let in_range = run_output(Program::Nmcli, &IN_RANGE).run(programs)?;
  let known = run_output(Program::Nmcli, &KNOWN).run(programs)?;
  let devices = run_output(Program::Nmcli, &DEVICES).run(programs)?;

  let Ok(networks) = wifi::networks(&in_range);
  let Ok(saved) = wifi::saved(&known);
  let Ok(device) = wifi::wireless(&devices);
  let link = link_of(device, programs)?;

  Ok(Scan {
    networks,
    saved,
    link,
  })
}

fn link_of(device: Option<String>, programs: &mut impl Programs) -> Result<Receiving, Unasked> {
  match device {
    Some(device_2) => {
      let said = run_output(Program::Iw, &["dev", &device_2, "link"]).run(programs)?;
      let Ok(link) = wifi::receiving(&said);

      Ok(link)
    }
    None => Ok(Receiving::Unknown),
  }
}

fn join(
  chosen: wifi::Move,
  programs: &mut impl Programs,
  delivery: &mut impl Delivery,
) -> Result<(), Unasked> {
  let why = match chosen.why {
    Why::Weak => "it is weak",
    Why::Slow => "it is receiving at the slowest rate",
    Why::Near => "the faster band is strong here",
  };

  let Ok(()) = journal(&format!(
    "leaving {} at {}% for {} at {}%: {why}",
    chosen.from.name, chosen.from.signal, chosen.to.name, chosen.to.signal,
  ))
  .run(delivery);

  let _ =
    run_output(Program::Nmcli, &["connection", "up", "id", &chosen.to.name]).run(programs)?;

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
fn run_output<Dependency: Programs>(
  program: Program,
  words: &[&str],
) -> impl Effect<String, Unasked, Dependency> {
  move |programs: &mut Dependency| output_with(program, words, programs)
}

fn output_with(
  program: Program,
  words: &[&str],
  programs: &mut impl Programs,
) -> Result<String, Unasked> {
  let Ok(mut asking) = program.command();
  let Ok(spelled) = program.arguments(words);

  match programs.capture(asking.args(words)) {
    Ok(output) => captured(&spelled, output),
    Err(fault) => {
      let Ok(name) = program.name();

      Err(Unasked::NotFound(name, fault))
    }
  }
}

fn captured(spelled: &[String], output: Output) -> Result<String, Unasked> {
  match output.status.code() {
    Some(0) => String::from_utf8(output.stdout)
      .map_err(|fault| Unasked::InvalidText(spelled.join(" "), fault)),
    Some(_) | None => {
      let Ok(said) = stderr_text(&output.stderr);

      Err(Unasked::Failed {
        asked: spelled.join(" "),
        status: output.status,
        said,
      })
    }
  }
}

fn stderr_text(stderr: &[u8]) -> Result<String, Never> {
  Ok(match std::str::from_utf8(stderr) {
    Ok(message) => message.trim().to_string(),
    Err(fault) => format!("stderr was not UTF-8: {fault}"),
  })
}
