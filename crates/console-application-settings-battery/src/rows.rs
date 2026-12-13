use crate::power::{self, Request};
use crate::power_profile::Profile;
use console_application_settings_controls::rows::{Offered, answer, choices, one_of};
use console_application_settings_controls::words::Word;
use console_application_settings_security::rows::{apply_lock_timing, lock_switch};
use console_battery::charge_limit::Limit;
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_localization::{LocalLocale, text};
use console_core_never::Never;
use console_lock_screen::idle::{self, Delay};
use console_lock_screen::{LocalPreferences, LockScreen};
use console_panel_user_interface::page::{Aside, Handler, Initial, Level, Row, Showing};
use console_panel_user_interface::tasks::Task;
use console_program_contract::Command;

pub fn threshold(level: i32) -> Result<String, Never> {
  Ok(match level {
    console_battery::NEVER => {
      let Ok(never) = LocalLocale::run(text(&Word::Never));

      never
    }
    level_2 => format!("{level}%", level = level_2),
  })
}

pub fn dwindling(
  levels: console_battery::Levels,
  guard: impl Fn(console_battery::Step) -> Result<Level, Never>,
) -> Result<Vec<Row>, Never> {
  let Ok(when_the_battery_gets_low) = LocalLocale::run(text(&Word::LowBattery));
  let Ok(naming) = Row::naming(&when_the_battery_gets_low, Aside(""));
  let mut rows = vec![naming];

  rows.extend(console_battery::EVERY.into_iter().map(|step| {
    let Ok(word) = word_of(step);
    let Ok(level) = levels.at(step);
    let Ok(at) = threshold(level);
    let Ok(words) = LocalLocale::run(text(&word));
    let Ok(row) = Row::text(&words, Aside(&at));
    let Ok(guarding) = guard(step);
    let Ok(leveled) = row.with_level(guarding);

    leveled
  }));

  let Ok(emergency) = LocalLocale::run(text(&Word::EmergencyProtectionAt));
  let Ok(cutoff) = threshold(console_battery::EMERGENCY_PERCENT);
  let Ok(row) = Row::text(&emergency, Aside(&cutoff));

  rows.push(row);

  Ok(rows)
}

fn word_of(step: console_battery::Step) -> Result<Word, Never> {
  Ok(match step {
    console_battery::Step::Low => Word::AlertAt,
    console_battery::Step::Lower => Word::AlertAgainAt,
    console_battery::Step::Protect => Word::ShutDownAt,
  })
}

pub fn battery_rows(
  running: Option<&str>,
  levels: console_battery::Levels,
  guard: impl Fn(console_battery::Step) -> Result<Level, Never>,
) -> Result<Vec<Row>, Never> {
  let Ok(mut rows) = power_rows();
  let Ok(speeds) = power_modes(running);
  rows.extend(speeds);

  let Ok(dwindling) = dwindling(levels, guard);
  rows.extend(dwindling);

  Ok(rows)
}

pub(crate) fn power_modes(running: Option<&str>) -> Result<Vec<Row>, Never> {
  let Ok(how_fast_the_machine_runs) = LocalLocale::run(text(&Word::PowerMode));
  let running_3 = running.and_then(|running_2| {
    Profile::ALL
      .iter()
      .copied()
      .find(|profile| profile.written() == Ok(running_2))
  });
  one_of(
    &how_fast_the_machine_runs,
    (&Profile::ALL, running_3),
    |profile| {
      let Ok(said) = profile.label();
      let Ok(written) = profile.written();
      let Ok(runs) = Command::external(Program::Powerprofilesctl, &["set", written]);

      Ok(Offered { said, runs })
    },
  )
}

enum ChargeLimitLabel {
  SingleBattery,
  PerBattery,
}

pub(crate) fn charge_limit_rows(limits: Vec<Limit>) -> Result<Vec<Row>, Never> {
  let labeling = match limits.as_slice() {
    [] | [_] => ChargeLimitLabel::SingleBattery,
    [_, _, ..] => ChargeLimitLabel::PerBattery,
  };

  Ok(
    limits
      .into_iter()
      .map(|limit| {
        let label = match labeling {
          ChargeLimitLabel::PerBattery => {
            format!("Maximum Charge ({})", limit.battery)
          }
          ChargeLimitLabel::SingleBattery => "Maximum Charge".to_owned(),
        };
        let Ok(row) = charge_limit_row(&label, limit);
        row
      })
      .collect(),
  )
}

fn charge_limit_row(
  label: &str,
  limit: console_battery::charge_limit::Limit,
) -> Result<Row, Never> {
  let Ok(edit) = Handler::and_stay(move |showing| {
    let battery = limit.battery.clone();
    let Ok(respond) = answer(move |showing_2, written| {
      let Ok(parsed) = console_battery::charge_limit::percent(written);
      let percent = match parsed {
        Some(percent) => percent,
        None => {
          let Ok(()) =
            console_notifications::LocalNotifications::run(console_notifications::notify(
              console_notifications::Application("Settings"),
              "Enter a charge limit from 1 to 100 percent",
              None,
            ));
          return;
        }
      };

      let Ok(command) = Command::internal(
        InternalProgram::Battery,
        &[
          console_battery::charge_limit::COMMAND,
          &battery,
          &percent.to_string(),
        ],
      );
      let Ok(task) = Task::of(command);
      let Ok(attributed) = task.from_application(console_notifications::Application("Settings"));
      let Ok(task_2) = attributed.then(|answer| {
        let details = answer.error_output.trim();
        Ok(
          matches!(
            answer.status,
            console_program_contract::ExitStatus::Failure(_)
          )
          .then(|| console_program_contract::Notification {
            summary: "Could not change maximum charge".to_owned(),
            body: (!details.is_empty()).then(|| details.to_owned()),
          }),
        )
      });
      showing_2.run(task_2);
    });
    showing.ask_aloud(
      "Maximum charge (%)",
      Initial(&limit.percent.to_string()),
      respond,
    );
  });
  Row::new(label, Aside(&format!("{}%", limit.percent)), edit)
}

pub(crate) fn immediate_power_rows() -> Result<Vec<Row>, Never> {
  let Ok(sleep) = power::row(Request::Sleep);
  let Ok(restart) = power::row(Request::Restart);
  let Ok(shut_down) = power::row(Request::ShutDown);
  let Ok(sign_out) = power::row(Request::LogOut);

  Ok(vec![sleep, restart, shut_down, sign_out])
}

pub fn power_rows() -> Result<Vec<Row>, Never> {
  let Ok(mut rows) = immediate_power_rows();
  let Ok(locks) = LocalPreferences::run(console_lock_screen::current());

  match locks {
    LockScreen::On => {
      let Ok(lock) = power::row(Request::Lock);

      rows.push(lock);
    }
    LockScreen::Off => {}
  }

  Ok(rows)
}

#[derive(Clone, Copy)]
struct DelayTarget {
  action: idle::Action,
  profile: idle::Profile,
}

fn idle_delay_rows(label: &str, target: DelayTarget, delay: Delay) -> Result<Vec<Row>, Never> {
  let preset = Delay::PRESETS
    .iter()
    .zip(0_u32..)
    .find_map(|((option, _), position)| (*option == delay).then_some(position));
  let Ok(number_of_presets) =
    console_core_number_conversion::fitted::<_, u32>(Delay::PRESETS.len());
  let chosen = match preset {
    Some(position) => position,
    None => number_of_presets,
  };
  let mut labels: Vec<_> = Delay::PRESETS
    .iter()
    .map(|(_, label_2)| (*label_2).to_owned())
    .collect();
  let Ok(timeout) = delay.seconds();
  let custom = timeout.filter(|_| preset.is_none());

  match custom {
    Some(seconds) => {
      labels.push(format!("{seconds} s"));
    }
    ::core::option::Option::None => {}
  }

  let Ok(control) = choices(labels, chosen, move |showing, which| {
    let Ok(index) = console_core_number_conversion::index(which);

    {
      match Delay::PRESETS.get(index) {
        Some((delay_2, _)) => {
          let Ok(()) = save_idle_delay(showing, target, *delay_2);
        }
        ::core::option::Option::None => {}
      };
    }
  });
  let Ok(picker) = Row::picking(label, control);
  let Ok(edit) = Handler::and_stay(move |showing| {
    let Ok(explicit_value) = ask_idle_delay(showing, target, delay);
    explicit_value
  });
  let custom_label = match target.action {
    idle::Action::Dim => "Custom Dim Delay…",
    idle::Action::Blank => "Custom Display Off Delay…",
    idle::Action::Lock => "Custom Lock Delay…",
    idle::Action::Suspend => "Custom Suspend Delay…",
  };
  let Ok(custom_2) = Row::new(custom_label, Aside(""), edit);
  Ok(vec![picker, custom_2])
}

fn ask_idle_delay(
  showing: &dyn Showing,
  target: DelayTarget,
  delay: Delay,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(timeout) = delay.seconds();
    let initial = timeout.map_or_else(String::new, |seconds| seconds.to_string());
    let Ok(respond) = answer(move |showing_2, written| match Delay::custom(written) {
      Ok(parsed) => {
        let Ok(explicit_value) = save_idle_delay(showing_2, target, parsed);
        explicit_value
      }
      Err(idle::InvalidDelay) => {
        let Ok(()) =
          console_notifications::LocalNotifications::run(console_notifications::notify(
            console_notifications::Application("Settings"),
            &format!("Enter a delay from 1 to {} seconds", Delay::MAX_SECONDS),
            None,
          ));
      }
    });
    let prompt = match target.action {
      idle::Action::Dim => "Dim delay (e.g. 90s, 15m, 2h)",
      idle::Action::Blank => "Display off delay (e.g. 90s, 15m, 2h)",
      idle::Action::Lock => "Lock delay (e.g. 90s, 15m, 2h)",
      idle::Action::Suspend => "Suspend delay (e.g. 90s, 15m, 2h)",
    };
    showing.ask_aloud(prompt, Initial(&initial), respond);
  };

  Ok(())
}

fn save_idle_delay(
  showing: &dyn Showing,
  target: DelayTarget,
  delay: Delay,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(before) = LocalPreferences::run(target.action.delay(target.profile));
    let Ok(()) = LocalPreferences::run(target.action.choose(target.profile, delay));

    let Ok(previous) = before.seconds();
    let Ok(chosen) = delay.seconds();

    match chosen.cmp(&previous) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        let Ok(()) = apply_lock_timing(showing);
      }
      std::cmp::Ordering::Equal => {
        showing.refresh();
      }
    }
  };

  Ok(())
}

pub fn inactivity_rows(power: console_battery::PowerSource) -> Result<Vec<Row>, Never> {
  let profiles: &[(idle::Profile, &str)] = match power {
    console_battery::PowerSource::WithoutBattery => &[(idle::Profile::General, "Inactivity")],
    console_battery::PowerSource::OnBattery | console_battery::PowerSource::PluggedIn => &[
      (idle::Profile::OnBattery, "On Battery"),
      (idle::Profile::PluggedIn, "Plugged In"),
    ],
  };
  let Ok(on_suspend) = LocalPreferences::run(idle::on_suspend());
  let Ok(suspend_lock) = lock_switch("Lock Before Suspend", on_suspend, |chosen| {
    LocalPreferences::run(idle::choose_on_suspend(chosen))
  });
  let mut rows = vec![suspend_lock];

  for &(profile, title) in profiles {
    let Ok(heading) = Row::naming(title, Aside(""));
    let Ok(controls) = inactivity_profile_rows(profile);
    rows.push(heading);
    rows.extend(controls);
  }

  Ok(rows)
}

fn inactivity_profile_rows(profile: idle::Profile) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();

  for action in idle::Action::ALL {
    let label = match action {
      idle::Action::Dim => "Dim Displays After Inactivity",
      idle::Action::Blank => "Turn Displays Off After Inactivity",
      idle::Action::Lock => "Lock After Inactivity",
      idle::Action::Suspend => "Suspend After Inactivity",
    };
    let Ok(delay) = LocalPreferences::run(action.delay(profile));
    let Ok(controls) = idle_delay_rows(label, DelayTarget { action, profile }, delay);
    rows.extend(controls);
  }

  Ok(rows)
}
