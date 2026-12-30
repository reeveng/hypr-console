//! What a fault says, and how often it says it.
//!
//! Everything `console-say` is called from is a loop of some kind: a service
//! that restarts, a daemon that comes round every five minutes, an apply that
//! walks a list. The first few notifications tell someone something is wrong.
//! The two hundredth is a machine shouting over itself, and the way that ends
//! is with notifications turned off and the fault still there.
//!
//! So the journal gets everything and the screen gets a few, and that split is
//! what these assert. Run against the programs themselves, with a `notify-send`
//! and a `logger` of the test's own on the path, because what is worth knowing
//! is what the program does and not what libnotify does.
//!
//! These were written against two shell scripts and are unchanged in what they
//! ask. That is the whole reason for keeping them: the programs are new, and
//! what a person meets is meant not to be.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::filesystem::TemporaryPath;
use std::error::Error;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use console_core_external_programs::{LocalPrograms, Program};

const SAY: &str = env!("CARGO_BIN_EXE_console-say");
const REPORT_CRASH: &str = env!("CARGO_BIN_EXE_console-report-crash");
const UPLOAD: &str = env!("CARGO_BIN_EXE_console-upload-errors");

const LOUD: u32 = 5;

const AGAIN: (&str, &str) = ("wallpaper-choice", "The wallpaper was not changed");

type Failure = Box<dyn Error>;

struct Subscriber {
  here: TemporaryPath,
}

struct FixturePath<'a>(&'a Path);

impl AsRef<Path> for FixturePath<'_> {
  fn as_ref(&self) -> &Path {
    self.0
  }
}

impl Subscriber {
  fn new(named: &str) -> Result<Self, Failure> {
    let location = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private(&format!("legion-saying-{named}")),
    )?;
    let Ok(here) = TemporaryPath::directory(location, |_, fault| {
      eprintln!("removing test directory: {fault}")
    });

    LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
      here.join("bin"),
    ))?;
    LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
      here.join("run"),
    ))?;

    let listening = Subscriber { here };
    let Ok(logger) = Program::Logger.name();

    listening.stub(("notify-send", "shown"))?;
    listening.stub((logger, "written"))?;

    Ok(listening)
  }

  fn stub(&self, (program, into): (&str, &str)) -> Result<(), Failure> {
    let at = self.program(program)?;
    let script = format!("#!/bin/sh\necho \"$@\" >> \"$HOME/{into}\"\n");

    LocalFiles::run(console_core_atomic_writes::whole_with_permissions(
      &at,
      script.as_bytes(),
      std::fs::Permissions::from_mode(0o755),
    ))?;

    Ok(())
  }

  fn run(&self, program: &str, arguments: &[&str], result: Option<&str>) -> Result<(), Failure> {
    let mut command = self.command(program, arguments, result)?;
    let _status = console_program_lifetime::Effect::run(
      console_program_lifetime::wait_for_exit(),
      &mut command,
    )?;

    Ok(())
  }

  fn command(
    &self,
    program: &str,
    arguments: &[&str],
    result: Option<&str>,
  ) -> Result<Command, Failure> {
    let Ok(mut running) = console_core_external_programs::command_for(program);

    running
      .args(arguments)
      .env_clear()
      .env("HOME", &self.here)
      .env("PATH", self.here.join("bin"))
      .env("XDG_RUNTIME_DIR", self.here.join("run"))
      .env("XDG_STATE_HOME", self.here.join("state"));

    match result {
      Some(reason) => {
        running.env("SERVICE_RESULT", reason);
      }
      None => {}
    }

    Ok(running)
  }

  fn say(&self, (kind, summary): (&str, &str)) -> Result<(), Failure> {
    self.run(SAY, &[kind, summary, "the body"], None)
  }

  fn path(&self, relative: &str) -> Result<PathBuf, Failure> {
    let path = Path::new(relative);

    let is_relative = relative
      .as_bytes()
      .first()
      .is_some_and(|_| !relative.contains('\0'))
      .then_some(path)
      .is_some_and(|relative_path| {
        relative_path
          .components()
          .all(|part| matches!(part, Component::Normal(_)))
      });
    let checked = is_relative
      .then_some(FixturePath(path))
      .ok_or_else(|| Failure::from(format!("invalid relative fixture path {relative:?}")))?;

    Ok(self.here.join(checked))
  }

  fn program(&self, name: &str) -> Result<PathBuf, Failure> {
    self.path(&format!("bin/{name}"))
  }

  fn read(&self, what: &str) -> Result<String, Failure> {
    let at = self.path(what)?;
    let contents = LocalFiles::run(console_core_atomic_writes::text_or_empty(&at))?;

    Ok(contents)
  }

  fn counted(&self, what: &str) -> Result<u32, Failure> {
    let said = self.read(what)?;
    let Ok(lines) = console_core_number_conversion::fitted::<_, u32>(said.lines().count());

    Ok(lines)
  }
}

#[test]
fn a_failed_journal_command_reports_the_original_message_on_stderr() -> Result<(), Failure> {
  let listening = failing_logger()?;
  let mut result = listening.command(SAY, &["example", "the original fault", "details"], None)?;
  let output = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    &mut result,
  )?;
  let stderr = String::from_utf8(output.stderr)?;
  let shown = listening.counted("shown")?;

  assert!(output.status.success());
  assert!(stderr.contains("journal delivery failed: example: the original fault - details"));
  assert_eq!(shown, 1);

  Ok(())
}

fn failing_logger() -> Result<Subscriber, Failure> {
  let listening = Subscriber::new("unwritten")?;
  let Ok(logger) = Program::Logger.name();
  let at = listening.program(logger)?;
  LocalFiles::run(console_core_atomic_writes::whole_with_permissions(
    &at,
    b"#!/bin/sh\necho 'not delivered'\nexit 1\n",
    std::fs::Permissions::from_mode(0o755),
  ))?;

  Ok(listening)
}

fn write_upload_receiver(listening: &Subscriber) -> Result<(), Failure> {
  let Ok(curl) = Program::Curl.name();
  let at = listening.program(curl)?;
  let receiver = br#"#!/bin/sh
"$TEST_CAT" > "$XDG_RUNTIME_DIR/auth" || exit 1
for word
do
  case "$word" in
    @*.envelope) "$TEST_CAT" "${word#@}" > "$XDG_RUNTIME_DIR/received" || exit 1 ;;
    https://*) printf '%s' "$word" > "$XDG_RUNTIME_DIR/endpoint" ;;
  esac
done
printf '%s' "$TEST_HTTP_STATUS"
"#;
  LocalFiles::run(console_core_atomic_writes::whole_with_permissions(
    &at,
    receiver,
    std::fs::Permissions::from_mode(0o755),
  ))?;

  Ok(())
}

#[test]
fn an_orbit_crash_report_stays_queued_until_accepted() -> Result<(), Failure> {
  match console_operating_system_error_upload::local() {
    Ok(Some(_upload)) => {}
    Ok(None) => return Ok(()),
  }

  let (listening, attempt, envelope) = queued_upload()?;
  let Attempt {
    mut upload,
    report,
    authorization,
    endpoint,
  } = attempt;
  let Envelope {
    header,
    item,
    event,
  } = envelope;

  assert!(authorization.contains("sentry_key=feedface"));
  assert_eq!(endpoint, "https://orbit.invalid/errors/api/1/envelope/");
  assert_eq!(header.event_id, event.event_id);
  assert_eq!(item.kind.as_ref(), "event");
  assert_eq!(event.level.as_ref(), "fatal");
  assert_eq!(event.logger.as_ref(), "example.service");
  assert_eq!(event.platform.as_ref(), "native");
  assert!(event.message.formatted.contains("core-dump"));
  assert_eq!(event.extra.component, event.logger);
  assert_eq!(event.extra.severity, event.level);
  assert_eq!(event.extra.occurred_unix_seconds, event.timestamp);

  upload.env("TEST_HTTP_STATUS", "200");
  let resent = receive_upload(&listening, &mut upload)?;
  assert_eq!(resent, report);

  let remaining = receive_upload(&listening, &mut upload)?;
  assert!(remaining.is_empty());

  Ok(())
}

fn queued_upload() -> Result<(Subscriber, Attempt, Envelope), Failure> {
  let listening = Subscriber::new("orbit")?;
  let dsn = "https://feedface@orbit.invalid/errors/1";
  queue_crash(&listening, dsn)?;
  let attempt = upload_offline(&listening, dsn)?;

  let envelope = crash_envelope(&attempt.report)?;

  Ok((listening, attempt, envelope))
}

fn successful(command: &mut Command) -> Result<(), Failure> {
  let status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), command)?;

  status
    .success()
    .then_some(())
    .ok_or_else(|| Failure::from(format!("{:?} exited with {status}", command.get_program())))
}

fn queue_crash(listening: &Subscriber, dsn: &str) -> Result<(), Failure> {
  let runtime_reports = prepare_queue(listening)?;

  block_reporting(listening, dsn, &runtime_reports)
}

fn prepare_queue(listening: &Subscriber) -> Result<PathBuf, Failure> {
  write_upload_receiver(listening)?;
  let mut crash = listening.command(REPORT_CRASH, &["example.service"], Some("core-dump"))?;
  successful(&mut crash)?;
  let runtime_reports = listening.here.join("run/console/error-reports");
  let state = listening.here.join("state");

  assert_missing(&runtime_reports)?;
  assert_missing(&state)?;

  Ok(runtime_reports)
}

fn block_reporting(
  listening: &Subscriber,
  dsn: &str,
  runtime_reports: &Path,
) -> Result<(), Failure> {
  let state = listening.here.join("state");
  let mut crash = listening.command(REPORT_CRASH, &["example.service"], Some("core-dump"))?;

  LocalFiles::run(console_core_atomic_writes::whole(
    &state,
    b"the reporting process cannot create a directory here",
  ))?;
  successful(crash.env("ORBIT_ERROR_DSN", dsn))?;
  require_directory(runtime_reports)?;
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(state),
  )?;

  Ok(())
}

fn require_directory(path: &Path) -> Result<(), Failure> {
  let queued = LocalFiles::run(console_core_atomic_writes::filesystem::metadata(path))?;

  queued
    .is_dir()
    .then_some(())
    .ok_or_else(|| Failure::from(format!("missing crash queue at {}", path.display())))
}

struct Attempt {
  upload: Command,
  report: String,
  authorization: String,
  endpoint: String,
}

fn upload_command(listening: &Subscriber, dsn: &str) -> Result<Command, Failure> {
  let mut upload = listening.command(UPLOAD, &[], None)?;
  let cat = LocalPrograms::run(Program::Cat.provide())?;
  upload.env("TEST_CAT", cat.get_program());
  upload.env("ORBIT_ERROR_DSN", dsn);
  Ok(upload)
}

fn upload_offline(listening: &Subscriber, dsn: &str) -> Result<Attempt, Failure> {
  let mut upload = upload_command(listening, dsn)?;
  successful(upload.env("TEST_HTTP_STATUS", "000"))?;
  let report = listening.read("run/received")?;
  let authorization = listening.read("run/auth")?;
  let endpoint = listening.read("run/endpoint")?;

  Ok(Attempt {
    upload,
    report,
    authorization,
    endpoint,
  })
}

fn receive_upload(listening: &Subscriber, upload: &mut Command) -> Result<String, Failure> {
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(listening.here.join("run/received")),
  )?;
  successful(upload)?;

  listening.read("run/received")
}

fn assert_missing(at: &Path) -> Result<(), Failure> {
  match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::link_metadata(at),
  ) {
    Ok(_present) => Err(Failure::from(format!(
      "unexpected fixture {}",
      at.display()
    ))),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(Failure::from(fault)),
    },
  }
}

#[cfg(test)]
fn envelope_lines(report: &str) -> Result<(&str, &str, &str), Failure> {
  let mut lines = report.lines();
  let header_line = lines.next().ok_or("missing envelope")?;
  let item_line = lines.next().ok_or("missing item")?;
  let event_line = lines.next().ok_or("missing event")?;

  Ok((header_line, item_line, event_line))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
  event_id: Box<str>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
  #[serde(rename = "type")]
  kind: Box<str>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
  formatted: Box<str>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Extra {
  component: Box<str>,
  severity: Box<str>,
  occurred_unix_seconds: Option<u64>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
  event_id: Box<str>,
  level: Box<str>,
  logger: Box<str>,
  platform: Box<str>,
  timestamp: Option<u64>,
  message: Message,
  extra: Extra,
}

struct Envelope {
  header: Header,
  item: Item,
  event: Event,
}

fn crash_envelope(report: &str) -> Result<Envelope, Failure> {
  let (header_line, item_line, event_line) = envelope_lines(report)?;
  let header: Header = serde_json::from_str(header_line)?;
  let item: Item = serde_json::from_str(item_line)?;
  let event: Event = serde_json::from_str(event_line)?;

  Ok(Envelope {
    header,
    item,
    event,
  })
}

#[test]
fn a_fault_that_keeps_happening_is_shown_a_few_times_and_written_down_every_time()
-> Result<(), Failure> {
  let listening = Subscriber::new("again")?;
  let many = LOUD.within_limits_add(3);

  for _ in 0..many {
    listening.say(AGAIN)?;
  }

  let shown = listening.counted("shown")?;
  let written = listening.counted("written")?;

  assert_eq!(shown, LOUD);
  assert_eq!(written, many);

  Ok(())
}

#[test]
fn the_last_one_shown_says_that_it_is_the_last() -> Result<(), Failure> {
  let listening = Subscriber::new("last")?;

  for _ in 0..LOUD {
    listening.say(AGAIN)?;
  }

  let shown = listening.read("shown")?;
  let last = shown.lines().next_back().ok_or("nothing was shown")?;

  assert!(
    last.contains("Not shown again"),
    "the last one shown said only: {last}"
  );

  Ok(())
}

#[test]
fn two_kinds_of_fault_are_counted_apart() -> Result<(), Failure> {
  let listening = Subscriber::new("kinds")?;

  for _ in 0..LOUD {
    listening.say(AGAIN)?;
  }

  listening.say(("compositor", "The compositor stopped answering"))?;

  let shown = listening.counted("shown")?;

  assert_eq!(shown, LOUD.within_limits_add(1));

  Ok(())
}

#[test]
fn a_service_that_was_asked_to_stop_says_nothing() -> Result<(), Failure> {
  let listening = Subscriber::new("clean")?;

  listening.run(REPORT_CRASH, &["console-paper.service"], Some("success"))?;

  let shown = listening.counted("shown")?;
  let written = listening.counted("written")?;

  assert_eq!(shown, 0);
  assert_eq!(written, 0);

  Ok(())
}

#[test]
fn a_service_that_fell_over_says_which_one_it_was() -> Result<(), Failure> {
  let listening = Subscriber::new("crash")?;

  listening.run(REPORT_CRASH, &["console-paper.service"], Some("core-dump"))?;

  let shown = listening.read("shown")?;
  let written = listening.read("written")?;

  assert!(
    shown.contains("console-paper.service"),
    "it did not name itself: {shown}"
  );
  assert!(
    written.contains("core-dump"),
    "the journal was not told what happened: {written}"
  );

  Ok(())
}
