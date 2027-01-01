//! Optional fingerprint checks run in a child process so the pattern stays usable.

use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_operating_system_waiting::clock::Instant;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use console_bus_freedesktop::connection::Bus;
pub use console_bus_freedesktop::connection::LocalBus;
use console_bus_freedesktop::connection::{ConnectionError, Connector, Effect};
use console_bus_freedesktop::messages::{Kind, Message, Value, Whom};
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_login_session::{Request, Rules, authenticate_without_secret};
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system_waiting::Schedule;
use console_operating_system_waiting::clock::{Clock, LiveClock, SystemMonotonicClock};

use crate::authentication::{
  Availability, LocalAuthenticationFiles, PAM_DIRECTORY, PamService, Verification, worker_path,
};

const SERVICE: PamService = PamService::Fingerprint;
const FPRINT: &str = "net.reactivated.Fprint";
const ENROLLMENT_ATTEMPT: Duration = Duration::from_secs(3);
#[doc = "Leave a second for worker startup within the lock screen's seven-second wait."]
const DISCOVERY_BUDGET: Duration = Duration::from_secs(6);

pub const WORKER: &str = "--fingerprint-worker";

#[derive(Debug, Clone, Copy, PartialEq, Eq, console_core_words::Words)]
enum Check {
  #[words(argument = "enrollment")]
  Enrollment,
  #[words(argument = "verify")]
  Verification,
}

impl Check {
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
    let Ok(mut command) = console_device_external_programs::command_for(executable);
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
    let child = console_operating_system::Effect::run(alongside(), command)?;
    let process =
      console_operating_system::program_lifetime::LocalSignals::run(child.exit_descriptor())?;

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
      let Ok(_) = verifier.carry(initial.effect, system);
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
      verifier.advance(lifecycle::Request::Result {
        id: reply,
        verification: outcome,
      })
    }
  }

  fn advance(&mut self, request: lifecycle::Request) -> Result<Option<Event>, Never> {
    let Ok(turn) = Fingerprint::handle(self.state, request);
    self.state = turn.state;
    self.carry(turn.effect, &mut crate::system::LocalLoginResources)
  }

  fn carry(
    &mut self,
    work: Option<Work>,
    system: &mut impl crate::system::LoginResources,
  ) -> Result<Option<Event>, Never> {
    let effect = match work {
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
              lifecycle::Request::Result {
                id,
                verification: Verification::Denied,
              },
            );
            self.state = failed.state;
            failed.effect
          }
        }
      }
      other @ (Some(Work::Release(_) | Work::Report(_)) | None) => other,
    };

    self.finish(effect)
  }

  fn finish(&mut self, effect: Option<Work>) -> Result<Option<Event>, Never> {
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
    let Ok(account) = request.account();
    let person = match account {
      Some(person) => person,
      None => return Ok(ExitCode::FAILURE),
    };

    let Ok(operation) = Check::from_argument(request.operation);

    match operation {
      Some(Check::Enrollment) => check_enrollment(person, now, connections),
      Some(Check::Verification) => verify(person, pam),
      None => Ok(ExitCode::FAILURE),
    }
  }
}

fn check_enrollment(
  person: &str,
  now: Instant,
  connections: &mut impl Connector,
) -> Result<ExitCode, Never> {
  let Ok(known) = LiveClock::run(discover(
    now,
    connections,
    reader_access,
    |bus, deadline| enrollment_attempt(person, deadline, bus),
  ));

  Ok(match known {
    Enrollment::Present => ExitCode::SUCCESS,
    Enrollment::Absent | Enrollment::NoReader | Enrollment::Interrupted => ExitCode::FAILURE,
  })
}

fn verify(
  person: &str,
  pam: &mut impl console_login_session::Authentication,
) -> Result<ExitCode, Never> {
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

  Ok(match result {
    Ok(_) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::debug!("fingerprint verification did not succeed: {fault}");
      ExitCode::FAILURE
    }
  })
}

pub struct WorkerRequest<'a> {
  pub operation: &'a str,
  pub person: &'a str,
  pub login_name: Option<&'a str>,
}

impl WorkerRequest<'_> {
  fn account(&self) -> Result<Option<&str>, Never> {
    let Ok(service) = LocalAuthenticationFiles::run(SERVICE.availability());

    match (service, self.person) {
      (Availability::Unavailable, _) => Ok(None),
      (Availability::Available, "") => {
        let Ok(session) = session_account(self.login_name);

        match session {
          Some(name) => Ok(Some(name)),
          None => {
            console_core_logging::debug!("cannot identify the account for fingerprint unlock");
            Ok(None)
          }
        }
      }
      (Availability::Available, person) => Ok(Some(person)),
    }
  }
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

  Ok(
    (person.user == {
      let Ok(user) =
        console_device_locations::Locations::user_id(&mut console_device_locations::LocalPlaces);
      user
    })
    .then_some(name),
  )
}

#[derive(Debug, PartialEq, Eq)]
enum Enrollment {
  Present,
  Absent,
  NoReader,
  Interrupted,
}

fn reader_for_lid(state: &str) -> Result<Availability, Never> {
  let reading = state
    .split_once(':')
    .map(|(name, value)| (name.trim(), value.trim()));

  Ok(match reading {
    Some(("state", "closed")) => Availability::Unavailable,
    Some(_) | None => Availability::Available,
  })
}

fn reader_access() -> Result<Availability, Never> {
  match LocalFiles::run(filesystem::metadata("/etc/console-auth/external-reader")) {
    Ok(_) => Ok(Availability::Available),
    Err(fault) => {
      match Equality::from(fault.kind() == io::ErrorKind::NotFound) {
        Equality::Equal => {}
        Equality::Unequal => console_core_logging::debug!(
          "cannot check the external fingerprint reader setting: {fault}"
        ),
      }

      built_in_reader()
    }
  }
}

fn built_in_reader() -> Result<Availability, Never> {
  let lids = match LocalFiles::run(filesystem::read_directory("/proc/acpi/button/lid")) {
    Ok(entries) => entries,
    Err(fault) => {
      console_core_logging::debug!("cannot read the lid switches: {fault}");
      return Ok(Availability::Available);
    }
  };

  lid_access(lids)
}

fn lid_access(lids: filesystem::ReadDir) -> Result<Availability, Never> {
  for lid in lids.flatten() {
    let state = match LocalFiles::run(filesystem::read_text(lid.path().join("state"))) {
      Ok(state) => state,
      Err(fault) => {
        console_core_logging::debug!("cannot read a lid state: {fault}");
        continue;
      }
    };
    let Ok(reader) = reader_for_lid(&state);

    match reader {
      Availability::Unavailable => return Ok(reader),
      Availability::Available => {}
    }
  }

  Ok(Availability::Available)
}

#[doc = "The lock can start with the lid shut and fprintd can answer before it has discovered a reader. Only a response from a reader establishes absence."]
#[must_use = "this effect does nothing until it is run"]
fn discover<Context, Timer: Clock>(
  now: Instant,
  context: &mut Context,
  access: impl FnMut() -> Result<Availability, Never>,
  check: impl Fn(&mut Context, Instant) -> Result<Enrollment, Never>,
) -> impl Effect<Enrollment, Never, Timer> {
  move |clock: &mut Timer| {
    let end = match now.checked_add(DISCOVERY_BUDGET) {
      Some(end) => end,
      None => return Ok(Enrollment::Interrupted),
    };
    let Ok(backoff) = Schedule::exponential(Duration::from_millis(250), Duration::from_secs(1));
    let Ok(schedule) =
      backoff.up_to(DISCOVERY_BUDGET.within_limits_subtract(Duration::from_secs(1)));
    let Ok(found) = console_operating_system_waiting::until_some_handed(
      schedule,
      &mut (context, access),
      |(subject, reader)| {
        let Ok(available) = reader();

        probe(available, end, *subject, &check)
      },
    )
    .run(clock);

    Ok(match found {
      Some(result) => result,
      None => Enrollment::Interrupted,
    })
  }
}

fn probe<Context>(
  available: Availability,
  end: Instant,
  subject: &mut Context,
  check: impl Fn(&mut Context, Instant) -> Result<Enrollment, Never>,
) -> Result<Option<Enrollment>, Never> {
  match available {
    Availability::Unavailable => return Ok(None),
    Availability::Available => {}
  }

  let Ok(start) = SystemMonotonicClock::observe();
  let deadline = start
    .checked_add(ENROLLMENT_ATTEMPT)
    .map_or(end, |limit| limit.min(end));
  let Ok(result) = check(subject, deadline);

  Ok(match result {
    Enrollment::Present | Enrollment::Absent => Some(result),
    Enrollment::NoReader | Enrollment::Interrupted => None,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn enrolled_for<B: Connector>(
  person: &str,
  now: Instant,
) -> impl Effect<Availability, Never, B> {
  move |connections: &mut B| {
    let Ok(reader) = reader_access();

    match reader {
      Availability::Unavailable => return Ok(Availability::Unavailable),
      Availability::Available => {}
    }

    let Ok(found) = retry_enrollment(now, connections, |bus, deadline| {
      enrollment_attempt(person, deadline, bus)
    });
    Ok(match found {
      Enrollment::Present => Availability::Available,
      Enrollment::Absent | Enrollment::NoReader | Enrollment::Interrupted => {
        Availability::Unavailable
      }
    })
  }
}

fn retry_enrollment<Context>(
  now: Instant,
  context: &mut Context,
  check: impl Fn(&mut Context, Instant) -> Result<Enrollment, Never>,
) -> Result<Enrollment, Never> {
  for attempt in [1, 2] {
    let deadline = match now.checked_add(ENROLLMENT_ATTEMPT.within_limits_multiply(attempt)) {
      Some(deadline) => deadline,
      None => break,
    };
    let Ok(result) = check(context, deadline);

    match result {
      Enrollment::Present | Enrollment::Absent | Enrollment::NoReader => return Ok(result),
      Enrollment::Interrupted => {}
    }
  }

  Ok(Enrollment::Interrupted)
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

  entries(&devices, person, &mut bus, |connection, list| {
    Bus::call_before(list, deadline).run(connection)
  })
}

fn entries<Context>(
  devices: &Message,
  person: &str,
  context: &mut Context,
  send: impl Fn(&mut Context, &Message) -> Result<Message, ConnectionError>,
) -> Result<Enrollment, Never> {
  let listed = match (devices.kind, devices.values.as_slice()) {
    (Kind::Answer, [Value::List(listed)]) => listed,
    _ => {
      console_core_logging::debug!("fingerprint device listing returned {:?}", devices.fault);
      return Ok(Enrollment::Interrupted);
    }
  };
  let mut result = Enrollment::NoReader;

  for device in listed {
    let Ok(found) = device_enrollment(device, person, context, &send);

    match found {
      Enrollment::Present => return Ok(Enrollment::Present),
      Enrollment::Absent | Enrollment::Interrupted | Enrollment::NoReader => {
        let Ok(next) = result.with_device(found);
        result = next;
      }
    }
  }

  Ok(result)
}

impl Enrollment {
  fn with_device(self, found: Self) -> Result<Self, Never> {
    Ok(match (self, found) {
      (Self::Present, _) | (_, Self::Present) => Self::Present,
      (Self::Interrupted, _) | (_, Self::Interrupted) => Self::Interrupted,
      (Self::Absent, _) | (_, Self::Absent) => Self::Absent,
      (Self::NoReader, Self::NoReader) => Self::NoReader,
    })
  }
}

fn device_enrollment<Context>(
  device: &Value,
  person: &str,
  context: &mut Context,
  send: impl Fn(&mut Context, &Message) -> Result<Message, ConnectionError>,
) -> Result<Enrollment, Never> {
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
    | Value::Variant { .. } => return Ok(Enrollment::Interrupted),
  };
  let Ok(call) = Message::call(&Whom {
    to: FPRINT,
    at: path,
    on: "net.reactivated.Fprint.Device",
    calling: "ListEnrolledFingers",
  });
  let Ok(list) = call.carrying("s", vec![Value::Word(person.to_owned())]);

  match send(context, &list) {
    Ok(reply) => enrollment_reply(&reply),
    Err(fault) => {
      console_core_logging::debug!("cannot list enrolled fingerprints: {fault}");
      Ok(Enrollment::Interrupted)
    }
  }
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
  use console_core_time::ElapsedTime;
  use console_operating_system_waiting::clock::TestClock;

  #[test]
  fn worker_operations_use_the_launch_arguments_and_reject_unknown_names() {
    assert_eq!(
      Check::from_argument("enrollment"),
      Ok(Some(Check::Enrollment))
    );
    assert_eq!(
      Check::from_argument("verify"),
      Ok(Some(Check::Verification))
    );
    assert_eq!(Check::from_argument("verify-extra"), Ok(None));

    for check in Check::VARIANTS {
      let Ok(argument) = check.argument();
      assert_eq!(Check::from_argument(argument), Ok(Some(*check)));
    }
  }

  #[test]
  fn opening_the_lid_rechecks_the_reader_before_querying_enrollment() {
    let Ok(now) = SystemMonotonicClock::observe();
    let mut lid = ["state: closed", "state: closed", "state: open"].into_iter();
    let mut clock = TestClock::default();
    let mut calls = Vec::new();
    let Ok(result) = discover(
      now,
      &mut calls,
      move || match lid.next() {
        Some(state) => reader_for_lid(state),
        None => Ok(Availability::Unavailable),
      },
      |queries, deadline| {
        queries.push(deadline);
        Ok(Enrollment::Present)
      },
    )
    .run(&mut clock);

    assert_eq!(result, Enrollment::Present);
    assert_eq!(clock.paused.len(), 2);
    assert_eq!(calls.len(), 1);
  }

  #[test]
  fn a_reader_can_appear_after_empty_and_interrupted_device_checks() {
    let Ok(now) = SystemMonotonicClock::observe();
    let mut clock = TestClock::default();
    let mut calls = Vec::new();
    let Ok(result) = discover(
      now,
      &mut calls,
      || Ok(Availability::Available),
      |queries, deadline| {
        queries.push(deadline);
        let devices = match queries.as_slice() {
          [_] => Vec::new(),
          [_, _] => return Ok(Enrollment::Interrupted),
          _ => vec![Value::Path("/reader".to_owned())],
        };

        let reply = Message {
          kind: Kind::Answer,
          values: vec![Value::List(devices)],
          ..Message::default()
        };

        entries(&reply, "user", &mut (), |(), request| {
          assert_eq!(request.member.as_deref(), Some("ListEnrolledFingers"));
          Ok(Message {
            kind: Kind::Answer,
            values: vec![Value::List(vec![Value::Word(
              "right-index-finger".to_owned(),
            )])],
            ..Message::default()
          })
        })
      },
    )
    .run(&mut clock);

    assert_eq!(result, Enrollment::Present);
    assert_eq!(calls.len(), 3);
    assert_eq!(
      clock.paused,
      [Duration::from_millis(250), Duration::from_millis(500)]
    );
  }

  #[test]
  fn an_unenrolled_reader_does_not_hide_another_readers_interruption() {
    let devices = vec![
      Value::Path("/first".to_owned()),
      Value::Path("/second".to_owned()),
    ];
    let reply = Message {
      kind: Kind::Answer,
      values: vec![Value::List(devices)],
      ..Message::default()
    };
    let Ok(result) = entries(&reply, "user", &mut (), |(), request| {
      match request.path.as_deref() {
        Some("/first") => Err(ConnectionError::TimedOut),
        Some(_) | None => Ok(Message {
          kind: Kind::ErrorReply,
          fault: Some("net.reactivated.Fprint.Error.NoEnrolledPrints".to_owned()),
          ..Message::default()
        }),
      }
    });

    assert_eq!(result, Enrollment::Interrupted);
  }

  #[test]
  fn discovery_stops_on_confirmed_absence_and_bounds_missing_reader_retries() {
    let Ok(now) = SystemMonotonicClock::observe();
    let mut clock = TestClock::default();
    let Ok(absent) = discover(
      now,
      &mut (),
      || Ok(Availability::Available),
      |(), _| {
        enrollment_reply(&Message {
          kind: Kind::Answer,
          values: vec![Value::List(Vec::new())],
          ..Message::default()
        })
      },
    )
    .run(&mut clock);

    assert_eq!(absent, Enrollment::Absent);
    assert!(clock.paused.is_empty());

    let Ok(missing) = discover(
      now,
      &mut (),
      || Ok(Availability::Available),
      |(), _| Ok(Enrollment::NoReader),
    )
    .run(&mut clock);

    assert_eq!(missing, Enrollment::Interrupted);
    assert!(clock.elapsed < DISCOVERY_BUDGET);
    assert!(clock.elapsed >= ENROLLMENT_ATTEMPT);
  }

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
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let mut deadlines = Vec::new();
    let Ok(result) = retry_enrollment(now, &mut deadlines, |history, deadline| {
      history.push(deadline.time_since_or_zero(now));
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
          console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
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
