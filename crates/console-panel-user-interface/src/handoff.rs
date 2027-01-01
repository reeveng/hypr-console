//! The two ways to ask the resident panel host for an opening.
//!
//! A stand-in process takes the picker lease, sends a request and holds a
//! connection until the surface closes. Acceptance and compositor feedback
//! are separate replies. A failed handoff lets the stand-in draw locally.
//!
//! A resident input source sends a one-shot request on the resident socket.
//! The host takes the picker lease and owns the surface until dismissal. The
//! same lease marker tells conventional pickers and console-put-away to ask
//! the host to close its surface through the control socket.
//!
//! Requests and replies are newline-delimited. Arguments preserve spaces,
//! backslashes, and newlines through the wire escaping below.

use console_core_time::Duration;
use console_operating_system_waiting::clock::Instant;
use console_program_response_times::LocalTiming;
use std::io::{self, BufReader, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use console_core_bounded_reads::{Line, LineEnding, LinePart};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_device_internal_programs::InternalProgram;
pub use console_device_locations::LocalPlaces;
use console_device_locations::Locations;
use console_operating_system::Effect;
use console_operating_system::unix_stream::{
  Connector, LocalSocket, MonotonicClock, SystemMonotonicClock, Transfer, Within, connect,
  connect_nonblocking, receive_line_until,
};

pub const SOCKET: &str = "panels.sock";

pub const RESIDENT_SOCKET: &str = "panels-resident.sock";

pub const OPEN: &str = "open";

pub const CLOSE: &str = "close";

pub const REQUEST_BYTES: u32 = 128 * 1024;
const REPLY_BYTES: u32 = 256;
const FRAME_TIME: Duration = Duration::from_secs(1);
const ACK_TIME: Duration = Duration::from_secs(2);

const RESIDENT: &str = "resident ";
const DISMISS: &str = "dismiss";

pub use crate::completion::{ACCEPTED, DRAWN, FAILED, GONE};

const NOTHING: &str = "-";

pub const CLIPBOARD: &str = "console-clipboard";

#[doc = "Panels that manage devices, processes, updates or private session data"]
#[doc = "draw in their installed process. They never hand a card to the shared host."]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Placement {
  Resident,
  OwnProcess,
}

const ROUTES: &[(InternalProgram, &str, Placement)] = &[
  (InternalProgram::Launcher, "launcher", Placement::Resident),
  (
    InternalProgram::SettingsPanel,
    "settings-panel",
    Placement::OwnProcess,
  ),
  (
    InternalProgram::MusicPanel,
    "music-panel",
    Placement::Resident,
  ),
  (
    InternalProgram::NotificationsPanel,
    "notifications-panel",
    Placement::OwnProcess,
  ),
  (InternalProgram::Clipboard, CLIPBOARD, Placement::OwnProcess),
  (
    InternalProgram::TaskManager,
    "console-task-manager",
    Placement::OwnProcess,
  ),
  (
    InternalProgram::MappingPanel,
    "mapping-panel",
    Placement::OwnProcess,
  ),
  (
    InternalProgram::Calculator,
    "calculator",
    Placement::Resident,
  ),
  (
    InternalProgram::CalendarPanel,
    "calendar-panel",
    Placement::Resident,
  ),
  (
    InternalProgram::ForecastPanel,
    "forecast-panel",
    Placement::Resident,
  ),
  (
    InternalProgram::Update,
    "console-update",
    Placement::OwnProcess,
  ),
];

#[doc = "Only route known panel invocations. Other paths and command-line operations run normally."]
pub fn resident_panel(
  program: &str,
  arguments: &[String],
) -> Result<Option<&'static str>, Never> {
  let route = ROUTES.iter().find(|(internal, _, _)| {
    let Ok(name) = internal.name();
    let Ok(path) = internal.path();

    [&name, &path].contains(&&program)
  });
  let (internal, who) = match route {
    Some((internal, who, Placement::Resident)) => (internal, who),
    Some((_, _, Placement::OwnProcess)) | None => return Ok(None),
  };
  let Ok(placement) = placement_for(*internal, arguments);
  Ok(placement.map(|_| *who))
}

pub fn placement_for(
  program: InternalProgram,
  arguments: &[String],
) -> Result<Option<Placement>, Never> {
  let placement = ROUTES.iter().find(|(internal, _, _)| *internal == program);

  match placement {
    Some((_, _, destination)) => panel_arguments(program, arguments, *destination),
    None => Ok(None),
  }
}

fn panel_arguments(
  program: InternalProgram,
  arguments: &[String],
  placement: Placement,
) -> Result<Option<Placement>, Never> {
  match arguments {
    [] => Ok((program != InternalProgram::Update).then_some(placement)),
    [argument] => single_argument(program, argument, placement),
    [flag, _] => Ok(
      ((program, flag.as_str()) == (InternalProgram::Launcher, "--place")).then_some(placement),
    ),
    [_, _, _, ..] => Ok(None),
  }
}

fn single_argument(
  program: InternalProgram,
  argument: &str,
  placement: Placement,
) -> Result<Option<Placement>, Never> {
  Ok(match (program, argument) {
    (InternalProgram::Update, "--prompt")
    | (InternalProgram::Launcher, "--keep")
    | (InternalProgram::MappingPanel, "--first") => Some(placement),
    (
      InternalProgram::SettingsPanel
      | InternalProgram::NotificationsPanel
      | InternalProgram::ForecastPanel,
      tab,
    ) => (!tab.starts_with('-')).then_some(placement),
    _ => None,
  })
}

pub trait HandoffServices {
  type Places: Locations;
  type Sockets: Connector;
  type TimeSource: MonotonicClock<Instant = Instant>;

  fn places(&mut self) -> &mut Self::Places;

  fn sockets(&mut self) -> &mut Self::Sockets;

  fn clock(&self) -> &Self::TimeSource;

  fn send(&mut self, socket: &UnixStream, packet: &[u8]) -> io::Result<u64>;

  fn duplicate(&mut self, socket: &UnixStream) -> io::Result<UnixStream>;
}

pub struct LocalHandoff {
  places: LocalPlaces,
  sockets: LocalSocket,
  clock: SystemMonotonicClock,
}

impl LocalHandoff {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| {
      Ok(Self {
        places: LocalPlaces,
        sockets: LocalSocket,
        clock: SystemMonotonicClock,
      })
    }
  }
}

impl HandoffServices for LocalHandoff {
  type Places = LocalPlaces;
  type Sockets = LocalSocket;
  type TimeSource = SystemMonotonicClock;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }

  fn clock(&self) -> &Self::TimeSource {
    &self.clock
  }

  fn send(&mut self, socket: &UnixStream, packet: &[u8]) -> io::Result<u64> {
    console_operating_system::sockets::send_packet(socket, packet)
  }

  fn duplicate(&mut self, socket: &UnixStream) -> io::Result<UnixStream> {
    socket.try_clone()
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
  pub who: String,
  pub from: String,
  pub pressed: Option<String>,
  pub exec: Duration,
  pub tells: Option<String>,
  pub arguments: Vec<String>,
}

pub enum HostRequest {
  StandIn(Request),
  Resident(Request),
  BarReady,
  Dismiss,
}

pub fn read_host(line: &str) -> Result<Option<HostRequest>, Never> {
  match line.strip_prefix(RESIDENT) {
    Some(said) => {
      let Ok(request) = read(said);

      Ok(request.map(HostRequest::Resident))
    }
    None => match line {
      DISMISS => Ok(Some(HostRequest::Dismiss)),
      "bar-ready" => Ok(Some(HostRequest::BarReady)),
      _ => {
        let Ok(request) = read(line);

        Ok(request.map(HostRequest::StandIn))
      }
    },
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn open_resident<Dependency: HandoffServices>(
  identity: (&str, &str),
  arguments: &[String],
) -> impl Effect<(), io::Error, Dependency> {
  request_resident(identity, arguments).map(drop)
}

#[doc = "The host closes this nonblocking stream after handling the request."]
#[doc = "Watch for EOF before checking visibility. Dropping the stream does not cancel the request."]
#[must_use = "this effect does nothing until it is run"]
pub fn request_resident<Dependency: HandoffServices>(
  identity: (&str, &str),
  arguments: &[String],
) -> impl Effect<UnixStream, io::Error, Dependency> {
  request_resident_at(identity, arguments, None)
}

#[must_use = "this effect does nothing until it is run"]
pub fn request_resident_at<Dependency: HandoffServices>(
  identity: (&str, &str),
  arguments: &[String],
  received: Option<Duration>,
) -> impl Effect<UnixStream, io::Error, Dependency> {
  move |services: &mut Dependency| open_on_host(identity, arguments, received, services)
}

fn open_on_host(
  (who, from): (&str, &str),
  arguments: &[String],
  received: Option<Duration>,
  services: &mut impl HandoffServices,
) -> io::Result<UnixStream> {
  let pressed = match received {
    Some(at) => Some(at.as_nanos().to_string()),
    None => {
      let Ok(stamp) = LocalTiming::run(console_program_response_times::press_stamp());
      stamp.map(|(_, stamp)| stamp)
    }
  };
  let Ok(tells) = crate::description::where_to();
  let Ok(said) = serialize(&Request {
    who: who.to_owned(),
    from: from.to_owned(),
    pressed,
    exec: Duration::ZERO,
    tells,
    arguments: arguments.to_vec(),
  });

  send_to_host(&format!("{RESIDENT}{said}\n"), services)
}

#[doc = "The status bar has reserved its part of the screen. Refresh the host's"]
#[doc = "opening geometry without opening, closing or selecting a panel."]
#[must_use = "this effect does nothing until it is run"]
pub fn bar_ready<Dependency: HandoffServices>() -> impl Effect<(), io::Error, Dependency> {
  |services: &mut Dependency| send_to_host("bar-ready\n", services).map(drop)
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn dismiss_resident<Dependency: HandoffServices>()
-> impl Effect<(), io::Error, Dependency> {
  |services: &mut Dependency| send_to_host(concat!("dismiss", "\n"), services).map(drop)
}

fn send_to_host(packet: &str, services: &mut impl HandoffServices) -> io::Result<UnixStream> {
  check_request(packet)?;
  let socket = resident_socket(services)?;
  let written = services.send(&socket, packet.as_bytes())?;
  let Ok(length) = console_core_number_conversion::fitted::<_, u64>(packet.len());

  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(written),
    &::core::convert::identity(length),
  ) {
    ::core::cmp::Ordering::Equal => Ok(socket),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
      Err(std::io::Error::from(std::io::ErrorKind::WriteZero))
    }
  }
}

fn resident_socket(services: &mut impl HandoffServices) -> io::Result<UnixStream> {
  let Ok(path) = resident_where().run(services.places());
  let at = path.ok_or(io::ErrorKind::NotFound)?;
  connect_nonblocking(&at).run(services.sockets())
}

fn check_request(frame: &str) -> io::Result<()> {
  let Ok(length) = fixed_index(frame.len());

  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(length),
    &::core::convert::identity(u64::from(REQUEST_BYTES)),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => Ok(()),
    ::core::cmp::Ordering::Greater => Err(io::Error::new(
      io::ErrorKind::InvalidInput,
      "panel request exceeds its byte limit",
    )),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawnBy {
  ByTheHost,
  Here,
}

#[must_use = "this effect does nothing until it is run"]
pub fn where_<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    console_device_locations::application_runtime()
      .run(places)
      .map(|location| location.map(|directory| directory.join(SOCKET)))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn resident_where<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency>
{
  |places: &mut Dependency| {
    console_device_locations::application_runtime()
      .run(places)
      .map(|location| location.map(|directory| directory.join(RESIDENT_SOCKET)))
  }
}

pub fn serialize(asked: &Request) -> Result<String, Never> {
  let mut said = String::from(OPEN);

  for word in [&asked.who, &asked.from] {
    let Ok(word_2) = escaped(word);

    said.push(' ');
    said.push_str(&word_2);
  }

  let stamp = match asked.pressed.clone() {
    Some(stamp) => stamp,
    None => NOTHING.to_string(),
  };
  let Ok(stamp_2) = escaped(&stamp);

  said.push(' ');
  said.push_str(&stamp_2);
  said.push(' ');
  said.push_str(&asked.exec.as_nanos().to_string());

  let Ok(tells) = serialize_tells(asked);
  let Ok(tells_2) = escaped(&tells);

  said.push(' ');
  said.push_str(&tells_2);

  for word in &asked.arguments {
    let Ok(word_3) = escaped(word);

    said.push(' ');
    said.push_str(&word_3);
  }

  Ok(said)
}

fn serialize_tells(asked: &Request) -> Result<String, Never> {
  Ok(match asked.tells.clone() {
    Some(tells) => tells,
    None => NOTHING.to_string(),
  })
}

pub fn read(line: &str) -> Result<Option<Request>, Never> {
  let mut words = line.split(' ');

  let (who, from, pressed, exec, tells) = match (
    words.next(),
    words.next(),
    words.next(),
    words.next(),
    words.next(),
    words.next(),
  ) {
    (Some(OPEN), Some(who), Some(from), Some(pressed), Some(exec), Some(tells)) => {
      (who, from, pressed, exec, tells)
    }
    _ => return Ok(None),
  };

  let Ok(exec_2) = took(exec);
  let Ok(who_2) = plain(who);
  let Ok(from_2) = plain(from);
  let Ok(stamp) = plain(pressed);
  let Ok(tells_2) = plain(tells);

  let arguments: Vec<String> = words
    .map(|word| {
      let Ok(word_2) = plain(word);

      word_2
    })
    .collect();

  match who_2.len() {
    0 => return Ok(None),
    1.. => {}
  }

  Ok(Some(Request {
    who: who_2,
    from: from_2,
    pressed: (!stamp.is_empty()).then_some(stamp),
    exec: exec_2,
    tells: (!tells_2.is_empty()).then_some(tells_2),
    arguments,
  }))
}

fn took(said: &str) -> Result<Duration, Never> {
  Ok(match said.trim().parse::<u64>() {
    Ok(nanos) => Duration::from_nanos(nanos),
    Err(_not_a_number) => Duration::ZERO,
  })
}

fn escaped(said: &str) -> Result<String, Never> {
  let Ok(written) = escaped_with_capacity(said);

  match written.len() {
    0 => Ok(NOTHING.to_string()),
    1.. => Ok(written),
  }
}

fn escaped_with_capacity(said: &str) -> Result<String, Never> {
  let mut written = String::with_capacity(said.len());

  for letter in said.chars() {
    match letter {
      '\\' => written.push_str("\\\\"),
      ' ' => written.push_str("\\s"),
      '\n' => written.push_str("\\n"),
      other => written.push(other),
    }
  }

  Ok(written)
}

fn plain(said: &str) -> Result<String, Never> {
  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(said),
    &::core::convert::identity(NOTHING),
  ) {
    ::core::cmp::Ordering::Equal => return Ok(String::new()),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {}
  }

  let initial = (String::with_capacity(said.len()), Escape::Plain);
  let (text, _) = said.chars().fold(initial, |state, letter| {
    let Ok(next) = decode_letter(state, letter);
    next
  });
  Ok(text)
}

enum Escape {
  Plain,
  Backslash,
}

fn decode_letter(
  (mut text, escape): (String, Escape),
  letter: char,
) -> Result<(String, Escape), Never> {
  match (escape, letter) {
    (Escape::Plain, '\\') => return Ok((text, Escape::Backslash)),
    (Escape::Backslash, 's') => text.push(' '),
    (Escape::Backslash, 'n') => text.push('\n'),
    (_, value) => text.push(value),
  }

  Ok((text, Escape::Plain))
}

#[must_use = "this effect does nothing until it is run"]
pub fn stood_in<Dependency: HandoffServices>(
  who: &str,
  arguments: &[String],
) -> impl Effect<DrawnBy, Never, Dependency> {
  move |services: &mut Dependency| stand_in(who, arguments, services)
}

fn stand_in(
  who: &str,
  arguments: &[String],
  services: &mut impl HandoffServices,
) -> Result<DrawnBy, Never> {
  match ROUTES.iter().find(|(_, panel, _)| *panel == who) {
    Some((_, _, Placement::OwnProcess)) => {
      let Ok(()) = crate::picker::draw_locally(who, arguments);
      Ok(DrawnBy::Here)
    }
    Some((_, _, Placement::Resident)) | None => ask_host(who, arguments, services),
  }
}

fn ask_host(
  who: &str,
  arguments: &[String],
  services: &mut impl HandoffServices,
) -> Result<DrawnBy, Never> {
  let Ok(where_) = where_().run(services.places());

  let Ok(drawn) = match where_ {
    Some(at) => stood_in_at(&at, who, arguments).run(services),
    None => {
      console_core_logging::warn!(
        "{who}: XDG_RUNTIME_DIR names nothing, so there is no host to ask"
      );

      Ok(DrawnBy::Here)
    }
  };

  match drawn {
    DrawnBy::Here => {
      let Ok(()) = crate::picker::taken_over();
    }
    DrawnBy::ByTheHost => {}
  }

  Ok(drawn)
}

#[must_use = "this effect does nothing until it is run"]
pub fn stood_in_at<Dependency: HandoffServices>(
  at: &Path,
  who: &str,
  arguments: &[String],
) -> impl Effect<DrawnBy, Never, Dependency> {
  move |services: &mut Dependency| {
    let Ok(completion) = crate::completion::where_to().run(services.places());

    request(at, who, arguments, |progress| {
      match crate::completion::LocalFiles::run(crate::completion::record(
        completion.as_deref(),
        progress,
      )) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("{who}: the completion could not be recorded: {fault}")
        }
      }

      Ok(())
    })
    .run(services)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn request<Dependency: HandoffServices>(
  at: &Path,
  who: &str,
  arguments: &[String],
  report: impl FnMut(crate::completion::Progress) -> Result<(), Never>,
) -> impl Effect<DrawnBy, Never, Dependency> {
  move |services: &mut Dependency| request_with(at, who, arguments, report, services)
}

fn request_with(
  at: &Path,
  who: &str,
  arguments: &[String],
  report: impl FnMut(crate::completion::Progress) -> Result<(), Never>,
  services: &mut impl HandoffServices,
) -> Result<DrawnBy, Never> {
  let asking = match connect(at).run(services.sockets()) {
    Ok(asking) => asking,
    Err(fault) => {
      console_core_logging::warn!(
        "{who}: {}: {fault}, so this panel draws itself",
        at.display()
      );

      return Ok(DrawnBy::Here);
    }
  };

  let Ok(asked) = asking_for(who, arguments);
  let Ok(said) = serialize(&asked);

  let writing = match services.duplicate(&asking) {
    Ok(writing) => writing,
    Err(fault) => {
      console_core_logging::warn!("{who}: {fault}, so this panel draws itself");

      return Ok(DrawnBy::Here);
    }
  };

  exchange_request((asking, writing), who, said, report, services)
}

fn exchange_request(
  (asking, writing): (UnixStream, UnixStream),
  who: &str,
  said: String,
  report: impl FnMut(Progress) -> Result<(), Never>,
  services: &mut impl HandoffServices,
) -> Result<DrawnBy, Never> {
  let Ok(stopping) = crate::asked::signal_pipe();

  let mut frame = said;
  frame.push('\n');
  let sent = check_request(&frame)
    .and_then(|()| Within::new(&writing, FRAME_TIME).run(&mut services.clock()))
    .and_then(|mut stream| stream.write_all(frame.as_bytes()));

  match sent {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("{who}: {fault}, so this panel draws itself");

      let Ok(()) = no_longer_answering();

      return Ok(DrawnBy::Here);
    }
  }

  let Ok(drawn) = read_reply(who, asking, stopping, report, services.clock());
  let Ok(()) = no_longer_answering();

  Ok(drawn)
}

mod reply;

use crate::completion::Progress;
use console_core_state_machine::SingleEffectMachine;
use reply::{Event, Reply, Work};

fn read_reply(
  who: &str,
  asking: UnixStream,
  stopping: Option<OwnedFd>,
  report: impl FnMut(Progress) -> Result<(), Never>,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> Result<DrawnBy, Never> {
  let Ok(now) = clock.now();
  let deadline = now.checked_add(ACK_TIME);
  let Ok(frame) = Line::new(REPLY_BYTES, LineEnding::Required);
  let mut exchange = Exchange {
    who,
    reading: BufReader::new(asking),
    frame,
    stopping,
    report,
    clock,
  };
  let Ok(started) = Reply::initialize(&deadline, None);
  let result =
    console_core_iteration::iterate((started.state, &mut exchange), |(mut state, driver)| {
      let phase = match state {
        Reply::Active(phase) => phase,
        Reply::Finished(drawn) => return Ok(Step::Halt(drawn)),
      };
      let Ok(until) = phase.deadline();
      let Ok(event) = driver.receive(until);
      let Ok(work) = state.observe(event);
      let Ok(()) = driver.perform(work, &mut state);
      Ok(Step::Again((state, driver)))
    });

  Ok(match result {
    Ok(drawn) => drawn,
    Err(_endless) => DrawnBy::Here,
  })
}

struct Exchange<'a, Clock, Report> {
  who: &'a str,
  reading: BufReader<UnixStream>,
  frame: Line,
  stopping: Option<OwnedFd>,
  report: Report,
  clock: &'a Clock,
}

impl<Clock: MonotonicClock<Instant = Instant>, Report: FnMut(Progress) -> Result<(), Never>>
  Exchange<'_, Clock, Report>
{
  fn receive(&mut self, deadline: Option<Instant>) -> Result<Event, Never> {
    let received = receive_line_until(
      &mut self.frame,
      deadline,
      FRAME_TIME,
      self.stopping.as_ref().map(AsFd::as_fd),
    )
    .run(&mut self.reading);

    match received {
      Ok(Transfer::Complete(LinePart::Complete)) => self.progress(),
      Ok(Transfer::Complete(LinePart::Partial | LinePart::End)) => Ok(Event::Disconnected),
      Ok(Transfer::Interrupted) => {
        self.stopping = None;
        let Ok(now) = self.clock.now();
        Ok(Event::Interrupted(now))
      }
      Err(fault) => {
        console_core_logging::debug!("{}: reading panel progress: {fault}", self.who);
        Ok(Event::Disconnected)
      }
    }
  }

  fn progress(&self) -> Result<Event, Never> {
    let Ok(bytes) = self.frame.bytes();
    let line = match std::str::from_utf8(bytes) {
      Ok(line) => line,
      Err(_invalid_utf8) => return Ok(Event::Disconnected),
    };
    let Ok(progress) = Progress::read(line.trim());

    Ok(match progress {
      Some(known) => Event::Progress(known),
      None => {
        console_core_logging::warn!(
          "{}: the host said {line:?}, which is nothing this knows",
          self.who
        );
        Event::Unknown
      }
    })
  }

  fn perform(&mut self, work: Option<Work>, state: &mut Reply) -> Result<(), Never> {
    match work {
      Some(Work::Report(progress)) => return self.report_progress(progress),
      Some(Work::Close) => return self.close(state),
      Some(Work::Unaccepted) => console_core_logging::warn!(
        "{}: the host claimed a drawing without accepting its request",
        self.who
      ),
      Some(Work::Lost) => console_core_logging::warn!(
        "{}: the host went away before it drew anything, so this panel does",
        self.who
      ),
      None => {}
    }

    Ok(())
  }

  fn report_progress(&mut self, progress: Progress) -> Result<(), Never> {
    let Ok(()) = (self.report)(progress);

    match progress {
      Progress::Visible => crate::picker::mark_drawn(),
      Progress::Gone => crate::picker::gone(),
      Progress::Failed | Progress::Accepted => Ok(()),
    }
  }

  fn close(&mut self, state: &mut Reply) -> Result<(), Never> {
    let closed = Within::new(self.reading.get_ref(), FRAME_TIME)
      .run(&mut self.clock)
      .and_then(|mut stream| stream.write_all(b"close\n"));

    match closed {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("{}: closing the hosted panel: {fault}", self.who);
        let Ok(_) = state.observe(Event::Disconnected);
      }
    }

    Ok(())
  }
}

fn asking_for(who: &str, arguments: &[String]) -> Result<Request, Never> {
  let Ok(pressed) = LocalTiming::run(console_program_response_times::press_said());
  let Ok(from) = LocalTiming::run(console_program_response_times::from_said());
  let Ok(exec) = console_program_response_times::LocalTiming::run(
    console_program_response_times::since_exec(),
  );
  let Ok(tells) = crate::description::where_to();

  Ok(Request {
    who: who.to_string(),
    from,
    pressed,
    exec: match exec {
      Some(exec_2) => exec_2,
      None => Duration::ZERO,
    },
    tells,
    arguments: arguments.to_vec(),
  })
}

fn no_longer_answering() -> Result<(), Never> {
  for which in console_operating_system_signals::STOPPING {
    match console_operating_system_signals::restore_default(which) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("console-panel: {fault}"),
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_stop_and_an_ack_ready_together_send_close_and_prevent_local_fallback() -> io::Result<()> {
    let (asking, mut host) = UnixStream::pair()?;
    let (stopping, signal) = console_operating_system_descriptors::notification_pipe()?;
    host.write_all(b"accepted\nfailed\n")?;
    drop(signal);
    let Ok(drawn) = read_reply(
      "calculator",
      asking,
      Some(OwnedFd::from(stopping)),
      |_| Ok(()),
      &SystemMonotonicClock,
    );
    assert_eq!(drawn, DrawnBy::ByTheHost);
    let stream = Within::new(&host, FRAME_TIME).run(&mut &SystemMonotonicClock)?;
    let Ok(mut frame) = Line::new(REPLY_BYTES, LineEnding::Required);
    let reply = frame.read().run(&mut BufReader::new(stream))?;
    assert_eq!(reply, Some(CLOSE.as_bytes()));
    Ok(())
  }

  #[test]
  fn a_bar_geometry_notice_is_separate_from_a_toggle() {
    assert!(matches!(
      super::read_host("bar-ready"),
      Ok(Some(super::HostRequest::BarReady))
    ));
    assert!(matches!(super::read_host("bar-ready launcher"), Ok(None)));
    assert!(matches!(
      super::read_host("dismiss"),
      Ok(Some(super::HostRequest::Dismiss))
    ));
  }

  #[test]
  fn command_line_actions_and_unrelated_paths_are_left_to_the_executable() {
    let Ok(clipboard) = InternalProgram::Clipboard.path();
    let Ok(update) = InternalProgram::Update.name();
    assert_eq!(
      resident_panel(clipboard, &["--read-text".to_owned()]),
      Ok(None)
    );
    assert_eq!(resident_panel(update, &[]), Ok(None));
    assert_eq!(resident_panel("/somewhere/launcher", &[]), Ok(None));
    assert_eq!(resident_panel("launcher", &["--help".to_owned()]), Ok(None));
    assert_eq!(
      resident_panel("launcher", &["--place".to_owned(), "center".to_owned()]),
      Ok(Some("launcher"))
    );
    assert_eq!(
      resident_panel("settings-panel", &["Sound".to_owned()]),
      Ok(None)
    );
  }

  #[test]
  fn private_panels_use_installed_processes_and_never_admit_command_actions() {
    for (program, arguments) in [
      (InternalProgram::Clipboard, vec![]),
      (InternalProgram::SettingsPanel, vec!["Sound".to_owned()]),
      (InternalProgram::NotificationsPanel, vec![]),
      (InternalProgram::MappingPanel, vec!["--first".to_owned()]),
      (InternalProgram::TaskManager, vec![]),
      (InternalProgram::Update, vec!["--prompt".to_owned()]),
    ] {
      let Ok(name) = program.name();
      let Ok(path) = program.path();
      assert_eq!(
        placement_for(program, &arguments),
        Ok(Some(Placement::OwnProcess))
      );
      assert_eq!(resident_panel(name, &arguments), Ok(None));
      assert_eq!(resident_panel(path, &arguments), Ok(None));
    }

    assert_eq!(placement_for(InternalProgram::Update, &[]), Ok(None));
    assert_eq!(
      placement_for(
        InternalProgram::SettingsPanel,
        &["--power-action".to_owned(), "off".to_owned()]
      ),
      Ok(None)
    );
    assert_eq!(
      placement_for(InternalProgram::Clipboard, &["--read-text".to_owned()]),
      Ok(None)
    );
  }

  fn sample_request(arguments: &[&str]) -> Result<Request, Never> {
    Ok(Request {
      who: "launcher".to_string(),
      from: "bar".to_string(),
      pressed: Some("12345".to_string()),
      exec: Duration::from_millis(3),
      tells: None,
      arguments: arguments.iter().map(|word| (*word).to_string()).collect(),
    })
  }

  #[test]
  fn what_was_asked_for_is_what_arrives() {
    let Ok(asking) = sample_request(&["--place", "2.1.3"]);
    let Ok(said) = serialize(&asking);

    assert_eq!(read(&said), Ok(Some(asking)));
  }

  #[test]
  fn where_the_asker_wants_the_panel_to_say_what_it_drew_reaches_the_host() {
    let Ok(general) = sample_request(&["General"]);
    let asking = Request {
      tells: Some("/run/user/1000/told here.jsonl".to_string()),
      ..general
    };
    let Ok(said) = serialize(&asking);

    assert_eq!(read(&said), Ok(Some(asking)));
  }

  #[test]
  fn an_argument_with_a_space_in_it_is_still_one_argument() {
    let Ok(asking) = sample_request(&["Game Mode"]);
    let Ok(said) = serialize(&asking);
    let Ok(back) = read(&said);

    assert_eq!(
      back.map(|back_2| back_2.arguments),
      Some(vec!["Game Mode".to_string()])
    );
  }

  #[test]
  fn a_path_holding_the_marks_that_spell_the_line_survives_it() {
    let awkward = "/home/someone/a folder\\with a mark/and a\nline";
    let Ok(asking) = sample_request(&[awkward]);
    let Ok(said) = serialize(&asking);

    assert!(
      !said.contains('\n'),
      "a request is one line or it is two requests"
    );
    let Ok(back) = read(&said);

    assert_eq!(
      back.map(|back_2| back_2.arguments),
      Some(vec![awkward.to_string()])
    );
  }

  #[test]
  fn an_argument_that_says_nothing_is_still_an_argument() {
    let Ok(asking) = sample_request(&["", "Sound"]);
    let Ok(said) = serialize(&asking);
    let Ok(back) = read(&said);

    assert_eq!(
      back.map(|back_2| back_2.arguments),
      Some(vec![String::new(), "Sound".to_string()]),
      "an empty word dropped would shift every argument after it"
    );
  }

  #[test]
  fn a_panel_no_one_pressed_says_so_rather_than_saying_nought() {
    let Ok(bare) = sample_request(&[]);
    let asking = Request {
      pressed: None,
      from: String::new(),
      ..bare
    };
    let Ok(said) = serialize(&asking);

    assert_eq!(
      read(&said),
      Ok(Some(asking)),
      "a stamp of zero is a wait that ended long ago"
    );
  }

  #[test]
  fn a_line_that_is_not_a_request_is_not_read_as_one() {
    assert_eq!(read(""), Ok(None));
    assert_eq!(read("shut launcher"), Ok(None));
    assert_eq!(read("open"), Ok(None));
    assert_eq!(read("open launcher"), Ok(None));
    assert_eq!(read("open launcher bar 12345"), Ok(None));
    assert_eq!(
      read("open - bar 12345 0"),
      Ok(None),
      "a panel with no name is no panel"
    );
  }

  #[test]
  fn the_socket_is_beside_the_pools() {
    let Ok(where_) = LocalPlaces::run(where_());

    match where_ {
      Some(at) => {
        assert!(at.ends_with("console/panels.sock"), "{}", at.display());
      }
      None => {}
    }
  }
}
