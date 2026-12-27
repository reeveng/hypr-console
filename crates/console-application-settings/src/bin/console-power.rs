//! Power mode, idle, and the ways this machine stops.
//!
//!     console-power get | set power-saver|balanced|performance
//!     console-power background-interval
//!     console-power sleep | hibernate | restart | shut-down | log-out | lock
//!     console-power idle [ACTION DELAY [PROFILE]]
//!     console-power lock-on-suspend [on|off]
//!     console-power adaptive-sleep [off|1min|15min|30min|60min]
//!
//! Sleep and the rest already ran as a state machine behind Settings. This is
//! that machine, and the rest of the Battery tab, as a command.

use std::process::{ExitCode, Termination};

use console_application_settings::adaptive_sleep;
use console_application_settings::power::Request;
use console_application_settings::power_profile::Profile;
use console_core_arguments::{Operand, Operands, Reason, Subcommand, ValidationError, read_with};
use console_core_atomic_writes::LocalFiles;
use console_core_external_programs::{LocalPrograms, Program, Programs};
use console_core_never::Never;
use console_core_words::Words;
use console_lock_screen::idle::{self, Action, Delay};
use console_lock_screen::{LocalPreferences, LockScreen};

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-power",
  about: "how hard this machine works, when it sleeps, and how it stops",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum ModeCommand {
  #[words(word = "get", about = "the power mode in use")]
  Get,
  #[words(
    word = "background-interval",
    about = "seconds between automatic network refreshes"
  )]
  BackgroundInterval,
  #[words(word = "set", about = "put the machine in MODE")]
  Set,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum TimingCommand {
  #[words(word = "idle", about = "idle delays, or set ACTION DELAY")]
  Idle,
  #[words(
    word = "lock-on-suspend",
    about = "whether suspend locks, or turn that on or off"
  )]
  LockOnSuspend,
  #[words(
    word = "adaptive-sleep",
    about = "hibernate after sleep, or choose a delay"
  )]
  AdaptiveSleep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
  Mode(ModeCommand),
  Stop(Request),
  Timing(TimingCommand),
}

impl Subcommand for Asked {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(
      ModeCommand::VARIANTS
        .iter()
        .copied()
        .map(Self::Mode)
        .chain(Request::VARIANTS.iter().copied().map(Self::Stop))
        .chain(TimingCommand::VARIANTS.iter().copied().map(Self::Timing)),
    )
  }

  fn spelling(self) -> Result<&'static str, Never> {
    match self {
      Self::Mode(mode) => mode.word(),
      Self::Stop(action) => action.word(),
      Self::Timing(timing) => timing.word(),
    }
  }

  fn about(self) -> Result<&'static str, Never> {
    match self {
      Self::Mode(mode) => mode.about(),
      Self::Stop(action) => action.about(),
      Self::Timing(timing) => timing.about(),
    }
  }
}

struct IdleWords<'a> {
  action: &'a str,
  delay: &'a str,
  profile: Option<&'a str>,
}

enum PowerFault {
  Io(std::io::Error),
}

impl std::fmt::Display for PowerFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Io(fault) => write!(to, "{fault}"),
    }
  }
}

fn main() -> ExitCode {
  let Ok(code) =
    console_application_settings::command::run(std::env::args(), &COMMAND, request, carry);

  code
}

enum Requested {
  Stop(Request),
  Read(Query),
  Set(Change),
}

enum Query {
  Mode,
  BackgroundInterval,
  Idle,
  LockOnSuspend,
  AdaptiveSleep,
}

enum Change {
  Mode(Profile),
  Idle {
    action: Action,
    delay: Delay,
    profile: idle::Profile,
  },
  LockOnSuspend(LockScreen),
  AdaptiveSleep(adaptive_sleep::Delay),
}

fn request(words: &[String]) -> Result<Requested, ValidationError> {
  let line = read_with::<Asked, String>(&COMMAND, words)?;
  let asked = line.require_subcommand()?;
  let Ok(operands) = line.operands();

  match asked {
    Asked::Mode(mode) => mode_request(mode, &line),
    Asked::Stop(action) => line.exactly([]).map(|[]| Requested::Stop(action)),
    Asked::Timing(command) => line.validate(timing_request(command, operands)),
  }
}

fn mode_request(
  mode: ModeCommand,
  line: &console_core_arguments::CommandLine<Asked>,
) -> Result<Requested, ValidationError> {
  match mode {
    ModeCommand::Get => line.exactly([]).map(|[]| Requested::Read(Query::Mode)),
    ModeCommand::BackgroundInterval => line
      .exactly([])
      .map(|[]| Requested::Read(Query::BackgroundInterval)),
    ModeCommand::Set => {
      let [value] = line.exactly(["MODE"])?;
      let selected = line.validate(profile(value))?;

      Ok(Requested::Set(Change::Mode(selected)))
    }
  }
}

fn timing_request(command: TimingCommand, operands: &[String]) -> Result<Requested, Reason> {
  match command {
    TimingCommand::Idle => idle_request(operands),
    TimingCommand::LockOnSuspend => suspend_request(operands),
    TimingCommand::AdaptiveSleep => adaptive_request(operands),
  }
}

fn suspend_request(operands: &[String]) -> Result<Requested, Reason> {
  match operands {
    [] => Ok(Requested::Read(Query::LockOnSuspend)),
    [word] => lock_word(word)
      .map(Change::LockOnSuspend)
      .map(Requested::Set),
    [_, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn adaptive_request(operands: &[String]) -> Result<Requested, Reason> {
  match operands {
    [] => Ok(Requested::Read(Query::AdaptiveSleep)),
    [word] => {
      let Ok(delay) = adaptive_sleep::Delay::from_instance(word);

      delay
        .map(Change::AdaptiveSleep)
        .map(Requested::Set)
        .map_or_else(|| Operand("DELAY").invalid(word), Ok)
    }
    [_, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn idle_request(operands: &[String]) -> Result<Requested, Reason> {
  match operands {
    [] => Ok(Requested::Read(Query::Idle)),
    [action, delay] => idle_set(IdleWords {
      action,
      delay,
      profile: None,
    }),
    [action, delay, profile] => idle_set(IdleWords {
      action,
      delay,
      profile: Some(profile),
    }),
    [_] => Err(Reason::MissingOperands(vec!["DELAY"])),
    [_, _, _, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn idle_set(words: IdleWords<'_>) -> Result<Requested, Reason> {
  let action = action_word(words.action)?;
  let delay = delay_word(words.delay)?;
  let profile = idle_profile(words.profile)?;

  Ok(Requested::Set(Change::Idle {
    action,
    delay,
    profile,
  }))
}

fn idle_profile(profile: Option<&str>) -> Result<idle::Profile, Reason> {
  match profile {
    None => Ok(idle::Profile::General),
    Some(said) => profile_word(said),
  }
}

fn carry(asked: Requested) -> Result<ExitCode, PowerFault> {
  let result = match asked {
    Requested::Stop(request) => {
      let Ok(code) = request.run();

      return Ok(code);
    }
    Requested::Read(query) => read(query),
    Requested::Set(change) => write(change),
  };

  let lines = result?;

  Ok(console_application_settings::command::Lines(lines).report())
}

fn read(query: Query) -> Result<Vec<String>, PowerFault> {
  match query {
    Query::Mode => current_mode(),
    Query::BackgroundInterval => background_interval(),
    Query::Idle => show_idle(),
    Query::LockOnSuspend => show_suspend(),
    Query::AdaptiveSleep => show_adaptive(),
  }
}

fn write(change: Change) -> Result<Vec<String>, PowerFault> {
  match change {
    Change::Mode(profile) => set_mode(profile),
    Change::Idle {
      action,
      delay,
      profile,
    } => set_idle(action, delay, profile),
    Change::LockOnSuspend(chosen) => set_suspend(chosen),
    Change::AdaptiveSleep(instance) => set_adaptive(instance),
  }
}

fn current_mode() -> Result<Vec<String>, PowerFault> {
  let said = output(Program::Powerprofilesctl, &["get"])?;

  Ok(vec![said.trim().to_string()])
}

fn background_interval() -> Result<Vec<String>, PowerFault> {
  let Ok(mode) = refresh_profile(output(Program::Powerprofilesctl, &["get"]));
  let cost = LocalPrograms::run(console_bus::cli::capture(&[
    "--system",
    "--timeout=1s",
    "get-property",
    "org.freedesktop.NetworkManager",
    "/org/freedesktop/NetworkManager",
    "org.freedesktop.NetworkManager",
    "Metered",
  ]));
  let metered = match &cost {
    Ok(reply) => Some(reply.trim()),
    Err(_unavailable) => None,
  };
  let Ok(seconds) = refresh_seconds(mode, metered);

  Ok(vec![seconds.to_string()])
}

fn refresh_profile(power: Result<String, PowerFault>) -> Result<Profile, Never> {
  match power {
    Ok(name) => match Profile::from_written(name.trim()) {
      Ok(Some(selected)) => Ok(selected),
      Ok(None) => Ok(Profile::Balanced),
    },
    Err(_unavailable) => Ok(Profile::Balanced),
  }
}

fn refresh_seconds(mode: Profile, cost: Option<&str>) -> Result<u32, Never> {
  Ok(match (mode, cost) {
    (_, Some("u 1" | "u 3")) => 900,
    (Profile::Saving, _) => 300,
    (Profile::Balanced, _) => 120,
    (Profile::Fast, _) => 60,
  })
}

fn set_mode(profile: Profile) -> Result<Vec<String>, PowerFault> {
  let Ok(name) = profile.written();
  let _reply = output(Program::Powerprofilesctl, &["set", name])?;

  Ok(vec![name.to_string()])
}

fn show_idle() -> Result<Vec<String>, PowerFault> {
  let mut lines = Vec::new();

  for profile in idle::Profile::ALL {
    for action in Action::ALL {
      let Ok(delay) = LocalPreferences::run(action.delay(profile));
      let Ok(seconds) = delay.seconds();
      let said = match seconds {
        Some(present) => present.to_string(),
        None => "never".to_string(),
      };
      let Ok(profile_label) = profile_name(profile);
      let Ok(action_label) = action_name(action);
      lines.push(format!("{profile_label}\t{action_label}\t{said}"));
    }
  }

  Ok(lines)
}

fn set_idle(
  action: Action,
  delay: Delay,
  profile: idle::Profile,
) -> Result<Vec<String>, PowerFault> {
  let Ok(()) = LocalPreferences::run(action.choose(profile, delay));

  show_idle()
}

fn show_suspend() -> Result<Vec<String>, PowerFault> {
  let Ok(chosen) = LocalPreferences::run(idle::on_suspend());
  let Ok(name) = lock_name(chosen);

  Ok(vec![name.to_string()])
}

fn set_suspend(chosen: LockScreen) -> Result<Vec<String>, PowerFault> {
  let Ok(()) = LocalPreferences::run(idle::choose_on_suspend(chosen));

  show_suspend()
}

fn show_adaptive() -> Result<Vec<String>, PowerFault> {
  let word = match LocalFiles::run(adaptive_sleep::saved_delay()) {
    Ok(Some(delay)) => {
      let Ok(instance) = delay.instance();

      instance
    }
    Ok(None) => "unknown",
    Err(_unreadable) => "unknown",
  };

  Ok(vec![word.to_string()])
}

fn set_adaptive(delay: adaptive_sleep::Delay) -> Result<Vec<String>, PowerFault> {
  let Ok(unit) = delay.unit();
  let _reply = output(Program::Systemctl, &["start", &unit])?;

  show_adaptive()
}

fn output(program: Program, arguments: &[&str]) -> Result<String, PowerFault> {
  let Ok(mut command) = program.command();
  command.env("LC_ALL", "C").args(arguments);
  let captured = LocalPrograms::run(capture(command));

  captured.map_err(PowerFault::Io)
}

#[must_use = "this effect does nothing until it is run"]
fn capture<Dependency: Programs>(
  mut command: std::process::Command,
) -> impl console_core_external_programs::Effect<String, std::io::Error, Dependency> {
  move |programs: &mut Dependency| {
    let output = programs.capture(&mut command)?;

    match output.status.code() {
      Some(0) => String::from_utf8(output.stdout).map_err(std::io::Error::other),
      Some(_) | None => {
        let diagnostic = String::from_utf8(output.stderr).map_err(std::io::Error::other)?;

        Err(std::io::Error::other(diagnostic))
      }
    }
  }
}

fn profile(said: &str) -> Result<Profile, Reason> {
  Profile::ALL
    .into_iter()
    .find(|profile| {
      let Ok(name) = profile.written();

      name == said
    })
    .map_or_else(|| Operand("MODE").invalid(said), Ok)
}

fn action_word(said: &str) -> Result<Action, Reason> {
  match said {
    "dim" => Ok(Action::Dim),
    "blank" => Ok(Action::Blank),
    "lock" => Ok(Action::Lock),
    "suspend" => Ok(Action::Suspend),
    _unknown => Operand("ACTION").invalid(said),
  }
}

fn delay_word(said: &str) -> Result<Delay, Reason> {
  match Delay::custom(said) {
    Ok(delay) => Ok(delay),
    Err(_invalid) => match said {
      "never" => Ok(Delay::NEVER),
      _unknown => Operand("DELAY").invalid(said),
    },
  }
}

fn profile_word(said: &str) -> Result<idle::Profile, Reason> {
  match said {
    "general" => Ok(idle::Profile::General),
    "on-battery" => Ok(idle::Profile::OnBattery),
    "plugged-in" => Ok(idle::Profile::PluggedIn),
    _unknown => Operand("PROFILE").invalid(said),
  }
}

fn lock_word(said: &str) -> Result<LockScreen, Reason> {
  match said {
    "on" => Ok(LockScreen::On),
    "off" => Ok(LockScreen::Off),
    _unknown => Operand("on or off").invalid(said),
  }
}

fn profile_name(profile: idle::Profile) -> Result<&'static str, Never> {
  Ok(match profile {
    idle::Profile::General => "general",
    idle::Profile::OnBattery => "on-battery",
    idle::Profile::PluggedIn => "plugged-in",
  })
}

fn action_name(action: Action) -> Result<&'static str, Never> {
  Ok(match action {
    Action::Dim => "dim",
    Action::Blank => "blank",
    Action::Lock => "lock",
    Action::Suspend => "suspend",
  })
}

fn lock_name(chosen: LockScreen) -> Result<&'static str, Never> {
  Ok(match chosen {
    LockScreen::On => "on",
    LockScreen::Off => "off",
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn unavailable_and_unrecognised_modes_use_the_balanced_interval() {
    let unavailable = PowerFault::Io(std::io::Error::from(std::io::ErrorKind::NotFound));
    assert_eq!(refresh_profile(Err(unavailable)), Ok(Profile::Balanced));
    assert_eq!(
      refresh_profile(Ok("unknown".to_owned())),
      Ok(Profile::Balanced)
    );

    for mode in Profile::VARIANTS {
      let Ok(name) = mode.written();
      assert_eq!(refresh_profile(Ok(format!(" {name}\n"))), Ok(*mode));
    }
  }

  #[test]
  fn every_stop_command_requires_exactly_zero_arguments() -> Result<(), ValidationError> {
    for expected in Request::VARIANTS {
      let Ok(word) = expected.word();
      let parsed = request(&[word.to_owned()])?;
      assert!(matches!(parsed, Requested::Stop(actual) if actual == *expected));
      assert!(matches!(
        request(&[word.to_owned(), "extra".to_owned()]),
        Err(ValidationError {
          reason: Reason::ExtraArgument(_),
          ..
        })
      ));
    }

    Ok(())
  }

  #[test]
  fn network_cost_limits_refreshes_even_in_performance_mode() {
    for (mode, ordinary) in [
      (Profile::Saving, 300),
      (Profile::Balanced, 120),
      (Profile::Fast, 60),
    ] {
      for cost in [Some("u 1"), Some("u 3")] {
        assert_eq!(refresh_seconds(mode, cost), Ok(900));
      }

      for cost in [None, Some("u 0"), Some("u 2"), Some("u 4"), Some("unknown")] {
        assert_eq!(refresh_seconds(mode, cost), Ok(ordinary));
      }
    }
  }

  #[test]
  fn sleep_and_a_mode_parse() -> Result<(), ValidationError> {
    let sleep = request(&["sleep".to_string()])?;

    assert!(matches!(sleep, Requested::Stop(Request::Sleep)));

    let mode = request(&["set".to_string(), "balanced".to_string()])?;

    assert!(matches!(
      mode,
      Requested::Set(Change::Mode(Profile::Balanced))
    ));

    Ok(())
  }

  #[test]
  fn adaptive_sleep_accepts_only_packaged_delays() -> Result<(), ValidationError> {
    use adaptive_sleep::Delay::{HalfHour, Hour, Minute, Off, QuarterHour};

    let get = request(&["adaptive-sleep".to_owned()])?;
    assert!(matches!(get, Requested::Read(Query::AdaptiveSleep)));

    for (word, expected) in [
      ("off", Off),
      ("1min", Minute),
      ("15min", QuarterHour),
      ("30min", HalfHour),
      ("60min", Hour),
    ] {
      let set = request(&["adaptive-sleep".to_owned(), word.to_owned()])?;
      assert!(matches!(set, Requested::Set(Change::AdaptiveSleep(delay)) if delay == expected));
      assert_eq!(expected.instance(), Ok(word));
    }

    for word in ["", "unknown", "5min", "15min.service", " 15min"] {
      let invalid = request(&["adaptive-sleep".to_owned(), word.to_owned()]);
      assert!(matches!(
        invalid,
        Err(ValidationError {
          reason: Reason::InvalidValue { of: "DELAY", .. },
          ..
        })
      ));
    }

    let extra = request(&[
      "adaptive-sleep".to_owned(),
      "off".to_owned(),
      "1min".to_owned(),
    ]);
    assert!(matches!(
      extra,
      Err(ValidationError {
        reason: Reason::ExtraArgument(_),
        ..
      })
    ));

    Ok(())
  }
}
