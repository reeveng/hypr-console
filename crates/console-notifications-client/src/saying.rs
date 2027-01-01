//! Saying something where someone who is not in a terminal sees it.
//!
//! Three programs raise notifications on this desktop and until now each of
//! them was a shell script that had worked out the same two things for itself.
//! `console-volume` said so in a comment -- *the same technique as
//! console-updating; two of them is not yet a pattern worth a file of its own* --
//! and there were three by then.
//!
//! The two things are these. A notification that replaces the one before it rather
//! than landing under it, which is what makes a rocker held down one card
//! rather than twenty. And a notification that stops repeating itself, because
//! everything that raises one here is inside a loop of some sort and the way a
//! machine shouting over itself ends is with the notifications turned off and
//! the fault still there.
//!
//! What is decided and what is done are kept apart, as everywhere else here.
//! Whether a thing is worth showing, what it should say and what it replaces
//! are functions of what was counted; raising it is the only part that needs a
//! daemon, and nothing below it can be asked without one.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use console_core_time::Duration;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use console_operating_system_atomic_writes::{LocalFiles, Reader, Writer};
use console_device_external_programs::Program;
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
pub use console_core_state_machine::portable::Effect;
use console_core_words::Words;
use console_operating_system::notification;
use console_operating_system::program_runtime::commands::spawn_in_background;
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_stdout};

const NEVER_SAID_BEFORE: u32 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
pub enum Urgency {
  #[words(said = "normal")]
  Normal,
  #[words(said = "critical")]
  Critical,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Expiry {
  Stays,
  Milliseconds(u32),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Notification {
  pub urgency: Urgency,
  pub expiry: Expiry,
  pub summary: String,
  pub body: String,
  pub replacing: Option<u32>,
  pub value: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Content<'a> {
  pub summary: &'a str,
  pub body: &'a str,
}

#[derive(Clone, Copy)]
pub struct Application(pub &'static str);

pub trait Delivery {
  fn post(&mut self, command: Command) -> Result<(), Never>;

  fn capture(&mut self, arguments: &[String], waiting: Duration)
  -> Result<Option<String>, Never>;
}

#[doc = "Records delivery requests in memory. Captures return no reply."]
#[derive(Default)]
pub struct RecordedNotifications {
  pub posted: Vec<Command>,
  pub captured: Vec<Vec<String>>,
}

impl Delivery for RecordedNotifications {
  fn post(&mut self, command: Command) -> Result<(), Never> {
    self.posted.push(command);
    Ok(())
  }

  fn capture(
    &mut self,
    arguments: &[String],
    _waiting: Duration,
  ) -> Result<Option<String>, Never> {
    self.captured.push(arguments.to_vec());
    Ok(None)
  }
}

pub trait NotificationServices: Delivery {
  type Places: Locations;
  type Files: Reader + Writer;

  fn locations(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;
}

pub struct LocalNotifications {
  locations: LocalPlaces,
  files: LocalFiles,
}

impl LocalNotifications {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Default for LocalNotifications {
  fn default() -> Self {
    Self {
      locations: LocalPlaces,
      files: LocalFiles,
    }
  }
}

impl Delivery for LocalNotifications {
  fn post(&mut self, mut command: Command) -> Result<(), Never> {
    match spawn_in_background().run(&mut command) {
      Ok(_) => Ok(()),
      Err(fault) => {
        console_core_logging::warn!("Could not send a desktop notification: {fault}");

        Ok(())
      }
    }
  }

  fn capture(
    &mut self,
    arguments: &[String],
    waiting: Duration,
  ) -> Result<Option<String>, Never> {
    said_within(arguments, waiting)
  }
}

impl NotificationServices for LocalNotifications {
  type Places = LocalPlaces;
  type Files = LocalFiles;

  fn locations(&mut self) -> &mut Self::Places {
    &mut self.locations
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn notify<DeliveryService: Delivery>(
  application: Application,
  summary: &str,
  body: Option<&str>,
) -> impl Effect<(), Never, DeliveryService> {
  move |delivery: &mut DeliveryService| {
    let options = notification::Options {
      app_name: Some(application.0),
      ..notification::Options::default()
    };
    let Ok(command) = options.command(summary, body);

    delivery.post(command)
  }
}

pub struct LiveNotification<DeliveryService: Delivery = LocalNotifications> {
  application: Application,
  identifier: Option<u32>,
  delivery: DeliveryService,
}

impl LiveNotification {
  pub fn new(application: Application) -> Result<Self, Never> {
    Self::with_delivery(application, LocalNotifications::default())
  }
}

impl<DeliveryService: Delivery> LiveNotification<DeliveryService> {
  pub fn with_delivery(
    application: Application,
    delivery: DeliveryService,
  ) -> Result<Self, Never> {
    Ok(Self {
      application,
      identifier: None,
      delivery,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn update(summary: &str) -> impl Effect<(), Never, Self> {
    move |notice: &mut Self| {
      let options = notification::Options {
        app_name: Some(notice.application.0),
        expire_ms: Some(60_000),
        history: notification::History::Transient,
        id_output: notification::IdOutput::Requested,
        replace_id: notice.identifier,
        ..notification::Options::default()
      };
      let Ok(arguments) = options.invocation(summary, None);
      let Ok(answer) = notice.delivery.capture(&arguments, WAITING);

      match answer.map(|text| text.trim().parse::<u32>()) {
        Some(Ok(identifier)) => notice.identifier = Some(identifier),
        Some(Err(fault)) => {
          console_core_logging::warn!("Could not read the notification ID: {fault}")
        }
        None => {}
      }

      Ok(())
    }
  }

  pub fn leave_until_expiry(mut self) -> Result<(), Never> {
    self.identifier = None;

    Ok(())
  }
}

impl<DeliveryService: Delivery> Drop for LiveNotification<DeliveryService> {
  fn drop(&mut self) {
    match self.identifier {
      Some(identifier) => {
        let Ok(effect) = crate::requests::closing_one(identifier);
        let Ok(program) = effect.program.name();
        let Ok(mut command) = console_device_external_programs::command_for(program);
        command.args(effect.arguments);
        let Ok(()) = self.delivery.post(command);
      }
      None => {}
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn report<Services: NotificationServices>(
  application: Application,
  kind: &str,
  said: Content<'_>,
) -> impl Effect<(), Never, Services> {
  move |services: &mut Services| {
    let Ok(line) = for_the_journal(kind, said);
    let Ok(()) = journal(&line).run(services);
    let Ok(counter) = StatePath::counting(kind).run(services.locations());
    let Ok(count) = counter.again().run(services.files());
    let Ok(offered) = fault(said, count);

    match offered {
      Some(notification) => {
        let Ok(arguments) = notification.arguments_for(application);

        match arguments.split_first() {
          Some((program, parameters)) => {
            let Ok(mut command) = console_device_external_programs::command_for(program);
            command.args(parameters).stdout(Stdio::null());
            let Ok(()) = services.post(command);
          }
          None => {}
        }
      }
      None => {}
    }

    Ok(())
  }
}

impl Notification {
  pub fn new(said: Content<'_>) -> Result<Self, Never> {
    Ok(Notification {
      urgency: Urgency::Normal,
      expiry: Expiry::Milliseconds(4000),
      summary: said.summary.to_string(),
      body: said.body.to_string(),
      replacing: None,
      value: None,
    })
  }

  pub fn urgent(mut self) -> Result<Self, Never> {
    self.urgency = Urgency::Critical;

    Ok(self)
  }

  pub fn staying(mut self) -> Result<Self, Never> {
    self.expiry = Expiry::Stays;

    Ok(self)
  }

  pub fn lasting(mut self, milliseconds: u32) -> Result<Self, Never> {
    self.expiry = Expiry::Milliseconds(milliseconds);

    Ok(self)
  }

  pub fn replacing(mut self, was: Option<u32>) -> Result<Self, Never> {
    self.replacing = was;

    Ok(self)
  }

  pub fn valued(mut self, value: i64) -> Result<Self, Never> {
    self.value = Some(value);

    Ok(self)
  }

  pub fn arguments(&self) -> Result<Vec<String>, Never> {
    self.arguments_for(Application("Console"))
  }

  fn arguments_for(&self, application: Application) -> Result<Vec<String>, Never> {
    let urgency = match self.urgency {
      Urgency::Normal => notification::Urgency::Normal,
      Urgency::Critical => notification::Urgency::Critical,
    };
    let expiry = match self.expiry {
      Expiry::Stays => 0,
      Expiry::Milliseconds(many) => many,
    };
    let options = notification::Options {
      app_name: Some(application.0),
      expire_ms: Some(expiry),
      urgency,
      id_output: notification::IdOutput::Requested,
      replace_id: self.replacing,
      value: self.value,
      ..Default::default()
    };

    options.invocation(&self.summary, Some(&self.body))
  }
}

pub const LOUD: u32 = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Visibility {
  Shown,
  Last,
  Hidden,
}

pub fn visibility(count: u32) -> Result<Visibility, Never> {
  Ok(match count.cmp(&LOUD) {
    std::cmp::Ordering::Less => Visibility::Shown,
    std::cmp::Ordering::Equal => Visibility::Last,
    std::cmp::Ordering::Greater => Visibility::Hidden,
  })
}

pub fn last_of_them(body: &str) -> Result<String, Never> {
  let said = "Not shown again this session.";

  Ok(match body.len() {
    0 => said.to_string(),
    1.. => format!("{body} {said}"),
  })
}

pub fn fault(said: Content<'_>, count: u32) -> Result<Option<Notification>, Never> {
  let Ok(visibility) = visibility(count);

  match visibility {
    Visibility::Hidden => Ok(None),

    Visibility::Shown => {
      let Ok(notification) = alarming(said);

      Ok(Some(notification))
    }

    Visibility::Last => {
      let Ok(body) = last_of_them(said.body);
      let Ok(notification) = alarming(Content {
        summary: said.summary,
        body: &body,
      });

      Ok(Some(notification))
    }
  }
}

fn alarming(said: Content<'_>) -> Result<Notification, Never> {
  let Ok(notification) = Notification::new(said);
  let Ok(notification_2) = notification.urgent();

  notification_2.staying()
}

pub fn once(said: Content<'_>, count: u32) -> Result<Option<Notification>, Never> {
  match count {
    1 => {
      let Ok(notification) = alarming(said);

      Ok(Some(notification))
    }
    _ => Ok(None),
  }
}

pub fn for_the_journal(kind: &str, said: Content<'_>) -> Result<String, Never> {
  let Content { summary, body } = said;

  Ok(match body.len() {
    0 => format!("{kind}: {summary}"),
    1.. => format!("{kind}: {summary} - {body}"),
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn under<LocationService: Locations>() -> impl Effect<PathBuf, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(runtime) = console_device_locations::runtime_or_user().run(locations);

    Ok(runtime.join(console_device_locations::APPLICATION))
  }
}

struct StateName<'a>(&'a Path);

impl AsRef<Path> for StateName<'_> {
  fn as_ref(&self) -> &Path {
    self.0
  }
}

pub struct StatePath(Option<PathBuf>);

impl StatePath {
  #[must_use = "this effect does nothing until it is run"]
  pub fn new<LocationService: Locations>(
    name: &str,
  ) -> impl Effect<Self, Never, LocationService> {
    move |locations: &mut LocationService| {
      let Ok(under) = under().run(locations);

      Self::below(&under, name)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn counting<LocationService: Locations>(
    kind: &str,
  ) -> impl Effect<Self, Never, LocationService> {
    move |locations: &mut LocationService| {
      let Ok(under) = under().run(locations);

      Self::below(&under.join("said"), kind)
    }
  }

  fn below(parent: &Path, name: &str) -> Result<Self, Never> {
    let file = Path::new(name)
      .file_name()
      .reject(|file| *file != std::ffi::OsStr::new(name))
      .reject(|_| name.contains('\0'));

    Ok(match file {
      Some(checked) => Self(Some(parent.join(StateName(Path::new(checked))))),
      None => {
        console_core_logging::warn!("console: notification state needs a single file name");

        Self(None)
      }
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn read<FileReader: Reader>(&self) -> impl Effect<Option<u32>, Never, FileReader> {
    move |files: &mut FileReader| match &self.0 {
      Some(at) => console_operating_system_atomic_writes::number(at).run(files),
      None => Ok(None),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn write<FileWriter: Writer>(&self, number: u32) -> impl Effect<(), Never, FileWriter> {
    move |files: &mut FileWriter| {
      let at = match &self.0 {
        Some(at) => at,
        None => return Ok(()),
      };

      match console_operating_system_atomic_writes::whole_with_folders(at, format!("{number}\n").as_bytes())
        .run(files)
      {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("console: could not keep notification state: {fault}")
        }
      }

      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn forget<FileWriter: Writer>(&self) -> impl Effect<(), Never, FileWriter> {
    move |files: &mut FileWriter| {
      let at = match &self.0 {
        Some(at) => at,
        None => return Ok(()),
      };

      match console_operating_system_atomic_writes::gone(at).run(files) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("console: could not clear notification state: {fault}")
        }
      }

      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn again<FileReader: Reader + Writer>(&self) -> impl Effect<u32, Never, FileReader> {
    move |files: &mut FileReader| {
      let Ok(read) = self.read().run(files);

      let before = match read {
        Some(before) => before,
        None => NEVER_SAID_BEFORE,
      };

      let now = before.within_limits_add(1);

      let Ok(()) = self.write(now).run(files);

      Ok(now)
    }
  }
}

const WAITING: Duration = Duration::from_secs(2);

#[must_use = "this effect does nothing until it is run"]
pub fn raise<DeliveryService: Delivery>(
  notification: &Notification,
) -> impl Effect<Option<u32>, Never, DeliveryService> {
  move |delivery: &mut DeliveryService| {
    let Ok(arguments) = notification.arguments();
    let Ok(captured) = delivery.capture(&arguments, WAITING);

    let said = match captured {
      Some(text) => text,
      None => return Ok(None),
    };

    let number = match said.trim().parse::<u32>() {
      Ok(number) => number,
      Err(_not_a_number) => return Ok(None),
    };

    Ok(Some(number))
  }
}

fn said_within(arguments: &[String], waiting: Duration) -> Result<Option<String>, Never> {
  let (program, rest) = match arguments.split_first() {
    Some((program, rest)) => (program, rest),
    None => return Ok(None),
  };

  let Ok(mut command) = console_device_external_programs::command_for(program);
  command.args(rest);
  let asked = capture_stdout(CaptureBudget {
    time: waiting,
    stdout_bytes: 4096,
    stderr_bytes: 0,
  })
  .run(&mut command);

  let said = match asked {
    Ok(said) => said,
    Err(fault) => {
      console_core_logging::debug!("could not read the notification identifier: {fault}");
      return Ok(None);
    }
  };

  captured_identifier(said)
}

fn captured_identifier(said: std::process::Output) -> Result<Option<String>, Never> {
  match said.status.code() {
    Some(0) => utf8_identifier(said.stdout),
    Some(_) | None => Ok(None),
  }
}

fn utf8_identifier(stdout: Vec<u8>) -> Result<Option<String>, Never> {
  match String::from_utf8(stdout) {
    Ok(text) => Ok(Some(text)),
    Err(_not_an_identifier) => Ok(None),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn raise_kept<Services: NotificationServices>(
  notification: Notification,
  kept: &StatePath,
) -> impl Effect<(), Never, Services> {
  move |services: &mut Services| {
    let Ok(read) = kept.read().run(services.files());
    let Ok(replacing) = notification.replacing(read);
    let Ok(raised) = raise(&replacing).run(services);

    match raised {
      Some(number) => {
        let Ok(()) = kept.write(number).run(services.files());
      }
      None => {}
    }

    Ok(())
  }
}

pub fn closing(number: u32) -> Result<Vec<String>, Never> {
  let Ok(command) = crate::requests::closing_one(number);
  let Ok(program) = command.program.name();

  Ok(
    std::iter::once(program.to_string())
      .chain(command.arguments)
      .collect(),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn withdraw<Services: NotificationServices>(
  kept: &StatePath,
) -> impl Effect<(), Never, Services> {
  move |services: &mut Services| {
    let Ok(read) = kept.read().run(services.files());

    let number = match read {
      Some(number) => number,
      None => return Ok(()),
    };

    let Ok(closing) = closing(number);
    let Ok(_) = services.capture(&closing, WAITING);
    let Ok(()) = kept.forget().run(services.files());

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn journal<DeliveryService: Delivery>(said: &str) -> impl Effect<(), Never, DeliveryService> {
  move |delivery: &mut DeliveryService| {
    let Ok(logger) = Program::Logger.name();

    let arguments = [
      logger,
      "--socket-errors=on",
      "-t",
      "console",
      "-p",
      "user.warning",
      "--",
      said,
    ]
    .map(str::to_string);

    let Ok(delivered) = delivery.capture(&arguments, WAITING);

    match delivered {
      Some(_output) => {}
      None => console_core_logging::warn!("journal delivery failed: {said}"),
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
  use console_operating_system_waiting::clock::SystemMonotonicClock;

  #[test]
  fn something_that_will_not_answer_is_not_waited_on_for_ever() {
    let Ok(sh) = Program::Sh.name();

    let arguments = [sh, "-c", "exec sleep 30"].map(str::to_string).to_vec();
    let Ok(began) = SystemMonotonicClock::observe();
    let said = said_within(&arguments, Duration::from_millis(200));
    assert_eq!(
      said,
      Ok(None),
      "a program that had to be killed said nothing"
    );
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(began);
    assert!(
      elapsed < Duration::from_secs(5),
      "waited {elapsed:?}, which is waiting for ever with extra steps",
    );
  }

  #[test]
  fn something_that_answers_in_time_is_heard() {
    let Ok(arguments) = Program::Echo.arguments(&["41"]);

    let Ok(said) = said_within(&arguments, Duration::from_secs(5));

    assert_eq!(said.as_deref().map(str::trim), Some("41"));
  }

  #[test]
  fn a_program_that_does_not_exist_is_answered_at_once() {
    let arguments = ["console-nothing-is-called-this".to_string()];
    assert_eq!(said_within(&arguments, Duration::from_secs(30)), Ok(None));
  }

  #[test]
  fn the_first_few_are_shown_and_the_rest_are_the_journals() {
    assert_eq!(visibility(1), Ok(Visibility::Shown));
    assert_eq!(
      visibility(LOUD.within_limits_subtract(1)),
      Ok(Visibility::Shown)
    );
    assert_eq!(visibility(LOUD), Ok(Visibility::Last));
    assert_eq!(
      visibility(LOUD.within_limits_add(1)),
      Ok(Visibility::Hidden)
    );
    assert_eq!(visibility(200), Ok(Visibility::Hidden));
  }

  #[test]
  fn the_last_one_says_it_is_the_last_one() -> Result<(), &'static str> {
    let Ok(fault) = fault(
      Content {
        summary: "The picture would not delete",
        body: "",
      },
      LOUD,
    );
    let notification = fault.ok_or("the last was not shown")?;

    assert!(notification.body.contains("Not shown again"));

    Ok(())
  }

  #[test]
  fn the_last_ones_sentence_comes_after_what_the_fault_said() -> Result<(), &'static str> {
    let said = Content {
      summary: "Closed wrong",
      body: "The folder is read-only.",
    };
    let Ok(fault) = fault(said, LOUD);
    let notification = fault.ok_or("the last was not shown")?;

    assert!(notification.body.starts_with("The folder is read-only."));

    Ok(())
  }

  #[test]
  fn nothing_is_shown_once_the_screen_has_had_enough() {
    assert_eq!(
      fault(
        Content {
          summary: "Closed wrong",
          body: "again"
        },
        LOUD.within_limits_add(1)
      ),
      Ok(None)
    );
  }

  #[test]
  fn a_fault_stays_on_the_screen() -> Result<(), &'static str> {
    let Ok(fault) = fault(
      Content {
        summary: "Closed wrong",
        body: "",
      },
      1,
    );
    let notification = fault.ok_or("the first was not shown")?;

    assert_eq!(notification.expiry, Expiry::Stays);
    assert_eq!(notification.urgency, Urgency::Critical);

    Ok(())
  }

  #[test]
  fn the_journal_is_told_the_kind_as_well_as_what_happened() {
    assert_eq!(
      for_the_journal(
        "unit-x",
        Content {
          summary: "x stopped",
          body: "why"
        }
      ),
      Ok("unit-x: x stopped - why".to_string())
    );
    assert_eq!(
      for_the_journal(
        "unit-x",
        Content {
          summary: "x stopped",
          body: ""
        }
      ),
      Ok("unit-x: x stopped".to_string())
    );
  }

  #[test]
  fn a_notification_that_replaces_another_says_which() {
    let Ok(notification) = Notification::new(Content {
      summary: "Volume 40%",
      body: "",
    });
    let Ok(notification_2) = notification.replacing(Some(17));
    let Ok(arguments) = notification_2.arguments();

    assert!(arguments.contains(&"--replace-id=17".to_string()));
  }

  #[test]
  fn a_notification_that_replaces_nothing_asks_to_replace_nothing() {
    let Ok(notification) = Notification::new(Content {
      summary: "Volume 40%",
      body: "",
    });
    let Ok(arguments) = notification.arguments();

    assert!(
      !arguments
        .iter()
        .any(|word| word.starts_with("--replace-id"))
    );
  }

  #[test]
  fn what_was_said_is_held_off_from_the_options() {
    let Ok(notification) = Notification::new(Content {
      summary: "--urgent",
      body: "-h",
    });
    let Ok(arguments) = notification.arguments();
    let after: Vec<&String> = arguments
      .iter()
      .skip_while(|word| *word != "--")
      .skip(1)
      .collect();
    assert_eq!(after, ["--urgent", "-h"]);
  }

  #[test]
  fn a_reading_carries_its_number_for_anything_that_can_draw_one() {
    let Ok(notification) = Notification::new(Content {
      summary: "Volume 40%",
      body: "",
    });
    let Ok(notification_2) = notification.valued(40);
    let Ok(arguments) = notification_2.arguments();

    assert!(arguments.contains(&"int:value:40".to_string()));
  }

  #[test]
  fn how_long_it_stays_is_said_the_way_notify_send_reads_it() {
    let Ok(notification) = Notification::new(Content {
      summary: "a",
      body: "",
    });
    let Ok(staying) = notification.clone().staying();
    let Ok(staying_arguments) = staying.arguments();
    let Ok(lasting) = notification.lasting(1500);
    let Ok(lasting_arguments) = lasting.arguments();

    assert!(staying_arguments.contains(&"--expire-time=0".to_string()));
    assert!(lasting_arguments.contains(&"--expire-time=1500".to_string()));
  }

  #[test]
  fn taking_a_card_down_names_it_by_the_number_it_came_back_under() {
    let Ok(arguments) = closing(7);

    assert_eq!(arguments.last().map(String::as_str), Some("7"));
    assert!(
      arguments.contains(&"CloseNotification".to_string()),
      "{arguments:?}"
    );
    assert!(
      arguments.contains(&"u".to_string()),
      "the number goes out untyped: {arguments:?}"
    );
  }

  #[test]
  fn a_card_no_one_kept_a_number_for_is_left_alone()
  -> Result<(), console_operating_system_temporary_directories::Unmade> {
    let fresh = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("withdraw"),
    )?;
    let at = fresh.join("kept");

    let kept = StatePath(Some(at.clone()));
    let Ok(()) = LocalNotifications::run(withdraw(&kept));

    assert_eq!(
      console_operating_system_atomic_writes::LocalFiles::run(kept.read()),
      Ok(None)
    );
    let observed = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::link_metadata(&at),
    )
    .map_err(|fault| fault.kind());

    assert!(
      matches!(observed, Err(std::io::ErrorKind::NotFound)),
      "a withdrawal wrote a file where there was nothing to withdraw"
    );

    Ok(())
  }

  #[test]
  fn notification_state_accepts_only_one_file_name() {
    let parent = Path::new("notification-state");
    let Ok(valid) = StatePath::below(parent, "battery");

    assert_eq!(valid.0, Some(parent.join("battery")));

    for name in [
      "",
      ".",
      "..",
      "../battery",
      "/battery",
      "nested/battery",
      "bad\0name",
    ] {
      let Ok(invalid) = StatePath::below(parent, name);

      assert_eq!(invalid.0, None);
      assert_eq!(
        console_operating_system_atomic_writes::LocalFiles::run(invalid.read()),
        Ok(None)
      );
    }
  }
}
