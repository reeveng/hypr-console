use console_core_time::Duration;
use std::io;
use std::os::fd::AsFd;
use std::process::ExitCode;

use console_core_arguments::{
  Command, CommandLine, Flag, NoSubcommand, Operands, Presence, Takes, read, run_main,
};
use console_core_effect_hosted::{Cause, Classified, LiveClock, Recovery};
use console_core_logging::{LocalLogging, LogDestination, Severity, install};
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_core_tracing::{Descriptor, SpanId};
use console_device_events_client::ipc::{Client, Reply, Request, Trace};
use console_device_events_service::{Unserved, place, serving, sources};
use console_operating_system::systemd::LocalSystemd;
use console_operating_system::{
  Effect,
  program_lifetime::{LocalStopControls, StopControls, StopSocket, stop_and_wait},
  systemd,
};

const TRACE: Flag = Flag {
  spelling: "--trace",
  takes: Takes::None,
  about: "log protocol versions, request names, serials, and frame sizes",
};

const PROBE: Flag = Flag {
  spelling: "--probe",
  takes: Takes::None,
  about: "send a versioned ping to the running relay",
};

const MANAGED: Flag = Flag {
  spelling: "--managed",
  takes: Takes::None,
  about: "serve with the stop socket for this systemd invocation",
};

const STOP: Flag = Flag {
  spelling: "--stop",
  takes: Takes::Value("PID"),
  about: "request shutdown and wait for the systemd main process",
};

const COMMAND: Command = Command {
  name: "console-events",
  about: "serve desktop events and shared workspace state",
  flags: &[TRACE, PROBE, MANAGED, STOP],
  operands: Operands::None,
};

const RELAY_LOG: LogDestination = LogDestination {
  minimum: Severity::Info,
  write: |record| eprintln!("{record}"),
};

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = run_main(&COMMAND, &words, |words_2| read(&COMMAND, words_2), execute);

  code
}

fn execute(line: CommandLine<NoSubcommand>) -> Result<ExitCode, Box<dyn std::error::Error>> {
  let trace = tracing(&line)?;
  let Ok(probing) = line.presence(PROBE);
  let Ok(managed) = line.presence(MANAGED);
  let Ok(stopping) = line.value(STOP);

  match (probing, managed, stopping) {
    (Presence::Present, Presence::Absent, None) => probe(trace).map(|()| ExitCode::SUCCESS),
    (Presence::Absent, mode, None) => start_relay(trace, mode),
    (Presence::Absent, Presence::Absent, Some(pid)) => stop(pid)
      .map(|()| ExitCode::SUCCESS)
      .map_err(Box::<dyn std::error::Error>::from),
    (Presence::Present, Presence::Present, None)
    | (Presence::Present, _, Some(_))
    | (Presence::Absent, Presence::Present, Some(_)) => {
      Err(Box::from("choose one of --managed, --probe, and --stop"))
    }
  }
}

fn tracing(line: &CommandLine<NoSubcommand>) -> Result<Trace, Box<dyn std::error::Error>> {
  let Ok(tracing) = line.presence(TRACE);
  let trace = match tracing {
    Presence::Present => {
      LocalLogging::run(install(&RELAY_LOG))?;
      Trace::Enabled
    }
    Presence::Absent => Trace::Disabled,
  };
  Ok(trace)
}

fn start_relay(trace: Trace, mode: Presence) -> Result<ExitCode, Box<dyn std::error::Error>> {
  match trace {
    Trace::Disabled => LocalLogging::run(install(&RELAY_LOG))?,
    Trace::Enabled => {}
  }

  let Ok(code) = relay(trace, mode);
  Ok(code)
}

const FATAL: u8 = 78;

fn relay(trace: Trace, managed: Presence) -> Result<ExitCode, Never> {
  let Ok(process) = console_operating_system::processes::current_number();
  let run = process.get().unsigned_abs();
  let descriptor = Descriptor {
    name: "event relay",
    id: SpanId(u64::from(run)),
    parent: None,
  };
  let served = LiveClock::acquire()
    .and_then(move |clock| {
      let services = LocalSystemd::acquire()
        .zip(serving::LocalRelay::acquire())
        .map(move |(systemd, relay)| {
          let Ok(controls) = LocalStopControls::with_clock(clock);
          (LocalPlaces, systemd, controls, relay)
        });

      serve(trace, managed, process, clock, descriptor).provide_with(services)
    })
    .run(&mut ());

  Ok(match served {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      let Ok(classification) = fault.classification();
      console_core_logging::error!(
        "console-events: run={run} recovery={:?}: {fault}",
        classification.recovery
      );

      match classification.recovery {
        Recovery::Retryable => ExitCode::FAILURE,
        Recovery::Fatal => ExitCode::from(FATAL),
      }
    }
  })
}

#[must_use = "this effect does nothing until it is run"]
fn serve<
  Places: Locations,
  Systemd: systemd::Service,
  Controls: StopControls,
  Relay: serving::Host,
>(
  trace: Trace,
  managed: Presence,
  process: std::num::NonZeroI32,
  clock: LiveClock,
  descriptor: Descriptor,
) -> impl Effect<(), Unserved, (Places, Systemd, Controls, Relay)> {
  move |(places, service, controls, relay): &mut (Places, Systemd, Controls, Relay)| {
    let socket = place::socket().run(places)?;
    let stop = control_socket(managed, process, service, controls)?;
    let ended = serving::serve_live(
      &socket,
      |group, say| sources::LocalSources::run(sources::hold_at(clock, group, say)),
      serving::RelayConfiguration {
        trace,
        clock: &clock,
        stopped: stop.as_ref().map(AsFd::as_fd),
      },
      descriptor,
    )
    .run(relay);

    match ended {
      Ok(()) | Err(Cause::Interrupt) => Ok(()),
      Err(Cause::Fail(fault)) => Err(fault),
      Err(cause) => Err(Unserved::Scope(Box::new(cause))),
    }
  }
}

fn control_socket(
  managed: Presence,
  process: std::num::NonZeroI32,
  service: &mut impl systemd::Service,
  controls: &mut impl StopControls,
) -> Result<Option<StopSocket>, Unserved> {
  match managed {
    Presence::Absent => Ok(None),
    Presence::Present => {
      let control = systemd::stop_socket_path(process)
        .run(service)
        .map_err(Unserved::Control)?;
      StopSocket::bind(&control)
        .run(controls)
        .map(Some)
        .map_err(Unserved::Control)
    }
  }
}

fn stop(pid: &str) -> io::Result<()> {
  match pid {
    "" => return Ok(()),
    _ => {}
  }

  stop_continued(pid)
}

fn stop_continued(pid: &str) -> io::Result<()> {
  let number = pid.parse::<u32>().map_err(io::Error::other)?;
  let raw = i32::try_from(number).map_err(io::Error::other)?;
  let main = std::num::NonZeroI32::new(raw).ok_or(io::ErrorKind::InvalidInput)?;
  let control = LocalSystemd::run(systemd::stop_socket_path(main))?;

  LocalStopControls::run(stop_and_wait(&control, main, Duration::from_secs(4)))
}

fn probe(trace: Trace) -> Result<(), Box<dyn std::error::Error>> {
  let reply = console_device_events_client::ipc::LocalEvents::run(Client::request_session(
    Request::Ping,
    Duration::from_secs(1),
    trace,
  ))?;

  match reply {
    Reply::Pong => {
      println!("pong");

      Ok(())
    }
    Reply::Workspace(_) | Reply::Failure(_) => {
      Err(Box::from("the relay returned an unexpected reply"))
    }
  }
}
