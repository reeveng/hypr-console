//! Optional fingerprint checks run in a child process so the pattern stays usable.

use console_core_time::Duration;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use console_bus::connection::Bus;
pub use console_bus::connection::LocalBus;
use console_bus::connection::{Connector, Effect};
use console_bus::messages::{Kind, Message, Value, Whom};
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_login_session::{Request, Rules, authenticate_without_secret};
use console_operating_system_process_supervision_local::{BoundToParent, alongside};
use rustix::process::{Pid, PidfdFlags, pidfd_open};

use crate::authentication::{
  Availability, LocalAuthenticationFiles, PAM_DIRECTORY, PamService, Verification, worker_path,
};

const SERVICE: PamService = PamService::Fingerprint;
const FPRINT: &str = "net.reactivated.Fprint";
const ENROLLMENT_ATTEMPT: Duration = Duration::from_secs(3);

pub const WORKER: &str = "--fingerprint-worker";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
  Enrollment,
  Verification,
}

impl Check {
  fn argument(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Enrollment => "enrollment",
      Self::Verification => "verify",
    })
  }

  fn start(
    self,
    person: &str,
    system: &mut impl crate::system::LoginResources,
  ) -> Result<Option<Worker>, Never> {
    let Ok(service) = LocalAuthenticationFiles::run(SERVICE.availability());

    match service {
      Availability::Available => {}
      Availability::Unavailable => return Ok(None),
    }

    Ok(match self.spawn(person, system) {
      Ok(worker) => Some(worker),
      Err(fault) => {
        console_core_logging::warn!("cannot start fingerprint check: {fault}");
        None
      }
    })
  }

  fn spawn(
    self,
    person: &str,
    system: &mut impl crate::system::LoginResources,
  ) -> io::Result<Worker> {
    let executable = worker_path().run(system)?;
    let Ok(operation) = self.argument();
    let Ok(mut command) = console_core_external_programs::command_for(executable);
    command
      .args([WORKER, operation, person])
      .env_remove("DBUS_SYSTEM_BUS_ADDRESS")
      .stdin(Stdio::null())
      .stdout(Stdio::null());
    Worker::spawn(&mut command)
  }
}

pub(crate) struct Worker {
  child: BoundToParent,
  process: OwnedFd,
}

impl AsFd for Worker {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.process.as_fd()
  }
}

impl Worker {
  pub(crate) fn spawn(command: &mut Command) -> io::Result<Self> {
    let child = console_operating_system_linux::Effect::run(alongside(), command)?;
    let Ok(id) = child.id();
    let Ok(raw) = fitted::<u32, i32>(id);
    let pid = Pid::from_raw(raw).ok_or(io::ErrorKind::InvalidData)?;
    let process = pidfd_open(pid, PidfdFlags::empty())?;

    Ok(Self { child, process })
  }

  pub(crate) fn result(&mut self) -> Result<Verification, Never> {
    Ok(
      match console_program_lifetime::LocalChildren::run(self.child.try_wait()) {
        Ok(Some(status)) => match status.code() {
          Some(0) => Verification::Accepted,
          Some(_) | None => Verification::Denied,
        },
        Ok(None) => Verification::Pending,
        Err(fault) => {
          console_core_logging::warn!("cannot read authentication result: {fault}");
          Verification::Denied
        }
      },
    )
  }
}

#[doc = "Uses no services."]
mod lifecycle;
use console_core_state_machine::SingleEffectMachine;
use lifecycle::{Fingerprint, State, Work};

pub struct Verifier {
  person: String,
  state: State,
  worker: Option<(u64, Worker)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
  Available,
  Accepted,
  Denied,
}

impl Verifier {
  #[must_use]
  pub fn availability(&self) -> Result<Availability, Never> {
    Ok(match self.state {
      State::Ready(_) | State::Pending(Check::Verification, _) => Availability::Available,
      State::Unavailable | State::Pending(Check::Enrollment, _) => Availability::Unavailable,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn new<System: crate::system::LoginResources>(
    person: &str,
  ) -> impl Effect<Self, Never, System> {
    move |system: &mut System| {
      let Ok(initial) = Fingerprint::initialize(&(), None);
      let mut verifier = Self {
        person: person.to_owned(),
        state: initial.state,
        worker: None,
      };
      let Ok(_) = verifier.advance_with(lifecycle::Request::Enroll, system);
      Ok(verifier)
    }
  }

  pub fn fd(&self) -> Result<Option<BorrowedFd<'_>>, Never> {
    Ok(self.worker.as_ref().map(|(_, worker)| worker.as_fd()))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn cancel_scan() -> impl Effect<(), Never, Self> {
    |verifier: &mut Self| {
      let Ok(_) = verifier.advance(lifecycle::Request::Cancel);
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn scan() -> impl Effect<Option<Event>, Never, Self> {
    |verifier: &mut Self| verifier.advance(lifecycle::Request::Scan)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn response() -> impl Effect<Option<Event>, Never, Self> {
    |verifier: &mut Self| {
      let (id, worker) = match &mut verifier.worker {
        Some(pair) => pair,
        None => return Ok(None),
      };
      let reply = *id;
      let Ok(outcome) = worker.result();
      verifier.advance(lifecycle::Request::Result(reply, outcome))
    }
  }

  fn advance(&mut self, request: lifecycle::Request) -> Result<Option<Event>, Never> {
    self.advance_with(request, &mut crate::system::LocalLoginResources)
  }

  fn advance_with(
    &mut self,
    request: lifecycle::Request,
    system: &mut impl crate::system::LoginResources,
  ) -> Result<Option<Event>, Never> {
    let Ok(turn) = Fingerprint::handle(self.state, request);
    self.state = turn.state;
    let effect = match turn.effect {
      Some(Work::Start(kind, id)) => {
        let Ok(worker) = kind.start(&self.person, system);

        match worker {
          Some(child) => {
            self.worker = Some((id, child));
            None
          }
          None => {
            let Ok(failed) = Fingerprint::handle(
              self.state,
              lifecycle::Request::Result(id, Verification::Denied),
            );
            self.state = failed.state;
            failed.effect
          }
        }
      }
      other @ (Some(Work::Release(_) | Work::Report(_)) | None) => other,
    };

    match effect {
      Some(Work::Release(event)) => {
        self.worker = None;
        Ok(event)
      }
      Some(Work::Report(event)) => Ok(Some(event)),
      Some(Work::Start(..)) | None => Ok(None),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn work<B: Connector, A: console_login_session::Authentication>(
  request: WorkerRequest<'_>,
  now: Instant,
) -> impl Effect<ExitCode, Never, (B, A)> {
  move |(connections, pam): &mut (B, A)| {
    let Ok(service) = LocalAuthenticationFiles::run(SERVICE.availability());

    match service {
      Availability::Available => {}
      Availability::Unavailable => return Ok(ExitCode::FAILURE),
    }

    let person = match request.person {
      "" => {
        let Ok(session) = session_account(request.login_name);

        match session {
          Some(account) => account,
          None => {
            console_core_logging::debug!("cannot identify the account for fingerprint unlock");
            return Ok(ExitCode::FAILURE);
          }
        }
      }
      requested_person => requested_person,
    };

    Ok(match request.operation {
      "enrollment" => {
        let Ok(known) = enrolled(person, now, connections);

        match known {
          Enrollment::Present => ExitCode::SUCCESS,
          Enrollment::Absent | Enrollment::Interrupted => ExitCode::FAILURE,
        }
      }
      "verify" => {
        // The lid may have closed since enrollment was checked.
        let Ok(reader) = reader_access();
        match reader {
          Availability::Unavailable => return Ok(ExitCode::FAILURE),
          Availability::Available => {}
        }
        let Ok(service_name) = SERVICE.name();
        let result = authenticate_without_secret(Request {
          service: service_name,
          person,
          rules: Rules::Directory(Path::new(PAM_DIRECTORY)),
        })
        .run(pam);

        match result {
          Ok(_) => ExitCode::SUCCESS,
          Err(fault) => {
            console_core_logging::debug!("fingerprint verification did not succeed: {fault}");
            ExitCode::FAILURE
          }
        }
      }
      _ => ExitCode::FAILURE,
    })
  }
}

pub struct WorkerRequest<'a> {
  pub operation: &'a str,
  pub person: &'a str,
  pub login_name: Option<&'a str>,
}

#[must_use]
pub(crate) fn session_account(login_name: Option<&str>) -> Result<Option<&str>, Never> {
  let name = match login_name {
    Some(name) => name,
    None => return Ok(None),
  };

  let person = match crate::system::LocalLoginResources::run(crate::system::person(name)) {
    Ok(Some(person)) => person,
    Ok(None) => return Ok(None),
    Err(fault) => {
      console_core_logging::debug!("cannot look up the session account: {fault}");
      return Ok(None);
    }
  };

  Ok((person.user == rustix::process::getuid().as_raw()).then_some(name))
}

#[derive(Debug, PartialEq, Eq)]
enum Enrollment {
  Present,
  Absent,
  Interrupted,
}

// A closed ACPI lid can make the built-in reader unreachable on a dock.
// Unknown state leaves the existing fingerprint and fallback paths intact.
fn reader_for_lid(state: &str) -> Result<Availability, Never> {
  Ok(match state.split_once(':') {
    Some((name, value)) if name.trim() == "state" && value.trim() == "closed" => {
      Availability::Unavailable
    }
    _ => Availability::Available,
  })
}

fn reader_access() -> Result<Availability, Never> {
  // A host with an external reader can opt out independently of the session.
  match LocalFiles::run(filesystem::metadata("/etc/console-auth/external-reader")) {
    Ok(_) => return Ok(Availability::Available),
    Err(_) => {}
  }
  let lids = match LocalFiles::run(filesystem::read_directory("/proc/acpi/button/lid")) {
    Ok(entries) => entries,
    Err(_) => return Ok(Availability::Available),
  };
  for lid in lids.flatten() {
    let state = match LocalFiles::run(filesystem::read_text(lid.path().join("state"))) {
      Ok(state) => state,
      Err(_) => continue,
    };
    let Ok(reader) = reader_for_lid(&state);
    match reader {
      Availability::Unavailable => return Ok(reader),
      Availability::Available => {}
    }
  }
  Ok(Availability::Available)
}

fn enrolled(
  person: &str,
  now: Instant,
  connections: &mut impl Connector,
) -> Result<Enrollment, Never> {
  let Ok(reader) = reader_access();
  match reader {
    Availability::Unavailable => return Ok(Enrollment::Absent),
    Availability::Available => {}
  }
  retry_enrollment(now, connections, |bus, deadline| {
    enrollment_attempt(person, deadline, bus)
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn enrolled_for<B: Connector>(
  person: &str,
  now: Instant,
) -> impl Effect<Availability, Never, B> {
  move |connections: &mut B| {
    let Ok(found) = enrolled(person, now, connections);
    Ok(match found {
      Enrollment::Present => Availability::Available,
      Enrollment::Absent | Enrollment::Interrupted => Availability::Unavailable,
    })
  }
}

fn retry_enrollment<Context>(
  now: Instant,
  context: &mut Context,
  check: impl Fn(&mut Context, Instant) -> Result<Enrollment, Never>,
) -> Result<Enrollment, Never> {
  let first = match now.checked_add(ENROLLMENT_ATTEMPT) {
    Some(deadline) => deadline,
    None => return Ok(Enrollment::Interrupted),
  };
  let Ok(result) = check(context, first);

  match result {
    Enrollment::Present | Enrollment::Absent => Ok(result),
    Enrollment::Interrupted => match first.checked_add(ENROLLMENT_ATTEMPT) {
      Some(deadline) => check(context, deadline),
      None => Ok(Enrollment::Interrupted),
    },
  }
}

fn enrollment_attempt(
  person: &str,
  deadline: Instant,
  connections: &mut impl Connector,
) -> Result<Enrollment, Never> {
  let mut bus = match Bus::system().run(connections) {
    Ok(connection) => connection,
    Err(fault) => {
      console_core_logging::debug!("cannot check fingerprint enrollment: {fault}");
      return Ok(Enrollment::Interrupted);
    }
  };
  let Ok(get_devices) = Message::call(&Whom {
    to: FPRINT,
    at: "/net/reactivated/Fprint/Manager",
    on: "net.reactivated.Fprint.Manager",
    calling: "GetDevices",
  });

  let devices = match Bus::call_before(&get_devices, deadline).run(&mut bus) {
    Ok(devices) => devices,
    Err(fault) => {
      console_core_logging::debug!("cannot list fingerprint devices: {fault}");
      return Ok(Enrollment::Interrupted);
    }
  };

  let listed = match (devices.kind, devices.values.as_slice()) {
    (Kind::Answer, [Value::List(listed)]) => listed,
    _ => {
      console_core_logging::debug!("fingerprint device listing returned {:?}", devices.fault);
      return Ok(Enrollment::Interrupted);
    }
  };
  entries(&mut bus, listed, person, deadline)
}

fn entries(
  bus: &mut Bus,
  listed: &[Value],
  person: &str,
  deadline: Instant,
) -> Result<Enrollment, Never> {
  let mut result = Enrollment::Absent;

  for device in listed {
    let path = match device {
      Value::Path(path) => path,
      Value::Byte(_)
      | Value::Truth(_)
      | Value::Signed16(_)
      | Value::Unsigned16(_)
      | Value::Signed32(_)
      | Value::Unsigned32(_)
      | Value::Signed64(_)
      | Value::Unsigned64(_)
      | Value::Fraction(_)
      | Value::Word(_)
      | Value::Shape(_)
      | Value::List(_)
      | Value::Group(_)
      | Value::Variant { .. } => continue,
    };
    let Ok(call) = Message::call(&Whom {
      to: FPRINT,
      at: path,
      on: "net.reactivated.Fprint.Device",
      calling: "ListEnrolledFingers",
    });
    let Ok(list) = call.carrying("s", vec![Value::Word(person.to_owned())]);

    match Bus::call_before(&list, deadline).run(bus) {
      Ok(reply) => {
        let Ok(found) = enrollment_reply(&reply);

        match found {
          Enrollment::Present => return Ok(Enrollment::Present),
          Enrollment::Absent => {}
          Enrollment::Interrupted => result = Enrollment::Interrupted,
        }
      }
      Err(fault) => {
        console_core_logging::debug!("cannot list enrolled fingerprints: {fault}");
        result = Enrollment::Interrupted;
      }
    }
  }

  Ok(result)
}

fn enrollment_reply(reply: &Message) -> Result<Enrollment, Never> {
  Ok(
    match (reply.kind, reply.values.as_slice(), reply.fault.as_deref()) {
      (Kind::Answer, [Value::List(fingers)], _) => match fingers.as_slice() {
        [_, ..] => Enrollment::Present,
        [] => Enrollment::Absent,
      },
      (Kind::ErrorReply, _, Some("net.reactivated.Fprint.Error.NoEnrolledPrints")) => {
        Enrollment::Absent
      }
      _ => {
        console_core_logging::debug!("fingerprint enrollment listing returned {:?}", reply.fault);
        Enrollment::Interrupted
      }
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_closed_lid_skips_the_reader_but_unknown_state_keeps_it_available() {
    let Ok(closed) = reader_for_lid("state:      closed\n");
    assert_eq!(closed, Availability::Unavailable);
    for state in ["state: open", "", "unexpected: closed", "state: unknown"] {
      let Ok(reader) = reader_for_lid(state);
      assert_eq!(reader, Availability::Available);
    }
  }

  #[test]
  fn an_interrupted_lookup_can_find_an_enrollment_after_the_daemon_restarts() {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let mut deadlines = Vec::new();
    let Ok(result) = retry_enrollment(now, &mut deadlines, |history, deadline| {
      history.push(deadline.duration_since(now));
      Ok(match history.as_slice() {
        [_] => Enrollment::Interrupted,
        _ => Enrollment::Present,
      })
    });

    assert_eq!(result, Enrollment::Present);
    assert_eq!(deadlines, [ENROLLMENT_ATTEMPT, ENROLLMENT_ATTEMPT * 2]);
  }

  #[test]
  fn a_missing_enrollment_does_not_retry() {
    let mut deadlines = Vec::new();
    let Ok(result) = retry_enrollment(
      {
        let Ok(now) =
          console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
        now
      },
      &mut deadlines,
      |history, deadline| {
        history.push(deadline);
        enrollment_reply(&Message {
          kind: Kind::ErrorReply,
          fault: Some("net.reactivated.Fprint.Error.NoEnrolledPrints".to_owned()),
          ..Message::default()
        })
      },
    );

    assert_eq!(result, Enrollment::Absent);
    assert_eq!(deadlines.len(), 1);
  }
}
