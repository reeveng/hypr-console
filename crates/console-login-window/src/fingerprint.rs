//! Optional fingerprint checks run in a child process so the pattern stays usable.

use console_core_time::Duration;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use console_bus::connection::Bus;
use console_bus::connection::{Effect, LocalBus};
use console_bus::messages::{Kind, Message, Value, Whom};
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

  fn start(self, person: &str) -> Result<Option<Worker>, Never> {
    let Ok(service) = LocalAuthenticationFiles::run(SERVICE.availability());

    match service {
      Availability::Available => {}
      Availability::Unavailable => return Ok(None),
    }

    Ok(match self.spawn(person) {
      Ok(worker) => Some(worker),
      Err(fault) => {
        console_core_logging::warn!("cannot start fingerprint check: {fault}");
        None
      }
    })
  }

  fn spawn(self, person: &str) -> io::Result<Worker> {
    let executable = crate::system::LocalLoginResources::run(worker_path())?;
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
          Some(_) | None => Verification::Refused,
        },
        Ok(None) => Verification::Pending,
        Err(fault) => {
          console_core_logging::warn!("cannot read authentication result: {fault}");
          Verification::Refused
        }
      },
    )
  }
}

enum VerifierState {
  Unavailable,
  CheckingEnrollment(Worker),
  Ready,
  Scanning(Worker),
}

pub struct Verifier {
  person: String,
  state: VerifierState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
  Available,
  Accepted,
  Refused,
}

impl Verifier {
  #[must_use]
  pub fn availability(&self) -> Result<Availability, Never> {
    Ok(match self.state {
      VerifierState::Ready | VerifierState::Scanning(_) => Availability::Available,
      VerifierState::Unavailable | VerifierState::CheckingEnrollment(_) => {
        Availability::Unavailable
      }
    })
  }

  #[must_use]
  pub fn for_session() -> Result<Self, Never> {
    Self::new("")
  }

  #[must_use]
  pub fn new(person: &str) -> Result<Self, Never> {
    let Ok(enrollment) = Check::Enrollment.start(person);
    let state = match enrollment {
      Some(worker) => VerifierState::CheckingEnrollment(worker),
      None => VerifierState::Unavailable,
    };

    Ok(Self {
      person: person.to_owned(),
      state,
    })
  }

  #[must_use]
  pub fn fd(&self) -> Result<Option<BorrowedFd<'_>>, Never> {
    Ok(match &self.state {
      VerifierState::CheckingEnrollment(worker) | VerifierState::Scanning(worker) => {
        Some(worker.as_fd())
      }
      VerifierState::Unavailable | VerifierState::Ready => None,
    })
  }

  pub fn cancel_scan(&mut self) -> Result<(), Never> {
    match self.state {
      VerifierState::Scanning(_) => self.state = VerifierState::Ready,
      VerifierState::CheckingEnrollment(_)
      | VerifierState::Unavailable
      | VerifierState::Ready => {}
    }

    Ok(())
  }

  pub fn scan(&mut self) -> Result<Option<Event>, Never> {
    Ok(match self.state {
      VerifierState::Ready => {
        let Ok(scan) = Check::Verification.start(&self.person);

        match scan {
          Some(worker) => {
            self.state = VerifierState::Scanning(worker);
            None
          }
          None => Some(Event::Refused),
        }
      }
      VerifierState::Unavailable => Some(Event::Refused),
      VerifierState::CheckingEnrollment(_) | VerifierState::Scanning(_) => None,
    })
  }

  pub fn response(&mut self) -> Result<Option<Event>, Never> {
    let (check, outcome) = match &mut self.state {
      VerifierState::CheckingEnrollment(worker) => {
        let Ok(result) = worker.result();
        (Check::Enrollment, result)
      }
      VerifierState::Scanning(worker) => {
        let Ok(result) = worker.result();
        (Check::Verification, result)
      }
      VerifierState::Unavailable | VerifierState::Ready => return Ok(None),
    };

    Ok(match (check, outcome) {
      (Check::Enrollment, Verification::Accepted) => {
        self.state = VerifierState::Ready;
        Some(Event::Available)
      }
      (Check::Enrollment, Verification::Refused) => {
        self.state = VerifierState::Unavailable;
        None
      }
      (Check::Verification, Verification::Accepted) => {
        self.state = VerifierState::Ready;
        Some(Event::Accepted)
      }
      (Check::Verification, Verification::Refused) => {
        self.state = VerifierState::Ready;
        Some(Event::Refused)
      }
      (Check::Verification | Check::Enrollment, Verification::Pending) => None,
    })
  }
}

#[must_use]
pub fn work(request: WorkerRequest<'_>, now: Instant) -> Result<ExitCode, Never> {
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
      let Ok(known) = enrolled(person, now);

      match known {
        Enrollment::Present => ExitCode::SUCCESS,
        Enrollment::Absent | Enrollment::Interrupted => ExitCode::FAILURE,
      }
    }
    "verify" => {
      let Ok(service_name) = SERVICE.name();
      let result = authenticate_without_secret(Request {
        service: service_name,
        person,
        rules: Rules::Directory(Path::new(PAM_DIRECTORY)),
      });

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

fn enrolled(mut person: &str, now: Instant) -> Result<Enrollment, Never> {
  retry_enrollment(now, &mut person, |account, deadline| {
    enrollment_attempt(account, deadline)
  })
}

#[must_use]
pub fn enrolled_for(person: &str, now: Instant) -> Result<Availability, Never> {
  let Ok(found) = enrolled(person, now);
  Ok(match found {
    Enrollment::Present => Availability::Available,
    Enrollment::Absent | Enrollment::Interrupted => Availability::Unavailable,
  })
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

fn enrollment_attempt(person: &str, deadline: Instant) -> Result<Enrollment, Never> {
  let mut bus = match Bus::system().run(&mut LocalBus) {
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
