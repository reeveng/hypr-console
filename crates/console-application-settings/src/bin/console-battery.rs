//! What happens when the battery gets low. The configurable alerts can play
//! the warning cue when Sound Effects and notifications are enabled.
//!
//! ```text
//! console-battery low      say it is getting low
//! console-battery lower    say it is getting really low
//! console-battery protect  say the machine is stopping, wait, and stop it
//! console-battery emergency  put the machine to sleep at 1% or less while unplugged
//! console-battery charge-limit BATTERY PERCENT  set the driver's charge ceiling
//! console-battery alerts                         the three alert thresholds
//! console-battery alert STEP PERCENT             set one of those thresholds
//! ```
//! `console-bar` dispatches the command when a reading reaches a threshold.
//! `console_core_battery` decides how to respond to each fresh reading and
//! `console_application_settings::stopping` sets the available power actions and messages.

use console_core_iteration::reject::*;
use std::process::ExitCode;

use console_application_settings::stopping::{
  GRACE, LOOKING, Stop, card, for_the_journal, saved, stop,
};
use console_core_battery::protection::{Interruption, Response, Safeguard};
use console_core_battery::{Action, charge_limit};
use console_core_arguments::{Operands, Subcommand};
use console_core_never::Never;
use console_notifications_client::reading::DoNotDisturb;
use console_notifications_client::requests::load_inbox;
use console_notifications_client::saying::{Content, StatePath, journal, raise_kept};
use console_operating_system::battery::LocalBattery;
use console_operating_system_battery::charge;
use console_operating_system_battery::charge_limit::set;
use console_media_sound_effects::catalogue::Sound;
use console_media_sound_effects::{Degree, SoundEffects};
use console_operating_system_waiting::{Schedule, until_some};

const NOTHING_SAID: i32 = 0;
const EMERGENCY_CANCELED: u8 = 3;

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-battery",
  about: "what happens when the battery gets low",
  flags: &[],
  operands: Operands::None,
};

#[derive(Clone, Copy)]
struct BatteryAction(Action);

impl Subcommand for BatteryAction {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    let Ok(actions) = Action::variants();

    Ok(actions.map(Self))
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.0.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    self.0.about()
  }
}

struct AlertWords<'a> {
  step: &'a str,
  percent: &'a str,
}

fn main() -> ExitCode {
  let Ok(words) = console_application_settings::command::arguments(std::env::args());
  let Ok(code) = run(&words);

  code
}

fn run(words: &[String]) -> Result<ExitCode, Never> {
  let Ok(limit) = charge_limit_words(words);

  match limit {
    Some(values) => set_charge_limit(values),
    None => run_words(words),
  }
}

fn charge_limit_words(words: &[String]) -> Result<Option<&[String]>, Never> {
  Ok(
    match words
      .split_first()
      .reject(|(mode, _)| mode.as_str() != charge_limit::COMMAND)
    {
      Some((_, values)) => Some(values),
      None => None,
    },
  )
}

fn run_words(words: &[String]) -> Result<ExitCode, Never> {
  let Ok(early) = early_command(words);

  match early {
    Some(status) => Ok(status),
    None => console_application_settings::command::run_action(
      &COMMAND,
      words,
      |BatteryAction(action)| act(action),
    ),
  }
}

fn early_command(words: &[String]) -> Result<Option<ExitCode>, Never> {
  match words {
    [word] => one_word(word),
    [word, step, percent] => three_words(word, AlertWords { step, percent }),
    [] | [_, _] | [_, _, _, _, ..] => Ok(None),
  }
}

fn one_word(word: &str) -> Result<Option<ExitCode>, Never> {
  match word {
    "alerts" => {
      let Ok(status) = show_alerts();

      Ok(Some(status))
    }
    _other => Ok(None),
  }
}

fn three_words(word: &str, alert: AlertWords<'_>) -> Result<Option<ExitCode>, Never> {
  match word {
    "alert" => {
      let Ok(status) = set_alert(alert);

      Ok(Some(status))
    }
    _other => Ok(None),
  }
}

fn act(action: Action) -> Result<ExitCode, Never> {
  let Ok(now) = LocalBattery::run(charge());
  let Ok(response) = action.response(now);

  match response {
    Response::Unavailable => {
      eprintln!("no battery on this machine to say anything about");

      Ok(ExitCode::FAILURE)
    }
    Response::Canceled => Ok(ExitCode::from(EMERGENCY_CANCELED)),
    Response::Warn(step, percent) => {
      let Ok(_stop) = say_battery(Action::Configured(step), percent);
      Ok(ExitCode::SUCCESS)
    }
    Response::Stop(mode @ Safeguard::Countdown, percent) => {
      let Ok(protect) = mode.action();
      let Ok(stop) = say_battery(protect, percent);
      stopping(percent, stop)
    }
    Response::Stop(Safeguard::Immediate, percent) => emergency(percent),
  }
}

fn say_battery(action: Action, percent: i32) -> Result<Stop, Never> {
  let Ok(stop) = console_operating_system_atomic_writes::LocalFiles::run(stop(action));
  let Ok(()) = announce(action, percent, stop);
  let Ok(()) = play_warning();

  Ok(stop)
}

fn show_alerts() -> Result<ExitCode, Never> {
  let Ok(levels) = console_device_battery_alert_settings::LocalAlertSettings::run(
    console_core_battery::alert_settings::levels(),
  );

  println!("low {}", levels.low);
  println!("lower {}", levels.lower);
  println!("protect {}", levels.protect);

  Ok(ExitCode::SUCCESS)
}

fn set_alert(alert: AlertWords<'_>) -> Result<ExitCode, Never> {
  let Ok(found) = console_core_battery::Step::from_word(alert.step);
  let chosen = match found {
    Some(chosen) => chosen,
    None => {
      eprintln!(
        "console-battery: {} is not low, lower or protect",
        alert.step
      );

      return Ok(ExitCode::FAILURE);
    }
  };
  let level = match alert.percent.parse::<i32>() {
    Ok(level) => level,
    Err(_not_a_number) => {
      eprintln!("console-battery: {} is not a percentage", alert.percent);

      return Ok(ExitCode::FAILURE);
    }
  };
  let Ok(current) = console_device_battery_alert_settings::LocalAlertSettings::run(
    console_core_battery::alert_settings::levels(),
  );
  let Ok(updated) = console_device_battery_alert_settings::LocalAlertSettings::run(
    console_core_battery::alert_settings::set_level(current, chosen, level),
  );
  let Ok(saved) = updated.at(chosen);

  println!("{} {saved}", alert.step);

  Ok(ExitCode::SUCCESS)
}

#[must_use]
fn set_charge_limit(values: &[String]) -> core::result::Result<ExitCode, Never> {
  let (battery, value) = match values {
    [battery, value] => (battery, value),
    _invalid => {
      eprintln!("Usage: console-battery charge-limit BATTERY PERCENT");
      return Ok(ExitCode::FAILURE);
    }
  };
  let percent = chosen_percent(value)?;

  apply_charge_limit(battery, percent)
}

fn chosen_percent(value: &str) -> Result<Option<u8>, Never> {
  let Ok(parsed) = charge_limit::percent(value);

  match parsed {
    Some(percent) => Ok(Some(percent)),
    None => {
      eprintln!("Enter a charge limit from 1 to 100 percent");

      Ok(None)
    }
  }
}

fn apply_charge_limit(battery: &str, percent: Option<u8>) -> Result<ExitCode, Never> {
  let percent_3 = match percent {
    Some(percent_2) => percent_2,
    None => return Ok(ExitCode::FAILURE),
  };

  Ok(match LocalBattery::run(set(battery, percent_3)) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!(
        "Could not set {battery} to {percent}%: {fault}",
        percent = percent_3
      );
      ExitCode::FAILURE
    }
  })
}

fn announce(action: Action, percent: i32, stop: Stop) -> Result<(), Never> {
  let Ok(card) = card(action, percent, stop);
  let Ok(kept) = console_device_locations::LocalPlaces::run(StatePath::new("battery"));

  console_notifications_client::LocalNotifications::run(raise_kept(card, &kept))
}

fn play_warning() -> Result<(), Never> {
  let Ok(effects) = console_media_sound_effects::LocalDefaults::run(SoundEffects::current());

  match effects {
    SoundEffects::Off => return Ok(()),
    SoundEffects::On => {}
  }

  let Ok(inbox) = console_notifications_client::LocalNotifications::run(load_inbox());
  let Ok(quiet) = inbox.effective_do_not_disturb();

  hear_warning(quiet)
}

fn hear_warning(quiet: DoNotDisturb) -> Result<(), Never> {
  match quiet {
    DoNotDisturb::On => return Ok(()),
    DoNotDisturb::Off => {}
  }

  let Ok(cue) = Sound::Warning.cue();

  match console_media_sound_effects::LocalAudio::run(console_media_sound_effects::play(&cue, Degree(0))) {
    Ok(()) => {}
    Err(fault) => eprintln!("console-battery: {fault}"),
  }

  Ok(())
}

fn stopping(percent: i32, stop: Stop) -> Result<ExitCode, Never> {
  let Ok(patience) = Schedule::asking_every(GRACE, LOOKING);
  let Ok(changed) = console_operating_system_waiting::clock::LiveClock::run(until_some(patience, || {
    power_change(Safeguard::Countdown)
  }));
  let result = match changed {
    Some(outcome) => outcome,
    None => {
      let Ok(outcome) = request_stop(Safeguard::Countdown, percent, stop);
      outcome
    }
  };

  match result {
    Protection::Finished(code) => Ok(code),
    Protection::Escalated(remaining) => emergency(remaining),
  }
}

fn plugged_in(percent: i32, mode: Safeguard) -> Result<ExitCode, Never> {
  let Ok(()) = console_notifications_client::LocalNotifications::run(journal(&format!(
    "battery at {percent}%: the cable went in, so nothing was stopped"
  )));
  let Ok(saved) = saved();
  let Ok(kept) = console_device_locations::LocalPlaces::run(StatePath::new("battery"));
  let Ok(()) = console_notifications_client::LocalNotifications::run(raise_kept(saved, &kept));

  Ok(match mode {
    Safeguard::Immediate => ExitCode::from(EMERGENCY_CANCELED),
    Safeguard::Countdown => ExitCode::SUCCESS,
  })
}

fn emergency(percent: i32) -> Result<ExitCode, Never> {
  let Ok(action) = Safeguard::Immediate.action();
  let Ok(stop) = console_operating_system_atomic_writes::LocalFiles::run(stop(action));
  let Ok(()) = announce(action, percent, stop);

  let Ok(result) = request_stop(Safeguard::Immediate, percent, stop);
  Ok(match result {
    Protection::Finished(code) => code,
    Protection::Escalated(_) => ExitCode::FAILURE,
  })
}

enum Protection {
  Finished(ExitCode),
  Escalated(i32),
}

fn request_stop(mode: Safeguard, percent: i32, stop: Stop) -> Result<Protection, Never> {
  let Ok(()) = checkpoint(mode, stop);
  let Ok(action) = mode.action();
  let Ok(attempts) = stop.attempts(action);

  for &doing in attempts {
    let Ok(changed) = power_change(mode);

    match changed {
      Some(protection) => return Ok(protection),
      None => {}
    }

    let Ok(arguments) = doing.arguments();
    let Ok(tried) = try_stop(percent, doing, &arguments);

    match tried {
      Some(protection) => return Ok(protection),
      None => {}
    }
  }

  failed_stop(percent)
}

#[doc = "Share one checkpoint budget across all fallback attempts and recheck power before each one."]
fn checkpoint(mode: Safeguard, stop: Stop) -> Result<(), Never> {
  use console_operating_system::recovery::{self, Reason};

  let reason = match stop {
    Stop::Hibernate => Reason::Hibernate,
    Stop::Suspend => Reason::Sleep,
    Stop::PowerOff => Reason::Poweroff,
  };
  let budget = match mode {
    Safeguard::Immediate => console_core_time::Duration::from_millis(100),
    Safeguard::Countdown => console_core_time::Duration::from_secs(2),
  };
  recovery::best_effort(reason, budget)
}

fn power_change(mode: Safeguard) -> Result<Option<Protection>, Never> {
  let Ok(now) = LocalBattery::run(charge());
  let Ok(change) = mode.recheck(now);

  Ok(match change {
    Some(Interruption::PluggedIn(reading)) => {
      let percent = match reading {
        Some(remaining) => remaining,
        None => NOTHING_SAID,
      };
      let Ok(code) = plugged_in(percent, mode);

      Some(Protection::Finished(code))
    }
    Some(Interruption::Escalate(percent)) => Some(Protection::Escalated(percent)),
    None => None,
  })
}

fn try_stop(
  percent: i32,
  doing: Stop,
  arguments: &[String],
) -> Result<Option<Protection>, Never> {
  let (program, rest) = match arguments.split_first() {
    Some((program, rest)) => (program, rest),
    None => {
      eprintln!("nothing to run: the way to stop the machine named no program");

      return Ok(None);
    }
  };
  let Ok(mut command) = console_device_external_programs::command_for(program);
  command.args(rest);

  finished_stop(percent, doing, program, arguments, &mut command)
}

fn finished_stop(
  percent: i32,
  doing: Stop,
  program: &str,
  arguments: &[String],
  command: &mut std::process::Command,
) -> Result<Option<Protection>, Never> {
  match console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), command)
  {
    Ok(how) => stop_code(percent, doing, arguments, how),
    Err(fault) => {
      eprintln!("no {program} to run: {fault}");

      Ok(None)
    }
  }
}

fn stop_code(
  percent: i32,
  doing: Stop,
  arguments: &[String],
  how: std::process::ExitStatus,
) -> Result<Option<Protection>, Never> {
  match how.code() {
    Some(0) => {
      let Ok(said) = for_the_journal(percent, doing);
      let Ok(()) = console_notifications_client::LocalNotifications::run(journal(&said));

      Ok(Some(Protection::Finished(ExitCode::SUCCESS)))
    }
    Some(_) | None => {
      eprintln!("{} said {how}", arguments.join(" "));

      Ok(None)
    }
  }
}

fn failed_stop(percent: i32) -> Result<Protection, Never> {
  let said = "Battery nearly empty. Plug it in.";
  let Ok(notification) = console_notifications_client::saying::Notification::new(Content {
    summary: "Battery protection failed",
    body: said,
  });
  let Ok(notification_2) = notification.urgent();
  let Ok(notification_3) = notification_2.staying();
  let Ok(kept) = console_device_locations::LocalPlaces::run(StatePath::new("battery"));

  let Ok(()) = console_notifications_client::LocalNotifications::run(journal(&format!(
    "battery at {percent}%: nothing would stop the machine"
  )));
  let Ok(()) =
    console_notifications_client::LocalNotifications::run(raise_kept(notification_3, &kept));

  Ok(Protection::Finished(ExitCode::FAILURE))
}
