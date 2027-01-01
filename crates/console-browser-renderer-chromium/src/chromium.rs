//! Chromium owns the document and its sandboxed renderer processes. The
//! adapter reads compositor updates from its private DevTools pipe.
//! Chromium reads descriptor 3 and writes to descriptor 4. The launch wrapper
//! copies the child's standard streams to those descriptors before redirecting them.
//! Filter requests before a proxy can resolve them. DNS rules also cover direct lookups.
//! Chromium may omit target updates when only the document title changes.
//! Keep the notification binding out of the site's JavaScript environment.
//! The launch shell copies policy with builtins and keeps the DevTools pipe on stdin.

#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::reject::*;
use console_operating_system_descriptors::{IoCondition, classify_io};
#[path = "chromium/context.rs"]
mod context;
#[path = "chromium/events.rs"]
mod events;
use events::{DevtoolsEvent, DownloadEvent, PageEvent, TargetEvent, decode_message};
#[path = "chromium/hardware.rs"]
mod hardware;
#[path = "chromium/host.rs"]
mod host;
#[path = "chromium/preferences.rs"]
mod preferences;
#[path = "chromium/reading.rs"]
mod reading;
#[path = "chromium/recovery.rs"]
pub(crate) mod recovery;
#[path = "chromium/requests.rs"]
mod requests;
use console_operating_system::program_runtime::background_job::queue::BrowserTransfer;
use console_program_contract::background_job::Activity;

use console_core_time::Duration;
use console_operating_system_waiting::clock::Instant;
use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader};
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use console_browser_renderer::keys::PageKey;
use console_browser_renderer::privacy::Browsing;
use console_browser_renderer::tracking::{self, TITLE_BINDING};
use console_browser_renderer::{Effect, Instruction, MAX_SIDE, invalid};
use console_device_external_programs::Program;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_operating_system_processes::pipe::LocalPipes;
use console_operating_system_processes::pipe::TimedPipe;
use console_core_state_machine::SingleEffectMachine;
use console_core_state_machine::batch::{Batch, Merge};
use console_core_web_engine::page_tools::{self, TextRequest};
use console_core_web_engine::{
  DownloadState, Event, FindDirection, FrameLayout, LoadEvent, PageCommand, PageInput,
  PageUpdate, Request, TabCommand, encoded_event,
};
use console_operating_system::files::transactions::EntryKind;
use console_operating_system::files::transactions::{descriptor_metadata, open_path_descriptor};
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system::unix_stream::{MonotonicClock, SystemMonotonicClock};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_operating_system_wall_clock::{UnixTime, WallClock, wall_time};
use serde_json::{Map, Value, json};

use console_browser_downloads::{Id, Name, Staging};

const MESSAGE_LIMIT: u64 = 32 * 1024 * 1024;
const STARTUP_WAIT: Duration = Duration::from_secs(45);
const IO_WAIT: Duration = Duration::from_secs(15);
const INBOUND_IDLE: console_core_time::Duration = console_core_time::Duration::new(5, 0);
pub(crate) const POOL_FLAG: &str = "--chromium-pool";

struct Pipe {
  incoming: BufReader<io::PipeReader>,
  outgoing: TimedPipe,
  _process: BoundToParent,
  staging: Option<Staging>,
  message: Vec<u8>,
  pending: VecDeque<Message>,
  children: hardware::Children,
  budgets: requests::Budgets,
  next_id: u64,
}

trait DebuggingTransport {
  fn now(&self) -> Result<Instant, Never>;

  fn write(&mut self, pipe: &TimedPipe, bytes: &[u8], wait: Duration) -> io::Result<u32>;

  fn wait_for_input(&mut self, pipe: &io::PipeReader, wait: Duration) -> io::Result<()>;
}

struct DebuggingPipes {
  browser_input: OwnedFd,
  browser_output: OwnedFd,
  replies: io::PipeReader,
  requests: TimedPipe,
}

trait DebuggingProcess: DebuggingTransport {
  fn prepare_profile(&mut self, profile: &Path) -> io::Result<()>;

  fn download_staging(&mut self) -> Result<Option<Staging>, Never>;

  fn pipes(&mut self) -> io::Result<DebuggingPipes>;

  fn start(&mut self, command: &mut Command) -> io::Result<BoundToParent>;

  fn monitor_exit(&mut self, process: std::num::NonZeroI32) -> io::Result<OwnedFd>;

  fn wait_for_exit(&mut self, monitor: &OwnedFd) -> io::Result<()>;

  fn reap(&mut self, process: &mut BoundToParent) -> io::Result<()>;
}

struct LocalDebuggingTransport;

impl LocalDebuggingTransport {
  fn run<Value, Failure>(effect: impl Effect<Value, Failure, Self>) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl DebuggingTransport for LocalDebuggingTransport {
  fn now(&self) -> Result<Instant, Never> {
    SystemMonotonicClock.now()
  }

  fn write(&mut self, pipe: &TimedPipe, bytes: &[u8], wait: Duration) -> io::Result<u32> {
    LocalPipes::run(pipe.write_some(bytes, wait))
  }

  fn wait_for_input(&mut self, pipe: &io::PipeReader, wait: Duration) -> io::Result<()> {
    ready_for_input(pipe, wait)
  }
}

impl DebuggingProcess for LocalDebuggingTransport {
  fn prepare_profile(&mut self, profile: &Path) -> io::Result<()> {
    preferences::write(profile)
  }

  fn download_staging(&mut self) -> Result<Option<Staging>, Never> {
    use console_browser_downloads::{LocalDownloads, folder};

    let prepared =
      LocalDownloads::run(folder()).and_then(|root| LocalDownloads::run(Staging::new(&root)));

    Ok(match prepared {
      Ok(area) => Some(area),
      Err(fault) => {
        console_core_logging::warn!("browser downloads unavailable: {fault}");
        None
      }
    })
  }

  fn pipes(&mut self) -> io::Result<DebuggingPipes> {
    let (browser_input, outgoing) = console_operating_system_descriptors::transfer_pipe()?;
    let (incoming, browser_output) = console_operating_system_descriptors::transfer_pipe()?;
    console_operating_system_descriptors::nonblocking(&incoming)?;
    let requests = LocalPipes::run(TimedPipe::new(OwnedFd::from(outgoing)))?;

    Ok(DebuggingPipes {
      browser_input: OwnedFd::from(browser_input),
      browser_output: OwnedFd::from(browser_output),
      replies: incoming,
      requests,
    })
  }

  fn start(&mut self, command: &mut Command) -> io::Result<BoundToParent> {
    Effect::run(alongside(), command)
  }

  fn monitor_exit(&mut self, process: std::num::NonZeroI32) -> io::Result<OwnedFd> {
    console_operating_system::processes::observe_exit(process)
  }

  fn wait_for_exit(&mut self, monitor: &OwnedFd) -> io::Result<()> {
    let mut watched = [WatchSource::from((monitor, Conditions::READABLE))];
    let timeout = console_core_time::Duration::new(2, 0);

    match wait_sources(&mut watched, Some(&timeout)) {
      Ok(0) => Err(io::Error::from(io::ErrorKind::TimedOut)),
      Ok(_) => Ok(()),
      Err(fault) => Err(io::Error::from(fault)),
    }
  }

  fn reap(&mut self, process: &mut BoundToParent) -> io::Result<()> {
    console_operating_system_waiting::clock::LiveClock::run(process.wait()).map(drop)
  }
}

#[cfg(test)]
mod policy_tests {
  use super::*;

  #[test]
  fn tracker_rules_cover_absolute_names_and_respect_label_boundaries() {
    let Ok(flag) = tracker_rules();
    let rules = flag.trim_start_matches("--host-resolver-rules=");

    for expected in [
      "MAP google-analytics.com ~NOTFOUND",
      "MAP *.google-analytics.com ~NOTFOUND",
      "MAP google-analytics.com. ~NOTFOUND",
      "MAP *.google-analytics.com. ~NOTFOUND",
    ] {
      assert!(rules.split(", ").any(|rule| rule == expected));
    }

    assert!(rules.split(", ").all(|rule| {
      rule
        .strip_prefix("MAP ")
        .and_then(|mapping| mapping.strip_suffix(" ~NOTFOUND"))
        .is_some_and(|host| match host.find('*') {
          None => true,
          Some(0) => host.starts_with("*."),
          Some(_) => false,
        })
    }));
  }

  #[test]
  fn title_notifications_are_scoped_to_the_attached_page() -> io::Result<()> {
    let input = serde_json::from_slice(
      br#"{"sessionId":"tab","method":"Runtime.bindingCalled","params":{"name":"consoleTitleChanged","payload":"Updated"}}"#,
    )?;
    let message = decode_message(input)?;
    assert!(
      matches!(message, Message::Event(Some(session), DevtoolsEvent::Page(PageEvent::TitleChanged(title))) if (session.as_str(), title.as_str()) == ("tab", "Updated"))
    );
    let unknown = serde_json::from_slice(
      br#"{"sessionId":"tab","method":"Runtime.bindingCalled","params":{"name":"other"}}"#,
    )?;
    let other = decode_message(unknown)?;
    assert!(matches!(other, Message::Ignored));
    Ok(())
  }
}

fn tracker_rules() -> Result<String, Never> {
  let mut rules = String::from("--host-resolver-rules=");
  let mut separator = "";

  for domain in console_browser_renderer::tracking::HOSTS {
    for prefix in ["", "*."] {
      for suffix in ["", "."] {
        rules.push_str(separator);
        rules.push_str("MAP ");
        rules.push_str(prefix);
        rules.push_str(domain);
        rules.push_str(suffix);
        rules.push_str(" ~NOTFOUND");
        separator = ", ";
      }
    }
  }

  Ok(rules)
}

impl Pipe {
  #[must_use = "this effect does nothing until it is run"]
  fn start<Dependency: DebuggingProcess>(
    profile: PathBuf,
    diagnostics: Diagnostics,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |transport: &mut Dependency| {
      let Ok(staging) = transport.download_staging();
      Self::start_with(profile, diagnostics, staging, transport)
    }
  }

  fn command(
    profile: &Path,
    selected: &Path,
    staging: Option<&Staging>,
    diagnostics: Diagnostics,
  ) -> Result<Command, Never> {
    use console_operating_system::processes::sandbox::Isolation;

    let Ok(mut command) = Isolation::Browser.command();
    command
      .arg("--ro-bind")
      .arg(selected)
      .arg(selected)
      .arg("--ro-bind")
      .arg(profile.join("Default/Preferences"))
      .arg("/preferences.json")
      .args([
        "--tmpfs",
        "/home/app/chromium",
        "--dir",
        "/home/app/chromium/Default",
      ]);

    match staging {
      Some(area) => {
        command.arg("--bind").arg(area.as_ref()).arg(area.as_ref());
      }
      None => {}
    }

    let Ok(shell) = Program::Sh.name();
    command.args(["--", shell]);
    let Ok(chromium) = Program::Chromium.name();
    let stderr = match diagnostics {
      Diagnostics::Show => Stdio::inherit(),
      Diagnostics::Disabled => Stdio::null(),
    };
    let Ok(rules) = tracker_rules();
    command
      .args([
        "-c",
        r#"set -e
while IFS= read -r line || [ -n "$line" ]; do
  printf '%s\n' "$line"
done </preferences.json >/home/app/chromium/Default/Preferences
exec "$@" 3<&0 4>&1 </dev/null >/dev/null"#,
        "console-chromium",
        chromium,
      ])
      .args([
        "--headless",
        "--user-data-dir=/home/app/chromium",
        "--lang=en-US",
        "--remote-debugging-pipe",
        "--no-startup-window",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-notifications",
        "--disable-sync",
        "--disable-reading-from-canvas",
        "--disable-webgl",
        "--disable-blink-features=ComputePressure",
        "--disable-features=WebGPUService,NetworkTimeServiceQuerying,AutofillServerCommunication",
        "--no-pings",
        "--gcm-checkin-url=https://127.0.0.1:0/",
        "--gcm-registration-url=https://127.0.0.1:0/",
        "--gcm-mcs-endpoint=https://127.0.0.1:0/",
      ])
      .arg(rules)
      .stderr(stderr);
    Ok(command)
  }

  fn start_with(
    root: PathBuf,
    diagnostics: Diagnostics,
    staging: Option<Staging>,
    transport: &mut impl DebuggingProcess,
  ) -> io::Result<Self> {
    let selected = root.join("selected");
    let profile = root.join("chromium");
    transport.prepare_profile(&profile)?;
    let pipes = transport.pipes()?;
    let Ok(mut command) = Self::command(&profile, &selected, staging.as_ref(), diagnostics);
    command
      .stdin(Stdio::from(pipes.browser_input))
      .stdout(Stdio::from(pipes.browser_output));

    let process = transport.start(&mut command)?;

    Ok(Self {
      incoming: BufReader::new(pipes.replies),
      outgoing: pipes.requests,
      _process: process,
      staging,
      message: Vec::new(),
      pending: VecDeque::new(),
      children: hardware::Children::default(),
      budgets: requests::Budgets::default(),
      next_id: 1,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  fn send<Dependency: DebuggingTransport>(
    &mut self,
    session: Option<&str>,
    method: &str,
    parameters: Value,
  ) -> impl Effect<u64, io::Error, Dependency> {
    move |transport: &mut Dependency| self.send_with(session, method, parameters, transport)
  }

  fn send_with(
    &mut self,
    session: Option<&str>,
    method: &str,
    parameters: Value,
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<u64> {
    let id = self.next_id;
    let next = id
      .checked_add(1)
      .ok_or_else(|| invalid("DevTools request numbers exhausted"))?;
    let wire = Self::encode(id, session, method, parameters)?;
    self.next_id = next;
    self.write_message(&wire, transport)?;
    Ok(id)
  }

  fn encode(
    id: u64,
    session: Option<&str>,
    method: &str,
    parameters: Value,
  ) -> io::Result<Vec<u8>> {
    let mut message = Map::from_iter([
      ("id".to_string(), Value::from(id)),
      ("method".to_string(), Value::from(method)),
      ("params".to_string(), parameters),
    ]);

    match session {
      Some(target) => {
        message.insert("sessionId".to_string(), Value::from(target));
      }
      None => {}
    }

    let mut wire = serde_json::to_vec(&message)?;
    let Ok(length) = fitted::<_, u64>(wire.len());
    let () = (length < MESSAGE_LIMIT)
      .then_some(())
      .ok_or_else(|| invalid("the Chromium request is larger than the pipe message limit"))?;
    wire.push(0);
    Ok(wire)
  }

  fn write_message(
    &self,
    mut remaining: &[u8],
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<()> {
    let Ok(now) = transport.now();
    let until = deadline(now)?;

    for _ in 0..MESSAGE_LIMIT {
      match remaining {
        [] => return Ok(()),
        [_, ..] => {
          let rest = self.write_chunk(remaining, until, transport)?;
          remaining = rest;
        }
      }
    }

    remaining
      .is_empty()
      .then_some(())
      .ok_or_else(|| invalid("Chromium accepted too many partial writes"))
  }

  fn write_chunk<'a>(
    &self,
    bytes: &'a [u8],
    until: Instant,
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<&'a [u8]> {
    let Ok(now) = transport.now();
    let wait = remaining_time(until, now)?;
    let written = transport.write(&self.outgoing, bytes, wait)?;
    let Ok(advanced) = index(written);

    match written {
      0 => Err(io::Error::from(io::ErrorKind::WriteZero)),
      _ => bytes
        .get(advanced..)
        .ok_or_else(|| invalid("the pipe reported an oversized write")),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  fn read<Dependency: DebuggingTransport>(
    &mut self,
    until: Instant,
  ) -> impl Effect<Message, io::Error, Dependency> {
    move |transport: &mut Dependency| self.read_with(until, transport)
  }

  fn read_with(
    &mut self,
    until: Instant,
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<Message> {
    self.message.clear();

    for _ in 0..MESSAGE_LIMIT {
      let status = self.read_chunk(until, transport)?;

      match status {
        FrameStatus::Complete => return self.received(transport),
        FrameStatus::Incomplete => {}
      }
    }

    Err(invalid("Chromium sent an oversized reply"))
  }

  fn read_chunk(
    &mut self,
    until: Instant,
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<FrameStatus> {
    let Ok(now) = transport.now();
    let wait = remaining_time(until, now)?;
    let room = self.remaining_room()?;
    let input = match self.incoming.fill_buf() {
      Ok([]) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
      Ok(bytes) => bytes,
      Err(fault) => return self.input_fault(fault, wait, transport),
    };
    let Ok(FrameStep { consumed, status }) = append_frame_bytes(&mut self.message, input, room);
    let Ok(read) = index(consumed);
    self.incoming.consume(read);
    Ok(status)
  }

  fn remaining_room(&self) -> io::Result<u64> {
    let Ok(budget) = message_room(&self.message);

    match budget {
      MessageRoom::Available(room) => Ok(room),
      MessageRoom::Full => Err(invalid("Chromium sent an oversized reply")),
    }
  }

  fn input_fault(
    &self,
    fault: io::Error,
    wait: Duration,
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<FrameStatus> {
    match (
      fault.kind() == io::ErrorKind::WouldBlock,
      fault.kind() == io::ErrorKind::Interrupted,
    ) {
      (true, _) => transport
        .wait_for_input(self.incoming.get_ref(), wait)
        .map(|()| FrameStatus::Incomplete),
      (false, true) => Ok(FrameStatus::Incomplete),
      (false, false) => Err(fault),
    }
  }

  fn received(&mut self, transport: &mut impl DebuggingTransport) -> io::Result<Message> {
    let envelope: Map<String, Value> = serde_json::from_slice(&self.message)?;

    match envelope.get("method").and_then(Value::as_str) {
      Some("Fetch.requestPaused") => {
        let reply = requests::decide(&envelope, &mut self.budgets)?;
        let _sent = self.send_with(Some(reply.session), reply.method, reply.params, transport)?;
        Ok(Message::Ignored)
      }
      Some("Page.frameNavigated") => {
        let Ok(()) = self.budgets.navigated(&envelope);
        Ok(Message::Ignored)
      }
      Some("Target.detachedFromTarget") => {
        let session = envelope
          .get("params")
          .and_then(|params| params.get("sessionId"))
          .and_then(Value::as_str);

        let Ok(()) = self.received_session(session);

        self.child_target(&envelope, transport)
      }
      Some("Target.attachedToTarget") => self.child_target(&envelope, transport),
      Some(_) | None => {
        let message = decode_message(envelope)?;

        match message {
          Message::Reply(reply) => self.child_reply(reply, transport),
          Message::Event(..) | Message::Ignored => Ok(message),
        }
      }
    }
  }

  fn received_session(&mut self, session: Option<&str>) -> core::result::Result<(), Never> {
    match session {
      Some(id) => {
        let Ok(()) = self.budgets.forget(id);
      }
      None => {}
    }

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  fn call<Dependency: DebuggingTransport>(
    &mut self,
    session: Option<&str>,
    method: &str,
    parameters: Value,
  ) -> impl Effect<Value, io::Error, Dependency> {
    move |transport: &mut Dependency| self.call_with(session, method, parameters, transport)
  }

  fn call_with(
    &mut self,
    session: Option<&str>,
    method: &str,
    parameters: Value,
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<Value> {
    let id = self.send(session, method, parameters).run(transport)?;
    let Ok(now) = transport.now();
    let until = reply_deadline(now, method)?;
    let reply = self
      .wait_for_reply(id, until, transport)
      .map_err(|fault| io::Error::new(fault.kind(), format!("Chromium {method}: {fault}")))?;
    reply.outcome(method)
  }

  fn wait_for_reply(
    &mut self,
    id: u64,
    until: Instant,
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<Reply> {
    for _ in 0..4096 {
      let message = self.read(until).run(transport)?;
      let Ok(matched) = self.route_reply(message, id);

      match matched {
        Some(reply) => return Ok(reply),
        None => {}
      }
    }

    Err(invalid("Chromium did not reply after 4096 messages"))
  }

  fn route_reply(&mut self, message: Message, id: u64) -> Result<Option<Reply>, Never> {
    match message {
      Message::Reply(reply) => match reply.id.cmp(&id) {
        std::cmp::Ordering::Equal => return Ok(Some(reply)),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
          self.pending.push_back(Message::Reply(reply))
        }
      },
      Message::Ignored => {}
      pending @ Message::Event(..) => self.pending.push_back(pending),
    }

    Ok(None)
  }

  #[must_use = "this effect does nothing until it is run"]
  fn close<Dependency: DebuggingProcess>(&mut self) -> impl Effect<(), io::Error, Dependency> {
    move |transport: &mut Dependency| {
      let Ok(process_id) = self._process.id();
      let process_number = i32::try_from(process_id).map_err(io::Error::other)?;
      let process = std::num::NonZeroI32::new(process_number)
        .ok_or_else(|| invalid("Chromium did not start"))?;
      let monitor = transport.monitor_exit(process)?;
      self.send(None, "Browser.close", json!({})).run(transport)?;
      transport.wait_for_exit(&monitor)?;

      transport.reap(&mut self._process)
    }
  }
}

#[derive(Clone, Copy)]
pub(crate) enum Diagnostics {
  Disabled,
  Show,
}

impl From<bool> for Diagnostics {
  fn from(show: bool) -> Self {
    match show {
      true => Self::Show,
      false => Self::Disabled,
    }
  }
}

fn deadline(now: Instant) -> io::Result<Instant> {
  now
    .checked_add(IO_WAIT)
    .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
}

fn reply_deadline(now: Instant, method: &str) -> io::Result<Instant> {
  match method {
    "Target.setDiscoverTargets" => now
      .checked_add(STARTUP_WAIT)
      .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut)),
    _ => deadline(now),
  }
}

fn remaining_time(until: Instant, now: Instant) -> io::Result<Duration> {
  until
    .checked_duration_since(now)
    .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
}

fn ready_for_input(pipe: &io::PipeReader, wait: Duration) -> io::Result<()> {
  let timeout = wait;
  let mut descriptors = [WatchSource::from((pipe, Conditions::READABLE))];

  match classify_io(wait_sources(&mut descriptors, Some(&timeout))) {
    Ok(0) => Err(io::Error::from(io::ErrorKind::TimedOut)),
    Ok(_) => Ok(()),
    Err((IoCondition::Interrupted, _interrupted)) => Ok(()),
    Err((_condition, fault)) => Err(io::Error::from(fault)),
  }
}

enum MessageRoom {
  Available(u64),
  Full,
}

#[derive(Debug, PartialEq, Eq)]
enum FrameStatus {
  Incomplete,
  Complete,
}

#[derive(Debug, PartialEq, Eq)]
struct FrameStep {
  consumed: u64,
  status: FrameStatus,
}

fn append_frame_bytes(
  message: &mut Vec<u8>,
  incoming: &[u8],
  room: u64,
) -> Result<FrameStep, Never> {
  let Ok(limit) = index(room);
  let bounded = incoming
    .get(..limit)
    .map_or(incoming, core::convert::identity);
  let piece = match bounded.split_inclusive(|byte| *byte == 0).next() {
    Some(prefix) => prefix,
    None => bounded,
  };
  let Ok(consumed) = fitted::<_, u64>(piece.len());
  let (payload, status) = match piece.split_last() {
    Some((0, payload)) => (payload, FrameStatus::Complete),
    Some(_) | None => (piece, FrameStatus::Incomplete),
  };

  message.extend_from_slice(payload);

  Ok(FrameStep { consumed, status })
}

#[cfg(test)]
mod frame_tests {
  use super::{FrameStatus, FrameStep, append_frame_bytes};

  #[test]
  fn fragments_respect_the_budget_and_leave_the_next_message_unconsumed() {
    let mut message = Vec::new();

    assert_eq!(
      append_frame_bytes(&mut message, b"abc", 2),
      Ok(FrameStep {
        consumed: 2,
        status: FrameStatus::Incomplete
      })
    );
    assert_eq!(message, b"ab");
    assert_eq!(
      append_frame_bytes(&mut message, b"c\0next\0", 8),
      Ok(FrameStep {
        consumed: 2,
        status: FrameStatus::Complete
      })
    );
    assert_eq!(message, b"abc");
  }
}

fn message_room(bytes: &[u8]) -> Result<MessageRoom, Never> {
  let Ok(used) = fitted::<_, u64>(bytes.len());

  Ok(match MESSAGE_LIMIT.within_limits_subtract(used) {
    0 => MessageRoom::Full,
    remaining => MessageRoom::Available(remaining),
  })
}

enum Message {
  Reply(Reply),
  Event(Option<String>, DevtoolsEvent),
  Ignored,
}

struct Reply {
  id: u64,
  session: Option<String>,
  body: ReplyBody,
}

enum ReplyBody {
  Result(Value),
  Error(Value),
  Missing,
}

impl Reply {
  fn outcome(self, method: &str) -> io::Result<Value> {
    match self.body {
      ReplyBody::Result(value) => Ok(value),
      ReplyBody::Error(error) => Err(io::Error::other(format!("{method}: {error}"))),
      ReplyBody::Missing => Err(invalid("Chromium returned a reply without a result")),
    }
  }
}

enum DownloadEnd {
  Completed,
  Canceled,
}

struct PendingDownload {
  address: Option<String>,
  transfer: Option<BrowserTransfer>,
  name: Name,
  site: Option<String>,
}

impl PendingDownload {
  fn publish(self, staging: &Path, id: &Id, completed_at: SystemTime) -> io::Result<()> {
    let save = || {
      console_browser_downloads::LocalDownloads::run(console_browser_downloads::publish(
        staging,
        id,
        &self.name,
        self.site.as_deref(),
        completed_at,
      ))
    };

    match self.transfer {
      Some(job) => job.publish(save),
      None => save(),
    }
  }

  fn prepare(&mut self, mode: Browsing, page: &str) -> Result<(), Never> {
    match mode {
      Browsing::Private => {
        self.address = None;
        self.site = None;
      }
      Browsing::Standard => {
        self.site = self.site.take().or_else(|| {
          let Ok(site) = console_browser_downloads::source_site(page);

          site.map(str::to_owned)
        });
      }
    }

    Ok(())
  }
}

struct ScreencastFrame {
  session: u64,
  image: String,
}

struct TargetInfo {
  id: String,
  context: Option<String>,
  opener: Option<String>,
  url: Option<String>,
  title: Option<String>,
}

#[derive(Clone, Copy)]
enum Direction {
  Previous,
  Next,
}

impl Direction {
  fn history_entry(self, details: &Value) -> Result<Option<&Value>, Never> {
    let adjacent = details
      .get("currentIndex")
      .and_then(Value::as_i64)
      .and_then(|current| match self {
        Self::Previous => current.checked_sub(1),
        Self::Next => current.checked_add(1),
      });
    let position = match adjacent.map(u32::try_from) {
      Some(Ok(page)) => page,
      Some(Err(_outside_history)) => return Ok(None),
      None => return Ok(None),
    };
    let Ok(offset) = index(position);

    Ok(
      details
        .get("entries")
        .and_then(|entries| entries.get(offset))
        .and_then(|entry| entry.get("id")),
    )
  }
}

#[derive(Clone, Copy)]
struct HistoryRequest {
  id: u64,
  direction: Direction,
}

#[derive(Clone, Copy)]
enum Appearance {
  Foreground { snapshot: Option<u64> },
  Background,
}

enum ReplyPurpose {
  Snapshot,
  Navigation,
  Article,
  History(Direction),
  Other,
}

struct EncodedFrame(String);

impl Merge for EncodedFrame {
  fn merge(self, later: Self) -> Result<Self, Never> {
    Ok(later)
  }
}

enum Delivery {
  Available,
  WaitingForRelease(Batch<EncodedFrame>),
}

impl Delivery {
  fn offer(&mut self, image: String) -> Result<Option<String>, Never> {
    match self {
      Self::Available => Ok(Some(image)),
      Self::WaitingForRelease(pending) => {
        let Ok(()) = pending.accumulate(EncodedFrame(image));
        Ok(None)
      }
    }
  }

  #[doc = "Hiding or navigating discards the queued picture. The displayed"]
  #[doc = "buffer remains in use until the parent sends Release."]
  fn take_pending(&mut self) -> Result<Option<String>, Never> {
    match self {
      Self::Available => Ok(None),
      Self::WaitingForRelease(pending) => {
        let Ok(frame) = pending.flush();
        Ok(frame.map(|EncodedFrame(image)| image))
      }
    }
  }

  fn release(&mut self) -> Result<Option<String>, Never> {
    let Ok(frame) = self.take_pending();
    *self = Self::Available;
    Ok(frame)
  }
}

#[test]
fn release_selects_only_the_newest_frame_for_the_current_page() {
  let mut delivery = Delivery::WaitingForRelease(Batch::Empty);
  assert_eq!(delivery.offer(String::from("old page")), Ok(None));
  let Ok(_discarded) = delivery.take_pending();
  assert_eq!(delivery.take_pending(), Ok(None));
  assert_eq!(delivery.offer(String::from("first")), Ok(None));
  assert_eq!(delivery.offer(String::from("second")), Ok(None));
  assert_eq!(delivery.release(), Ok(Some(String::from("second"))));
  assert_eq!(delivery.release(), Ok(None));
  assert_eq!(
    delivery.offer(String::from("third")),
    Ok(Some(String::from("third")))
  );
}

#[derive(PartialEq, Eq)]
enum PageRoute {
  Known,
  Unknown,
}

impl From<bool> for PageRoute {
  fn from(known: bool) -> Self {
    match known {
      true => Self::Known,
      false => Self::Unknown,
    }
  }
}

enum PageIdentifier<'a> {
  Session(&'a str),
  Target(&'a str),
}

struct PageTarget {
  id: String,
  session: String,
  address: String,
}

fn create_context(pipe: &mut Pipe) -> io::Result<String> {
  let result = LocalDebuggingTransport::run(pipe.call(
    None,
    "Target.createBrowserContext",
    json!({ "disposeOnDetach": true }),
  ))?;

  result
    .get("browserContextId")
    .and_then(Value::as_str)
    .map(str::to_owned)
    .ok_or_else(|| invalid("Chromium did not identify its private browser context"))
}

fn open_target_in_context(
  pipe: &mut Pipe,
  context: &str,
  mode: Browsing,
) -> io::Result<(String, String)> {
  requests::permissions(pipe, context, mode)?;
  open_target_name(pipe, context, mode)
}

fn open_target_name(
  pipe: &mut Pipe,
  context: &str,
  mode: Browsing,
) -> io::Result<(String, String)> {
  let new_page = json!({ "url": "about:blank", "browserContextId": context });
  let devtools = &mut *pipe;
  let page = LocalDebuggingTransport::run(devtools.call(None, "Target.createTarget", new_page))?;
  let target_name = page
    .get("targetId")
    .and_then(Value::as_str)
    .ok_or_else(|| invalid("Chromium did not identify its page target"))?;
  let target = target_name.to_owned();
  let session = attach(devtools, &target, mode)?;
  let info = LocalDebuggingTransport::run(devtools.call(
    None,
    "Target.getTargetInfo",
    json!({ "targetId": target }),
  ))?;

  let owner = info
    .pointer("/targetInfo/browserContextId")
    .and_then(Value::as_str);
  let () = (owner == Some(context))
    .then_some(())
    .ok_or_else(|| invalid("Chromium placed a tab outside its private context"))?;

  Ok((target, session))
}

const BROWSER_WORLD: &str = "console-browser";

fn attach(pipe: &mut Pipe, target: &str, mode: Browsing) -> io::Result<String> {
  let attached = LocalDebuggingTransport::run(pipe.call(
    None,
    "Target.attachToTarget",
    json!({ "targetId": target, "flatten": true }),
  ))?;
  let session = attached
    .get("sessionId")
    .and_then(Value::as_str)
    .ok_or_else(|| invalid("Chromium did not attach its page"))?;

  match enable_page(pipe, session, mode) {
    Ok(()) => Ok(session.to_owned()),
    Err(fault) => {
      let Ok(()) = pipe.budgets.forget(session);
      Err(fault)
    }
  }
}

fn enable_page(pipe: &mut Pipe, session: &str, mode: Browsing) -> io::Result<()> {
  LocalDebuggingTransport::run(pipe.call(Some(session), "Page.enable", json!({})))?;
  requests::install(pipe, session, mode)?;
  enable_page_install_page_policy(pipe, session)
}

fn enable_page_install_page_policy(pipe: &mut Pipe, session: &str) -> io::Result<()> {
  hardware::install(pipe, session)?;
  install_page_policy(pipe, session)?;
  LocalDebuggingTransport::run(pipe.call(
    Some(session),
    "Page.setInterceptFileChooserDialog",
    json!({ "enabled": true }),
  ))?;
  LocalDebuggingTransport::run(pipe.call(
    Some(session),
    "Emulation.setEmulatedMedia",
    json!({ "features": [{ "name": "prefers-color-scheme", "value": "dark" }] }),
  ))?;
  Ok(())
}

fn install_page_policy(pipe: &mut Pipe, session: &str) -> io::Result<()> {
  LocalDebuggingTransport::run(pipe.call(Some(session), "Runtime.enable", json!({})))?;
  LocalDebuggingTransport::run(pipe.call(
    Some(session),
    "Runtime.addBinding",
    json!({ "name": TITLE_BINDING, "executionContextName": BROWSER_WORLD }),
  ))?;
  LocalDebuggingTransport::run(pipe.call(
    Some(session),
    "Page.addScriptToEvaluateOnNewDocument",
    json!({ "worldName": BROWSER_WORLD, "source": tracking::SCRIPT }),
  ))?;
  Ok(())
}

#[must_use = "run the effect to sample the completion time"]
fn completion_time<'clock, Clock: WallClock>() -> impl Effect<SystemTime, io::Error, &'clock Clock>
{
  |clock: &mut &'clock Clock| {
    let Ok(time) = wall_time().run(clock);
    let observed = match time {
      UnixTime::SinceEpoch(duration) => UNIX_EPOCH.checked_add(duration),
      UnixTime::BeforeEpoch(duration) => UNIX_EPOCH.checked_sub(duration),
    };

    observed.ok_or_else(|| invalid("the download time is outside the system clock's range"))
  }
}

struct Chromium {
  channel: OwnedFd,
  mode: Browsing,
  target: String,
  session: String,
  openers: Vec<PageTarget>,
  viewport: Size<u32>,
  pointer: Point<f64>,
  appearance: Appearance,
  frame: Delivery,
  history: Option<HistoryRequest>,
  reader: reading::State,
  navigation_request: Option<u64>,
  file_chooser: Option<u64>,
  zoom: u16,
  address: String,
  staging: Option<PathBuf>,
  downloads: HashMap<Id, PendingDownload>,
  context: String,
}

impl Chromium {
  fn start(
    pipe: &mut Pipe,
    context: &str,
    host::Attachment { channel, mode }: host::Attachment,
  ) -> io::Result<Self> {
    let (target, session) = open_target_in_context(pipe, context, mode)?;
    let staging = pipe.staging.as_ref().map(|area| area.as_ref().to_owned());
    Self::configure_downloads(pipe, context, staging.as_deref())?;
    let Ok(reading) = reading::Reading::initialize(&(), None);
    let mut browser = Self {
      channel,
      mode,
      target,
      session,
      openers: Vec::new(),
      viewport: Size {
        width: 1,
        height: 1,
      },
      pointer: Point { x: 0.0, y: 0.0 },
      appearance: Appearance::Foreground { snapshot: None },
      frame: Delivery::Available,
      history: None,
      reader: reading.state,
      navigation_request: None,
      file_chooser: None,
      zoom: 100,
      address: "about:blank".to_owned(),
      staging,
      downloads: HashMap::new(),
      context: context.to_owned(),
    };
    browser.resize(
      pipe,
      Size {
        width: 1100,
        height: 700,
      },
    )?;
    browser.command(pipe, "Page.bringToFront", json!({}))?;
    browser.start_screencast(pipe)?;

    Ok(browser)
  }

  fn configure_downloads(
    pipe: &mut Pipe,
    context: &str,
    staging: Option<&Path>,
  ) -> io::Result<()> {
    let download_settings = match staging.and_then(Path::to_str) {
      Some(path) => json!({
        "behavior": "allowAndName", "downloadPath": path, "eventsEnabled": true, "browserContextId": context
      }),
      None => json!({ "behavior": "deny", "eventsEnabled": true, "browserContextId": context }),
    };

    LocalDebuggingTransport::run(pipe.call(
      None,
      "Browser.setDownloadBehavior",
      download_settings,
    ))?;

    Ok(())
  }

  fn command(&mut self, pipe: &mut Pipe, method: &str, parameters: Value) -> io::Result<u64> {
    LocalDebuggingTransport::run(pipe.send(Some(&self.session), method, parameters))
  }

  fn start_screencast(&mut self, pipe: &mut Pipe) -> io::Result<()> {
    self.command(
      pipe,
      "Page.startScreencast",
      json!({ "format": "png", "maxWidth": MAX_SIDE, "maxHeight": MAX_SIDE }),
    )?;
    Ok(())
  }

  fn snapshot(&mut self, pipe: &mut Pipe) -> io::Result<()> {
    match (self.appearance, self.address.as_str()) {
      (Appearance::Background, _) | (Appearance::Foreground { .. }, "about:blank") => Ok(()),
      (Appearance::Foreground { .. }, _) => {
        let command = self.command(
          pipe,
          "Page.captureScreenshot",
          json!({ "format": "png", "captureBeyondViewport": false }),
        )?;
        self.appearance = Appearance::Foreground {
          snapshot: Some(command),
        };
        Ok(())
      }
    }
  }

  fn clear_snapshot(&mut self) -> Result<(), Never> {
    match &mut self.appearance {
      Appearance::Foreground { snapshot } => *snapshot = None,
      Appearance::Background => {}
    }

    Ok(())
  }

  fn show(&mut self, pipe: &mut Pipe) -> io::Result<()> {
    match self.appearance {
      Appearance::Foreground { .. } => Ok(()),
      Appearance::Background => {
        self.appearance = Appearance::Foreground { snapshot: None };
        self.command(pipe, "Page.bringToFront", json!({}))?;
        self.start_screencast(pipe)?;
        self.snapshot(pipe)
      }
    }
  }

  fn hide(&mut self, pipe: &mut Pipe) -> io::Result<()> {
    match self.appearance {
      Appearance::Background => return Ok(()),
      Appearance::Foreground { .. } => self.appearance = Appearance::Background,
    }

    self.command(pipe, "Page.stopScreencast", json!({}))?;

    let Ok(_discarded) = self.frame.take_pending();
    Ok(())
  }

  fn resize(&mut self, pipe: &mut Pipe, size: Size<u32>) -> io::Result<()> {
    let viewport = Size {
      width: size.width.clamp(1, MAX_SIDE),
      height: size.height.clamp(1, MAX_SIDE),
    };

    match ViewportChange::from(viewport == self.viewport) {
      ViewportChange::Current => Ok(()),
      ViewportChange::Resize => self.apply_viewport(pipe, viewport),
    }
  }

  fn apply_viewport(&mut self, pipe: &mut Pipe, viewport: Size<u32>) -> io::Result<()> {
    self.command(pipe, "Emulation.setDeviceMetricsOverride", json!({
      "width": viewport.width, "height": viewport.height, "deviceScaleFactor": 1, "mobile": false
    }))?;
    self.viewport = viewport;
    Ok(())
  }

  fn event(&self, event: &Event, descriptor: Option<&OwnedFd>) -> io::Result<()> {
    let Ok(line) = encoded_event(event);

    console_browser_renderer::LocalRenderer::run(console_browser_renderer::send(
      self.channel.as_fd(),
      &line,
      descriptor,
    ))
  }

  fn control(&mut self, pipe: &mut Pipe, request: Request) -> io::Result<()> {
    match request {
      Request::Open(address) => self.open(pipe, address),
      Request::Resize(size) => self.resize(pipe, size),
      Request::Reload => self.command(pipe, "Page.reload", json!({})).map(|_| ()),
      Request::Input(input) => self.input(pipe, input),
      Request::Command(command) => self.page_command(pipe, command),
    }
  }

  fn open(&mut self, pipe: &mut Pipe, address: String) -> io::Result<()> {
    let unchanged = matches!(
      (
        address.as_str(),
        self.address.as_str(),
        &self.navigation_request
      ),
      ("about:blank", "about:blank", None)
    );

    match NavigationChange::from(unchanged) {
      NavigationChange::Current => self.event(&Event::Load(LoadEvent::Finished), None),
      NavigationChange::Navigate => self.navigate(pipe, address),
    }
  }

  fn navigate(&mut self, pipe: &mut Pipe, address: String) -> io::Result<()> {
    self.file_chooser = None;
    let Ok(()) = self.clear_snapshot();
    self.event(&Event::Load(LoadEvent::Started), None)?;
    let command = self.command(pipe, "Page.navigate", json!({ "url": address }))?;
    self.navigation_request = Some(command);
    Ok(())
  }

  fn input(&mut self, pipe: &mut Pipe, input: PageInput) -> io::Result<()> {
    match input {
      PageInput::Click(at) => self.click(pipe, at),
      PageInput::Scroll(by) => self.command(pipe, "Input.dispatchMouseEvent", json!({
        "type": "mouseWheel", "x": self.pointer.x, "y": self.pointer.y, "deltaX": by.x, "deltaY": by.y
      })).map(|_| ()),
      PageInput::Text(text) | PageInput::Paste(text) => self.command(pipe, "Input.insertText", json!({ "text": text })).map(|_| ()),
      PageInput::Key(key) => self.key(pipe, &key),
    }
  }

  fn click(&mut self, pipe: &mut Pipe, at: Point<f64>) -> io::Result<()> {
    self.pointer = at;

    for state in ["mousePressed", "mouseReleased"] {
      self.command(
        pipe,
        "Input.dispatchMouseEvent",
        json!({
          "type": state, "button": "left", "clickCount": 1, "x": at.x, "y": at.y
        }),
      )?;
    }

    Ok(())
  }

  fn page_command(&mut self, pipe: &mut Pipe, command: PageCommand) -> io::Result<()> {
    match command {
      PageCommand::Tab(tab) => self.tab_command(pipe, tab),
      PageCommand::Extract(request) => self.extract(pipe, request),
      PageCommand::Find { text, direction } => self.find(pipe, &text, direction),
      PageCommand::Zoom(percent) => {
        self.zoom = percent.clamp(50, 200);
        let Ok(()) = self.apply_zoom(pipe);
        Ok(())
      }
      PageCommand::Upload { chooser, location } => self.upload(pipe, chooser, &location),
    }
  }

  fn tab_command(&mut self, pipe: &mut Pipe, command: TabCommand) -> io::Result<()> {
    match command {
      TabCommand::Back => self.request_history(pipe, Direction::Previous),
      TabCommand::Forward => self.request_history(pipe, Direction::Next),
      TabCommand::Stop => self
        .command(pipe, "Page.stopLoading", json!({}))
        .map(|_| ()),
      TabCommand::ClosePopup => self.close_popup(pipe),
      TabCommand::Visible(visible) => self.visibility(pipe, TabVisibility::from(visible)),
    }
  }

  fn visibility(&mut self, pipe: &mut Pipe, visibility: TabVisibility) -> io::Result<()> {
    match visibility {
      TabVisibility::Shown => self.show(pipe),
      TabVisibility::Hidden => self.hide(pipe),
    }
  }

  fn close_popup(&mut self, pipe: &mut Pipe) -> io::Result<()> {
    match self.openers.as_slice() {
      [_, ..] => {
        LocalDebuggingTransport::run(pipe.send(
          None,
          "Target.closeTarget",
          json!({ "targetId": self.target }),
        ))?;
      }
      [] => {}
    }

    Ok(())
  }

  fn extract(&mut self, pipe: &mut Pipe, request: TextRequest) -> io::Result<()> {
    match request {
      TextRequest::Article(id) => self.advance_reader(pipe, reading::Request::Start(id)),
      TextRequest::Selection(_) => {
        let Ok(script) = request.script();
        let Ok(selection) = self.page_tool(pipe, &script);
        let text = match selection
          .get("result")
          .and_then(|result| result.get("value"))
          .and_then(Value::as_str)
        {
          Some(present) => present,
          None => "",
        };
        let Ok(reply) = request.reply(text.to_owned());
        self.event(&reply, None)
      }
    }
  }

  fn find(&mut self, pipe: &mut Pipe, text: &str, direction: FindDirection) -> io::Result<()> {
    let Ok(expression) = page_tools::find(text, direction);
    let Ok(result) = self.page_tool(pipe, &expression);
    let found = result
      .get("result")
      .and_then(|reply| reply.get("value"))
      .and_then(Value::as_bool)
      == Some(true);

    self.event(&Event::Update(PageUpdate::FindResult(found)), None)
  }

  fn request_history(&mut self, pipe: &mut Pipe, direction: Direction) -> io::Result<()> {
    let id = self.command(pipe, "Page.getNavigationHistory", json!({}))?;
    self.history = Some(HistoryRequest { id, direction });

    Ok(())
  }

  fn evaluate_privately(&mut self, pipe: &mut Pipe, expression: &str) -> io::Result<Value> {
    let devtools = pipe;
    let tree = LocalDebuggingTransport::run(devtools.call(
      Some(&self.session),
      "Page.getFrameTree",
      json!({}),
    ))?;
    let frame = tree
      .get("frameTree")
      .and_then(|tree_2| tree_2.get("frame"))
      .and_then(|frame| frame.get("id"))
      .and_then(Value::as_str)
      .ok_or_else(|| invalid("Chromium page has no main frame"))?;
    let world = LocalDebuggingTransport::run(devtools.call(
      Some(&self.session),
      "Page.createIsolatedWorld",
      json!({ "frameId": frame, "worldName": "console-page-tools" }),
    ))?;
    let context = world
      .get("executionContextId")
      .and_then(Value::as_u64)
      .ok_or_else(|| invalid("Chromium could not open the page tools"))?;
    LocalDebuggingTransport::run(devtools.call(
      Some(&self.session),
      "Runtime.evaluate",
      json!({ "contextId": context, "expression": expression, "returnByValue": true }),
    ))
  }

  fn page_tool(
    &mut self,
    pipe: &mut Pipe,
    expression: &str,
  ) -> core::result::Result<Value, console_core_never::Never> {
    Ok(match self.evaluate_privately(pipe, expression) {
      Ok(result) => result,
      Err(fault) => {
        console_core_logging::debug!("Chromium page tool unavailable: {}", fault.kind());
        Value::Null
      }
    })
  }

  fn apply_zoom(
    &mut self,
    pipe: &mut Pipe,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(script) = page_tools::zoom(self.zoom);
    let Ok(_discarded_reply) = self.page_tool(pipe, &script);

    Ok(())
  }

  fn upload(&mut self, pipe: &mut Pipe, chooser: u64, location: &str) -> io::Result<()> {
    match self.file_chooser.cmp(&Some(chooser)) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        return Ok(());
      }
      std::cmp::Ordering::Equal => {}
    }

    let Ok(checked) = Self::upload_path(location);
    let name = match checked {
      Some(name) => name,
      None => return Ok(()),
    };

    self.command(
      pipe,
      "DOM.setFileInputFiles",
      json!({ "backendNodeId": chooser, "files": [name] }),
    )?;
    self.file_chooser = None;
    Ok(())
  }

  fn upload_path(location: &str) -> Result<Option<String>, Never> {
    let Ok(decoded) = console_operating_system_file_uniform_resource_locators::path(location);
    let path = match decoded.reject(|candidate| !candidate.is_absolute()) {
      Some(path) => path,
      None => return Ok(None),
    };
    let metadata = open_path_descriptor(&path).and_then(|opened| descriptor_metadata(&opened));

    Ok(match metadata {
      Ok(attributes) => {
        let kind = attributes.kind;
        path
          .to_str()
          .reject(|_| matches!(kind, EntryKind::Other))
          .map(str::to_owned)
      }
      Err(fault) => {
        console_core_logging::debug!("Chromium upload file unavailable: {}", fault.kind());
        None
      }
    })
  }

  fn key(&mut self, pipe: &mut Pipe, key: &str) -> io::Result<()> {
    let Ok(named) = PageKey::named(key);
    let code = match named {
      Some(code) => code,
      None => return Ok(()),
    };

    for state in ["rawKeyDown", "keyUp"] {
      self.command(
        pipe,
        "Input.dispatchKeyEvent",
        json!({
          "type": state, "key": code.key, "code": code.key, "windowsVirtualKeyCode": code.virtual_code
        }),
      )?;
    }

    Ok(())
  }

  fn reply(&mut self, pipe: &mut Pipe, reply: Reply) -> io::Result<()> {
    let Ok(purpose) = self.reply_purpose(reply.id);
    let result = match reply.body {
      ReplyBody::Result(value) => Some(value),
      ReplyBody::Error(_) | ReplyBody::Missing => None,
    };

    match purpose {
      ReplyPurpose::Snapshot => self.snapshot_reply(result),
      ReplyPurpose::Navigation => self.navigation_reply(result),
      ReplyPurpose::Article => self.advance_reader(
        pipe,
        reading::Request::Reply {
          command_id: reply.id,
          result,
        },
      ),
      ReplyPurpose::History(direction) => {
        self.history = None;
        self.visit_history(pipe, direction, result.as_ref())
      }
      ReplyPurpose::Other => Ok(()),
    }
  }

  fn reply_purpose(&self, id: u64) -> Result<ReplyPurpose, Never> {
    let Ok(snapshot) = self.pending_snapshot();
    let Ok(awaiting) = self.reader.awaiting();
    let history = self.history.reject(|request| request.id != id);

    Ok(
      match (
        snapshot == Some(id),
        self.navigation_request == Some(id),
        awaiting == Some(id),
        history,
      ) {
        (true, _, _, _) => ReplyPurpose::Snapshot,
        (_, true, _, _) => ReplyPurpose::Navigation,
        (_, _, true, _) => ReplyPurpose::Article,
        (_, _, _, Some(request)) => ReplyPurpose::History(request.direction),
        (_, _, _, None) => ReplyPurpose::Other,
      },
    )
  }

  fn pending_snapshot(&self) -> Result<Option<u64>, Never> {
    Ok(match self.appearance {
      Appearance::Foreground { snapshot } => snapshot,
      Appearance::Background => None,
    })
  }

  fn snapshot_reply(&mut self, result: Option<Value>) -> io::Result<()> {
    let Ok(()) = self.clear_snapshot();
    let data = result
      .as_ref()
      .and_then(|value| value.get("data"))
      .and_then(Value::as_str);

    match data {
      Some(image) => self.offer_frame(image.to_owned()),
      None => Ok(()),
    }
  }

  fn navigation_reply(&mut self, result: Option<Value>) -> io::Result<()> {
    self.navigation_request = None;
    let download = result
      .as_ref()
      .and_then(|value| value.get("isDownload"))
      .and_then(Value::as_bool);

    match download {
      Some(true) => {
        self.event(&Event::Address(self.address.clone()), None)?;
        self.event(&Event::Load(LoadEvent::Finished), None)
      }
      Some(false) | None => Ok(()),
    }
  }

  fn advance_reader(&mut self, pipe: &mut Pipe, request: reading::Request) -> io::Result<()> {
    let Ok(effect) = reading::Reading::apply_to(&mut self.reader, request);

    use reading::Effect;
    let outgoing = match effect {
      Some(Effect::FindMainFrame) => self.command(pipe, "Page.getFrameTree", json!({})),
      Some(Effect::CreateWorld(frame)) => self.command(
        pipe,
        "Page.createIsolatedWorld",
        json!({ "frameId": frame, "worldName": "console-reader" }),
      ),
      Some(Effect::ReadText(context)) => {
        let Ok(script) = page_tools::article();
        self.command(
          pipe,
          "Runtime.evaluate",
          json!({ "contextId": context, "expression": script, "returnByValue": true }),
        )
      }
      Some(Effect::Publish { id, text }) => {
        return self.event(
          &Event::Update(PageUpdate::Text(TextRequest::Article(id), text)),
          None,
        );
      }
      None => return Ok(()),
    };
    self.reader_sent(outgoing)
  }

  fn reader_sent(&mut self, outgoing: io::Result<u64>) -> io::Result<()> {
    let command = outgoing?;
    let Ok(sent) = reading::Reading::handle(
      std::mem::take(&mut self.reader),
      reading::Request::Sent(command),
    );
    self.reader = sent.state;

    Ok(())
  }

  fn visit_history(
    &mut self,
    pipe: &mut Pipe,
    direction: Direction,
    details: Option<&Value>,
  ) -> io::Result<()> {
    let entry = details.and_then(|history| {
      let Ok(adjacent) = direction.history_entry(history);
      adjacent
    });

    match entry {
      Some(id) => {
        self.command(
          pipe,
          "Page.navigateToHistoryEntry",
          json!({ "entryId": id }),
        )?;
      }
      None => {}
    }

    Ok(())
  }

  fn devtools_event(
    &mut self,
    pipe: &mut Pipe,
    event: DevtoolsEvent,
    clock: &impl WallClock,
  ) -> io::Result<()> {
    match event {
      DevtoolsEvent::Page(page) => self.page_event(pipe, page),
      DevtoolsEvent::Target(target) => self.target_event(pipe, target),
      DevtoolsEvent::Download(download) => self.download_event(pipe, download, clock),
    }
  }

  fn page_event(&mut self, pipe: &mut Pipe, event: PageEvent) -> io::Result<()> {
    match event {
      PageEvent::Screencast(frame) => self.frame(pipe, frame),
      PageEvent::LoadEventFired => self.load_completed(pipe),
      PageEvent::TitleChanged(title) => self.event(&Event::Title(title), None),
      PageEvent::FileChooser(id) => {
        self.file_chooser = Some(id);
        self.event(&Event::Update(PageUpdate::FileChooser(id)), None)
      }
    }
  }

  fn target_event(&mut self, pipe: &mut Pipe, event: TargetEvent) -> io::Result<()> {
    match event {
      TargetEvent::Crashed(target) => self.crashed(&target),
      TargetEvent::Changed(info) => self.target_info(info),
      TargetEvent::Created(info) => self.open_popup(pipe, info),
      TargetEvent::Closed(id) => self.target_closed(pipe, &id),
    }
  }

  fn crashed(&self, target: &str) -> io::Result<()> {
    match target.cmp(&self.target) {
      std::cmp::Ordering::Equal => Err(io::Error::other("the Chromium page process exited")),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Ok(()),
    }
  }

  fn download_event(
    &mut self,
    pipe: &mut Pipe,
    event: DownloadEvent,
    clock: &impl WallClock,
  ) -> io::Result<()> {
    match event {
      DownloadEvent::Started(id, download) => self.download_started(id, download),
      DownloadEvent::Progress(id) => self.download_progress(pipe, id),
      DownloadEvent::Ended(id, state) => self.download_ended(id, state, clock),
    }
  }

  fn download_progress(&mut self, pipe: &mut Pipe, id: Id) -> io::Result<()> {
    match self
      .downloads
      .get(&id)
      .and_then(|job| job.transfer.as_ref())
      .map(BrowserTransfer::activity)
    {
      Some(Ok(Activity::Idle)) => {
        let Ok(guid) = id.as_str();
        LocalDebuggingTransport::run(pipe.send(
          None,
          "Browser.cancelDownload",
          json!({"guid":guid, "browserContextId":self.context}),
        ))?;
        self.downloads.remove(&id);
      }
      Some(Err(fault)) => console_core_logging::warn!("checking browser download: {fault}"),
      Some(Ok(Activity::Running)) | None => {}
    }

    Ok(())
  }

  fn download_started(&mut self, id: Id, mut download: PendingDownload) -> io::Result<()> {
    let Ok(()) = download.prepare(self.mode, &self.address);
    let Ok(filename) = download.name.as_str();
    let Ok(guid) = id.as_str();

    match (download.address.take(), self.staging.as_ref()) {
      (Some(address), Some(_)) => {
        match BrowserTransfer::track(console_program_contract::background_job::Work::Download(
          console_program_contract::background_job::DownloadJob::Browser {
            id: guid.to_owned(),
            address,
            filename: filename.to_owned(),
          },
        )) {
          Ok(transfer) => download.transfer = Some(transfer),
          Err(fault) => {
            console_core_logging::warn!("saving browser download request: {fault}")
          }
        }
      }
      _ => {}
    }

    self.event(
      &Event::Update(PageUpdate::Download(
        DownloadState::Started,
        filename.to_owned(),
      )),
      None,
    )?;
    self.downloads.insert(id, download);
    Ok(())
  }

  fn load_completed(&mut self, pipe: &mut Pipe) -> io::Result<()> {
    match self.zoom {
      100 => {}
      _ => {
        let Ok(()) = self.apply_zoom(pipe);
      }
    }

    self.event(&Event::Load(LoadEvent::Finished), None)?;
    self.snapshot(pipe)
  }

  fn route(&self, identifier: PageIdentifier<'_>) -> Result<PageRoute, Never> {
    let known = match identifier {
      PageIdentifier::Session(session) => std::iter::once(&self.session)
        .chain(self.openers.iter().map(|page| &page.session))
        .any(|known| known == session),
      PageIdentifier::Target(target) => std::iter::once(&self.target)
        .chain(self.openers.iter().map(|page| &page.id))
        .any(|known| known == target),
    };
    Ok(PageRoute::from(known))
  }

  fn download_ended(
    &mut self,
    id: Id,
    state: DownloadEnd,
    clock: &impl WallClock,
  ) -> io::Result<()> {
    let download = match self.downloads.remove(&id) {
      Some(pending) => pending,
      None => return Ok(()),
    };
    let Ok(name) = download.name.as_str();
    let filename = name.to_owned();
    let outcome = match (state, self.staging.as_deref()) {
      (DownloadEnd::Completed, Some(staging)) => {
        let Ok(saved) = Self::publish_download(download, staging, &id, clock);
        saved
      }
      (DownloadEnd::Completed, None) | (DownloadEnd::Canceled, _) => DownloadState::Failed,
    };

    self.event(
      &Event::Update(PageUpdate::Download(outcome, filename)),
      None,
    )
  }

  fn publish_download(
    download: PendingDownload,
    staging: &Path,
    id: &Id,
    mut clock: &impl WallClock,
  ) -> Result<DownloadState, Never> {
    let saved = completion_time()
      .run(&mut clock)
      .and_then(|time| download.publish(staging, id, time));

    Ok(match saved {
      Ok(()) => DownloadState::Saved,
      Err(fault) => {
        console_core_logging::warn!("could not save browser download: {}", fault.kind());
        DownloadState::Failed
      }
    })
  }

  fn target_info(&mut self, info: TargetInfo) -> io::Result<()> {
    match info.id.cmp(&self.target) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Ok(()),
    }

    self.update_address(info.url)?;

    match info.title {
      Some(title) => self.event(&Event::Title(title), None),
      None => Ok(()),
    }
  }

  fn update_address(&mut self, address: Option<String>) -> io::Result<()> {
    match address
      .reject(|url| url == &self.address)
      .reject(|url| url.starts_with("chrome-error:"))
    {
      Some(url) => {
        self.file_chooser = None;
        self.address = url.clone();
        self.event(&Event::Address(url), None)
      }
      None => Ok(()),
    }
  }

  fn open_popup(&mut self, pipe: &mut Pipe, info: TargetInfo) -> io::Result<()> {
    match info.opener.as_deref().cmp(&Some(self.target.as_str())) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Ok(()),
      std::cmp::Ordering::Equal => {}
    }

    match self.openers.len().cmp(&5) {
      std::cmp::Ordering::Greater | std::cmp::Ordering::Equal => {
        Self::decline_popup(pipe, info.id)
      }
      std::cmp::Ordering::Less => self.attach_popup(pipe, info),
    }
  }

  fn decline_popup(pipe: &mut Pipe, target: String) -> io::Result<()> {
    LocalDebuggingTransport::run(pipe.send(
      None,
      "Target.closeTarget",
      json!({ "targetId": target }),
    ))
    .map(|_| ())
  }

  fn attach_popup(&mut self, pipe: &mut Pipe, info: TargetInfo) -> io::Result<()> {
    let session = match attach(pipe, &info.id, self.mode) {
      Ok(session) => session,
      Err(fault) => {
        console_core_logging::debug!("Chromium popup unavailable: {}", fault.kind());
        return Self::decline_popup(pipe, info.id);
      }
    };

    self.command(pipe, "Page.stopScreencast", json!({}))?;
    let address = info
      .url
      .reject(String::is_empty)
      .map_or_else(|| "about:blank".to_owned(), core::convert::identity);
    self.openers.push(PageTarget {
      id: std::mem::replace(&mut self.target, info.id),
      session: std::mem::replace(&mut self.session, session),
      address: std::mem::replace(&mut self.address, address),
    });
    self.event(&Event::Update(PageUpdate::Popup(true)), None)?;
    self.page_changed(pipe)
  }

  fn target_closed(&mut self, pipe: &mut Pipe, id: &str) -> io::Result<()> {
    match id.cmp(self.target.as_str()) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        self.openers.retain(|page| page.id != id);
        return Ok(());
      }
      std::cmp::Ordering::Equal => {}
    }

    let previous = self
      .openers
      .pop()
      .ok_or_else(|| invalid("Chromium closed its page"))?;
    self.target = previous.id;
    self.session = previous.session;
    let info = LocalDebuggingTransport::run(pipe.call(
      None,
      "Target.getTargetInfo",
      json!({ "targetId": self.target }),
    ))?;
    self.address = info
      .get("targetInfo")
      .and_then(|info_2| info_2.get("url"))
      .and_then(Value::as_str)
      .map_or(previous.address, str::to_owned);
    self.page_changed(pipe)?;
    self.event(
      &Event::Update(PageUpdate::Popup(!self.openers.is_empty())),
      None,
    )
  }

  fn clear_page_requests(&mut self) -> Result<(), Never> {
    self.history = None;
    self.file_chooser = None;
    self.navigation_request = None;
    let Ok(()) = self.clear_snapshot();
    let Ok(reader) = reading::Reading::initialize(&(), None);
    self.reader = reader.state;

    let Ok(_discarded) = self.frame.take_pending();
    Ok(())
  }

  fn resume_painting(&mut self, pipe: &mut Pipe) -> io::Result<()> {
    match self.appearance {
      Appearance::Foreground { .. } => {
        self.command(pipe, "Page.bringToFront", json!({}))?;
        self.start_screencast(pipe)
      }
      Appearance::Background => Ok(()),
    }
  }

  fn page_changed(&mut self, pipe: &mut Pipe) -> io::Result<()> {
    let Ok(()) = self.clear_page_requests();
    self.apply_viewport(pipe, self.viewport)?;
    self.resume_painting(pipe)?;
    self.event(&Event::Load(LoadEvent::Started), None)?;
    self.event(&Event::Address(self.address.clone()), None)?;
    self.load_completed(pipe)
  }

  fn frame(&mut self, pipe: &mut Pipe, frame: ScreencastFrame) -> io::Result<()> {
    self.command(
      pipe,
      "Page.screencastFrameAck",
      json!({ "sessionId": frame.session }),
    )?;

    match self.appearance {
      Appearance::Foreground { .. } => {
        self.offer_frame(frame.image)?;
      }
      Appearance::Background => {}
    }

    Ok(())
  }

  fn offer_frame(&mut self, image: String) -> io::Result<()> {
    let Ok(ready) = self.frame.offer(image);

    match ready {
      Some(frame) => self.publish_frame(frame),
      None => Ok(()),
    }
  }

  fn publish_frame(&mut self, encoded: String) -> io::Result<()> {
    let png = console_core_uniform_resource_locators::base64::decode_to_vec(encoded.as_bytes())
      .map_err(io::Error::other)?;
    let size =
      console_core_portable_network_graphics_files::measured(&png).map_err(io::Error::other)?;

    let Ok(status) = self.frame_size(size);

    match status {
      FrameSize::Stale => Ok(()),
      FrameSize::Current => self.deliver_frame(&png, size),
    }
  }

  fn frame_size(&self, size: Size<u32>) -> Result<FrameSize, Never> {
    Ok(match size.width.max(size.height) {
      0..=MAX_SIDE => FrameSize::from(size != self.viewport),
      _ => FrameSize::Stale,
    })
  }

  fn deliver_frame(&mut self, png: &[u8], size: Size<u32>) -> io::Result<()> {
    let picture =
      console_core_portable_network_graphics_files::decoded(png).map_err(io::Error::other)?;
    let layout = FrameLayout::rgba(size)
      .map_err(|_invalid_layout| invalid("invalid Chromium frame dimensions"))?;
    let _pixels = layout
      .pixels(&picture.bytes)
      .map_err(|_wrong_buffer_length| invalid("Chromium sent a short frame"))?;
    let frame = console_browser_renderer::LocalRenderer::run(console_browser_renderer::sealed(
      &picture.bytes,
    ))?;
    self.event(&Event::Frame(size), Some(&frame))?;
    self.frame = Delivery::WaitingForRelease(Batch::Empty);
    Ok(())
  }

  fn parent_request(&mut self, pipe: &mut Pipe) -> io::Result<()> {
    let instruction = console_browser_renderer::LocalRenderer::run(
      console_browser_renderer::instruction(self.channel.as_fd()),
    )?;

    match instruction {
      Some(Instruction::Release) => self.release_frame(),
      Some(Instruction::Command(command)) => self.control(pipe, command),
      None => Ok(()),
    }
  }

  fn release_frame(&mut self) -> io::Result<()> {
    let Ok(ready) = self.frame.release();

    match ready {
      Some(frame) => self.publish_frame(frame),
      None => Ok(()),
    }
  }
}

enum TabVisibility {
  Shown,
  Hidden,
}

impl From<bool> for TabVisibility {
  fn from(visible: bool) -> Self {
    match visible {
      true => Self::Shown,
      false => Self::Hidden,
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn pool_main<Channel: AsFd>(
  profile: PathBuf,
  diagnostics: Diagnostics,
) -> impl Effect<(), io::Error, Channel> {
  move |channel: &mut Channel| {
    LocalDebuggingTransport::run(host::shared(profile, diagnostics, channel.as_fd()))
  }
}

enum ViewportChange {
  Current,
  Resize,
}

impl From<bool> for ViewportChange {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Current,
      false => Self::Resize,
    }
  }
}

enum NavigationChange {
  Current,
  Navigate,
}

impl From<bool> for NavigationChange {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Current,
      false => Self::Navigate,
    }
  }
}

enum FrameSize {
  Stale,
  Current,
}

impl From<bool> for FrameSize {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Stale,
      false => Self::Current,
    }
  }
}

#[cfg(test)]
#[path = "chromium/privacy_check.rs"]
mod privacy_check;

#[cfg(test)]
mod profile_tests {
  use super::*;
  use console_browser_downloads::{DownloadServices, LocalDownloads};
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};

  #[test]
  fn chromium_can_only_read_the_host_policy_and_selected_files() {
    let Ok(command) = Pipe::command(
      Path::new("/policy"),
      Path::new("/selected"),
      None,
      Diagnostics::Disabled,
    );
    let args: Vec<_> = command.get_args().flat_map(|arg| arg.to_str()).collect();
    assert!(args.windows(3).any(|window| window
      == [
        "--ro-bind",
        "/policy/Default/Preferences",
        "/preferences.json"
      ]));
    assert!(
      args
        .windows(2)
        .any(|window| window == ["--tmpfs", "/home/app/chromium"])
    );
    assert!(args.contains(&"--user-data-dir=/home/app/chromium"));
    assert!(!args.contains(&"--bind"));
  }

  fn cookies(pipe: &mut Pipe, id: &str) -> io::Result<Value> {
    let result = LocalDebuggingTransport::run(pipe.call(
      None,
      "Storage.getCookies",
      json!({"browserContextId": id}),
    ))?;
    result
      .get("cookies")
      .cloned()
      .ok_or_else(|| invalid("missing cookie list"))
  }

  #[test]
  #[ignore = "requires installed Chromium and user namespaces for Bubblewrap"]
  fn private_storage_isolated_in_live_chromium() -> io::Result<()> {
    let mut downloads = LocalDownloads::default();
    let area =
      Staging::temporary("browser-profile-check").run(downloads.temporary_directories())?;
    let root = area.as_ref();
    LocalFiles::run(filesystem::create_private_directory(&root.join("selected")))?;
    let mut pipe = Pipe::start_with(
      root.to_owned(),
      Diagnostics::Disabled,
      None,
      &mut LocalDebuggingTransport,
    )?;
    let first = check_create_context(&mut pipe)?;
    check_fresh_context(root, &mut pipe, first)
  }

  #[cfg(test)]
  fn check_create_context(pipe: &mut Pipe) -> io::Result<String> {
    let first = create_context(pipe)?;
    let second = create_context(pipe)?;
    let (_, session) = open_target_in_context(pipe, &first, Browsing::Private)?;
    privacy_check::verify(pipe, &session)?;
    check_isolation(pipe, [&first, &second])?;
    Ok(first)
  }

  #[cfg(test)]
  fn check_fresh_context(root: &Path, pipe: &mut Pipe, first: String) -> io::Result<()> {
    LocalDebuggingTransport::run(pipe.call(
      None,
      "Target.disposeBrowserContext",
      json!({"browserContextId": first}),
    ))?;
    let fresh = create_context(pipe)?;
    let fresh_cookies = cookies(pipe, &fresh)?;
    assert_eq!(fresh_cookies, json!([]));
    LocalDebuggingTransport::run(pipe.close())?;
    let profile = root.join("chromium");
    only_entry(&profile, "Default")?;
    only_entry(&profile.join("Default"), "Preferences")
  }

  fn check_isolation(pipe: &mut Pipe, [first, second]: [&str; 2]) -> io::Result<()> {
    LocalDebuggingTransport::run(pipe.call(
      None, "Storage.setCookies", json!({
        "browserContextId": first,
        "cookies": [{"name": "marker", "value": "present", "url": "https://ordinary.test/", "httpOnly": true}]
      }),
    ))?;
    let original = cookies(pipe, first)?;
    assert_eq!(original.pointer("/0/value"), Some(&json!("present")));
    let separate = cookies(pipe, second)?;
    assert_eq!(separate, json!([]));
    Ok(())
  }

  fn only_entry(folder: &Path, expected: &str) -> io::Result<()> {
    let mut entries = LocalFiles::run(filesystem::read_directory(folder))?;
    let first = entries.next().transpose()?;
    let only = first.ok_or_else(|| invalid("missing profile policy"))?;
    assert_eq!(only.file_name(), expected);
    assert!(
      entries.next().is_none(),
      "Chromium persisted profile data on the host"
    );
    Ok(())
  }
}
