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
use console_response_times::LocalTiming;
use std::io::{self, BufReader, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Instant;

use console_core_bounded_reads::{Line, LineEnding, LinePart};
use console_core_internal_programs::InternalProgram;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
pub use console_core_places::LocalPlaces;
use console_core_places::Locations;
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

const ROUTES: &[(InternalProgram, &str)] = &[
  (InternalProgram::Launcher, "launcher"),
  (InternalProgram::SettingsPanel, "settings-panel"),
  (InternalProgram::MusicPanel, "music-panel"),
  (InternalProgram::NotificationsPanel, "notifications-panel"),
  (InternalProgram::Clipboard, CLIPBOARD),
  (InternalProgram::TaskManager, "console-task-manager"),
  (InternalProgram::MappingPanel, "mapping-panel"),
  (InternalProgram::Calculator, "calculator"),
  (InternalProgram::CalendarPanel, "calendar-panel"),
  (InternalProgram::ForecastPanel, "forecast-panel"),
  (InternalProgram::Update, "console-update"),
];

#[doc = "Only route known panel invocations. Other paths and command-line operations run normally."]
pub fn resident_panel(
  program: &str,
  arguments: &[String],
) -> Result<Option<&'static str>, Never> {
  let route = ROUTES.iter().find(|(internal, _)| {
    let Ok(name) = internal.name();
    let Ok(path) = internal.path();

    [&name, &path].contains(&&program)
  });
  let (internal, who) = match route {
    Some(route_2) => route_2,
    None => return Ok(None),
  };

  Ok(match (internal, arguments) {
    (InternalProgram::Update, [flag]) => (flag == "--prompt").then_some(*who),
    (InternalProgram::Update, _) => None,
    (_, []) => Some(*who),
    (InternalProgram::Launcher, [flag]) => (flag == "--keep").then_some(*who),
    (InternalProgram::Launcher, [flag, _]) => (flag == "--place").then_some(*who),
    (InternalProgram::MappingPanel, [flag]) => (flag == "--first").then_some(*who),
    (
      InternalProgram::SettingsPanel
      | InternalProgram::NotificationsPanel
      | InternalProgram::ForecastPanel,
      [tab],
    ) => (!tab.starts_with('-')).then_some(*who),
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
    let measured =
      console_operating_system::sockets::send_packet(socket, packet).map(fixed_index)?;
    let Ok(count) = measured;

    Ok(count)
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
  move |services: &mut Dependency| open_on_host(identity, arguments, services)
}

fn open_on_host(
  (who, from): (&str, &str),
  arguments: &[String],
  services: &mut impl HandoffServices,
) -> io::Result<UnixStream> {
  let Ok(pressed) = LocalTiming::run(console_response_times::press_stamp());
  let Ok(tells) = crate::description::where_to();
  let Ok(said) = serialize(&Request {
    who: who.to_owned(),
    from: from.to_owned(),
    pressed: pressed.map(|(_, stamp)| stamp),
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
  let Ok(path) = resident_where().run(services.places());
  let at = path.ok_or(std::io::ErrorKind::NotFound)?;
  let socket = connect_nonblocking(&at).run(services.sockets())?;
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
    console_core_places::application_runtime()
      .run(places)
      .map(|location| location.map(|directory| directory.join(SOCKET)))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn resident_where<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency>
{
  |places: &mut Dependency| {
    console_core_places::application_runtime()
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

  match words.next() {
    Some(OPEN) => {}
    Some(_) | None => return Ok(None),
  }

  let who = match words.next() {
    Some(who) => who,
    None => return Ok(None),
  };

  let from = match words.next() {
    Some(from) => from,
    None => return Ok(None),
  };

  let pressed = match words.next() {
    Some(pressed) => pressed,
    None => return Ok(None),
  };

  let exec = match words.next() {
    Some(exec) => exec,
    None => return Ok(None),
  };

  let tells = match words.next() {
    Some(tells) => tells,
    None => return Ok(None),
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
    pressed: match stamp.len() {
      0 => None,
      1.. => Some(stamp),
    },
    exec: exec_2,
    tells: match tells_2.len() {
      0 => None,
      1.. => Some(tells_2),
    },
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

  let written = console_core_iteration::iterate(
    (String::with_capacity(said.len()), said.chars()),
    |(mut written, mut letters)| {
      Ok(match letters.next() {
        Some('\\') => {
          match letters.next() {
            Some('\\') => written.push('\\'),
            Some('s') => written.push(' '),
            Some('n') => written.push('\n'),
            Some(other) => written.push(other),
            None => {}
          }

          Step::Again((written, letters))
        }
        Some(other) => {
          written.push(other);

          Step::Again((written, letters))
        }
        None => Step::Halt(written),
      })
    },
  );

  Ok(match written {
    Ok(written_2) => written_2,
    Err(_endless) => String::new(),
  })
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

  let Ok(stopping) = crate::asked::signal_pipe();

  let frame = format!("{said}\n");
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

  let Ok(now) = services.clock().now();
  let deadline = now.checked_add(ACK_TIME);
  let Ok(drawn) = read_reply(who, asking, deadline, stopping, report, services.clock());
  let Ok(()) = no_longer_answering();

  Ok(drawn)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HostReply {
  Waiting,
  Accepted,
  Visible,
  Closing,
}

fn read_reply(
  who: &str,
  asking: UnixStream,
  mut deadline: Option<Instant>,
  mut stopping: Option<OwnedFd>,
  mut report: impl FnMut(crate::completion::Progress) -> Result<(), Never>,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> Result<DrawnBy, Never> {
  let mut reading = BufReader::new(asking);
  let Ok(mut frame) = Line::new(REPLY_BYTES, LineEnding::Required);
  let mut host = HostReply::Waiting;

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "a panel may remain open as long as its owner needs it; EOF and completion end the handoff"
    )
  )]
  loop {
    match receive_line_until(
      &mut frame,
      deadline,
      FRAME_TIME,
      stopping.as_ref().map(AsFd::as_fd),
    )
    .run(&mut reading)
    {
      Ok(Transfer::Complete(LinePart::Complete)) => {}
      Ok(Transfer::Complete(LinePart::Partial | LinePart::End)) => break,
      Ok(Transfer::Interrupted) => {
        stopping = None;
        host = HostReply::Closing;

        let Ok(now) = clock.now();
        let close_deadline = now.checked_add(FRAME_TIME);
        deadline = close_deadline;

        let closed = Within::new(reading.get_ref(), FRAME_TIME)
          .run(&mut &*clock)
          .and_then(|mut stream| stream.write_all(b"close\n"));

        match closed {
          Ok(()) => continue,
          Err(fault) => {
            console_core_logging::warn!("{who}: closing the hosted panel: {fault}");
            break;
          }
        }
      }
      Err(fault) => {
        console_core_logging::debug!("{who}: reading panel progress: {fault}");

        break;
      }
    }

    let Ok(bytes) = frame.bytes();
    let line = match std::str::from_utf8(bytes) {
      Ok(line) => line,
      Err(_invalid_utf8) => break,
    };

    let Ok(progress) = crate::completion::Progress::read(line.trim());
    let progress_3 = match progress {
      Some(progress_2) => progress_2,
      None => {
        console_core_logging::warn!("{who}: the host said {line:?}, which is nothing this knows");

        continue;
      }
    };

    match (progress_3, host) {
      (crate::completion::Progress::Visible, HostReply::Waiting) => {
        console_core_logging::warn!(
          "{who}: the host claimed a drawing without accepting its request"
        );

        return Ok(DrawnBy::Here);
      }
      (
        crate::completion::Progress::Visible,
        HostReply::Accepted | HostReply::Visible | HostReply::Closing,
      )
      | (
        crate::completion::Progress::Accepted
        | crate::completion::Progress::Failed
        | crate::completion::Progress::Gone,
        _,
      ) => {}
    }

    let Ok(()) = report(progress_3);

    match progress_3 {
      crate::completion::Progress::Accepted => match host {
        HostReply::Waiting => {
          host = HostReply::Accepted;
          deadline = None;
        }
        HostReply::Accepted | HostReply::Visible | HostReply::Closing => {}
      },
      crate::completion::Progress::Visible => {
        let Ok(()) = crate::picker::mark_drawn();

        match host {
          HostReply::Waiting | HostReply::Accepted => host = HostReply::Visible,
          HostReply::Visible | HostReply::Closing => {}
        }
      }
      crate::completion::Progress::Gone => {
        let Ok(()) = crate::picker::gone();

        return Ok(match host {
          HostReply::Waiting => DrawnBy::Here,
          HostReply::Accepted | HostReply::Visible | HostReply::Closing => DrawnBy::ByTheHost,
        });
      }
      crate::completion::Progress::Failed => {
        return Ok(match host {
          HostReply::Waiting | HostReply::Accepted | HostReply::Visible => DrawnBy::Here,
          HostReply::Closing => DrawnBy::ByTheHost,
        });
      }
    }
  }

  read_reply_with_host(who, host)
}

fn read_reply_with_host(who: &str, host: HostReply) -> Result<DrawnBy, Never> {
  Ok(match host {
    HostReply::Visible | HostReply::Closing => DrawnBy::ByTheHost,
    HostReply::Waiting | HostReply::Accepted => {
      console_core_logging::warn!(
        "{who}: the host went away before it drew anything, so this panel does"
      );

      DrawnBy::Here
    }
  })
}

fn asking_for(who: &str, arguments: &[String]) -> Result<Request, Never> {
  let Ok(pressed) = LocalTiming::run(console_response_times::press_said());
  let Ok(from) = LocalTiming::run(console_response_times::from_said());
  let Ok(exec) = console_response_times::LocalTiming::run(console_response_times::since_exec());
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
  for which in console_signals::STOPPING {
    match console_signals::restore_default(which) {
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
      Ok(Some("settings-panel"))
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
