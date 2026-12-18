//! logind owns the lid and chooses the supported sleep operation at request
//! time. The page observes capability separately from the saved preference.
use std::io;

use console_application_settings_controls::rows::{Offered, one_of_with};
use console_battery::PowerSource;
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_external_programs::{LocalPrograms, Program};
use console_core_never::Never;
use console_core_words::Words;
use console_operating_system_linux::resource_usage::{self, LocalResources};
use console_panel_user_interface::page::{Aside, Row};
use console_panel_user_interface::tasks::Task;
use console_program_contract::{Command, ExitStatus, Notification};
use console_resource_usage::Sleep;

const DEFAULT: &str = "/etc/systemd/sleep.conf.d/60-console.conf";
const CHOICE: &str = "/etc/systemd/sleep.conf.d/70-console-choice.conf";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
enum Delay {
  #[words(instance = "off", label = "Never")]
  Off,
  #[words(instance = "1min", label = "1 min")]
  Minute,
  #[words(instance = "15min", label = "15 min")]
  QuarterHour,
  #[words(instance = "30min", label = "30 min")]
  HalfHour,
  #[words(instance = "60min", label = "1 hour")]
  Hour,
}

impl Delay {
  const ALL: [Self; 5] = [
    Self::Off,
    Self::Minute,
    Self::QuarterHour,
    Self::HalfHour,
    Self::Hour,
  ];

  fn from_preset(contents: &str) -> Result<Option<Self>, Never> {
    Ok(contents.lines().find_map(|line| match line.trim() {
      "AllowSuspendThenHibernate=no" => Some(Self::Off),
      "HibernateDelaySec=1min" => Some(Self::Minute),
      "HibernateDelaySec=15min" => Some(Self::QuarterHour),
      "HibernateDelaySec=30min" => Some(Self::HalfHour),
      "HibernateDelaySec=60min" => Some(Self::Hour),
      _ => None,
    }))
  }

  fn offer(self) -> Result<Offered, Never> {
    let Ok(instance) = self.instance();
    let Ok(label) = self.label();
    let unit = format!("console-adaptive-sleep@{instance}.service");
    let Ok(runs) = Command::external(Program::Systemctl, &["start", &unit]);

    Ok(Offered {
      said: label.to_owned(),
      runs,
    })
  }
}

fn saved_delay() -> io::Result<Option<Delay>> {
  let preset = match LocalFiles::run(filesystem::read_text(CHOICE)) {
    Ok(preset) => preset,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => LocalFiles::run(filesystem::read_text(DEFAULT))?,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
    },
  };
  let Ok(delay) = Delay::from_preset(&preset);
  Ok(delay)
}

fn change(command: Command) -> Result<Task, Never> {
  let Ok(created) = Task::of(command);
  let Ok(task) = created.from_application(console_notifications::Application("Settings"));
  task.then(|reply| {
    Ok(match reply.status {
      ExitStatus::Success => None,
      ExitStatus::Failure(_) | ExitStatus::Interrupt => Some(Notification {
        summary: "Could not change adaptive sleep".to_owned(),
        body: Some(reply.error_output.trim().to_owned()),
      }),
    })
  })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Capability {
  Available,
  Unavailable,
  NoDiskSwap,
  Denied,
  Unknown,
}

fn capability(reply: &str) -> Result<Capability, Never> {
  Ok(match reply.trim() {
    "s \"yes\"" => Capability::Available,
    "s \"na\"" => Capability::Unavailable,
    "s \"no\"" | "s \"challenge\"" => Capability::Denied,
    _ => Capability::Unknown,
  })
}

fn unavailable(swaps: &str) -> Result<Capability, Never> {
  let mut lines = swaps.lines();

  match lines.next().and_then(|line| line.split_whitespace().next()) {
    Some("Filename") => {}
    Some(_) | None => return Ok(Capability::Unavailable),
  }

  for line in lines {
    let mut fields = line.split_whitespace();
    let zram = fields
      .next()
      .and_then(
        |path| match std::path::Path::new(path).strip_prefix("/dev") {
          Ok(name) => Some(name),
          Err(_other_device) => None,
        },
      )
      .and_then(|name| name.to_str())
      .and_then(|name| name.strip_prefix("zram"))
      .filter(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()));

    match (zram, fields.next()) {
      (Some(_), Some("partition")) => {}
      _ => return Ok(Capability::Unavailable),
    }
  }

  Ok(Capability::NoDiskSwap)
}

fn probe(method: &str) -> Result<Capability, Never> {
  match LocalPrograms::run(console_bus::cli::capture(&[
    "--system",
    "--timeout=2s",
    "call",
    "org.freedesktop.login1",
    "/org/freedesktop/login1",
    "org.freedesktop.login1.Manager",
    method,
  ])) {
    Ok(reply) => capability(&reply),
    Err(fault) => {
      console_core_logging::warn!("settings: checking {method}: {fault}");
      Ok(Capability::Unknown)
    }
  }
}

fn adaptive_support() -> Result<Capability, Never> {
  let Ok(support) = probe("CanSuspendThenHibernate");

  match support {
    Capability::Unavailable => match LocalFiles::run(filesystem::read_text("/proc/swaps")) {
      Ok(swaps) => unavailable(&swaps),
      Err(fault) => {
        console_core_logging::warn!("settings: reading active swap: {fault}");
        Ok(support)
      }
    },
    Capability::Available | Capability::NoDiskSwap | Capability::Denied | Capability::Unknown => {
      Ok(support)
    }
  }
}

fn controls(
  delay: Option<Delay>,
  support: Capability,
  direct: Capability,
) -> Result<Vec<Row>, Never> {
  let state = match (delay, support) {
    (None, Capability::NoDiskSwap) => "Hibernation needs disk swap",
    (None, _) => "System policy unknown",
    (Some(Delay::Off), _) => "Suspend only",
    (Some(_), Capability::Available) => "Ready on battery",
    (Some(_), Capability::NoDiskSwap) => "Suspend only · needs disk swap",
    (Some(_), Capability::Unavailable) => "Suspend only · hibernation unavailable",
    (Some(_), Capability::Denied) => "Hibernation needs permission",
    (Some(_), Capability::Unknown) => "Could not check hibernation",
  };
  let Ok(title) = Row::naming("Adaptive Sleep", Aside(state));
  let mut rows = vec![title];

  match delay {
    Some(selected) => {
      let Ok(picker) = one_of_with(
        "Hibernate on Battery After",
        (&Delay::ALL, Some(selected)),
        Delay::offer,
        change,
      );
      rows.extend(picker);
    }
    None => {}
  }

  match direct {
    Capability::Available => {
      let Ok(now) = crate::power::row(crate::power::Request::Hibernate);
      rows.push(now);
    }
    Capability::Unavailable
    | Capability::NoDiskSwap
    | Capability::Denied
    | Capability::Unknown => {}
  }

  Ok(rows)
}

fn measurement() -> io::Result<Option<Sleep>> {
  let Ok(location) = LocalResources::run(resource_usage::where_());

  match location {
    Some(path) => LocalFiles::run(resource_usage::recent_sleep(&path)),
    None => Ok(None),
  }
}

fn reading(sleep: Sleep) -> Result<Row, Never> {
  let Ok(watts) = sleep.at_most();
  let hours = sleep.asleep.0 / 3600.0;
  let energy = sleep.watthours.0;
  let detail = format!("{hours:.2} h · {energy:.2} Wh · {watts:.2} W");
  Row::text("Last Sleep on Battery", Aside(&detail))
}

pub(super) fn rows(source: PowerSource) -> Result<Vec<Row>, Never> {
  match source {
    PowerSource::WithoutBattery => return Ok(Vec::new()),
    PowerSource::PluggedIn | PowerSource::OnBattery => {}
  }

  let delay = match saved_delay() {
    Ok(delay) => delay,
    Err(fault) => {
      console_core_logging::warn!("settings: reading adaptive sleep policy: {fault}");
      None
    }
  };
  let Ok(support) = adaptive_support();
  let Ok(direct) = probe("CanHibernate");
  let Ok(mut rows) = controls(delay, support, direct);

  match measurement() {
    Ok(Some(sleep)) => {
      let Ok(row) = reading(sleep);
      rows.push(row);
    }
    Ok(None) => {}
    Err(fault) => console_core_logging::warn!("settings: reading sleep history: {fault}"),
  }

  Ok(rows)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_resource_usage::{Seconds, WattHours};

  #[test]
  fn every_choice_round_trips_through_its_packaged_preset() {
    let presets = [
      include_str!("../../../files/etc/console-sleep/off.conf"),
      include_str!("../../../files/etc/console-sleep/1min.conf"),
      include_str!("../../../files/etc/console-sleep/15min.conf"),
      include_str!("../../../files/etc/console-sleep/30min.conf"),
      include_str!("../../../files/etc/console-sleep/60min.conf"),
    ];
    let unit = include_str!("../../../files/etc/systemd/system/console-adaptive-sleep@.service");
    assert_eq!(presets.len(), Delay::ALL.len());

    for (delay, contents) in Delay::ALL.into_iter().zip(presets) {
      assert_eq!(Delay::from_preset(contents), Ok(Some(delay)));
      let Ok(offer) = delay.offer();
      let Ok(instance) = delay.instance();
      assert!(unit.split_whitespace().any(|token| token == instance));
      assert_eq!(
        offer.runs.arguments,
        [
          "start",
          &format!("console-adaptive-sleep@{instance}.service")
        ]
      );
    }

    let defaults = include_str!("../../../files/etc/systemd/sleep.conf.d/60-console.conf");
    assert_eq!(Delay::from_preset(defaults), Ok(Some(Delay::Minute)));
    assert!(defaults.lines().any(|line| line == "HibernateOnACPower=no"));
    assert_eq!(Delay::from_preset("[Sleep]\n"), Ok(None));
  }

  #[test]
  fn the_saved_delay_is_distinct_from_logind_support() -> Result<(), &'static str> {
    for (reply, state) in [
      ("s \"yes\"\n", "Ready on battery"),
      ("s \"na\"", "Suspend only · hibernation unavailable"),
      ("s \"no\"", "Hibernation needs permission"),
      ("s \"challenge\"", "Hibernation needs permission"),
      ("", "Could not check hibernation"),
    ] {
      let Ok(support) = capability(reply);
      let Ok(rows) = controls(Some(Delay::HalfHour), support, Capability::Unknown);
      let (heading, picker) = match rows.as_slice() {
        [title, options] => (title, options),
        _ => return Err("missing sleep controls"),
      };
      assert_eq!(heading.aside, state);
      assert_eq!(
        picker.choices.as_ref().map(|options| options.chosen),
        Some(3)
      );
    }

    let Ok(off) = controls(
      Some(Delay::Off),
      Capability::Unavailable,
      Capability::Available,
    );
    let title = off.first().ok_or("missing title")?;
    assert_eq!(title.aside, "Suspend only");
    assert_eq!(
      off.last().map(|row| row.says.as_str()),
      Some("Hibernate Now")
    );

    for direct in [
      Capability::Denied,
      Capability::Unknown,
      Capability::Unavailable,
    ] {
      let Ok(hidden) = controls(Some(Delay::Minute), Capability::Available, direct);
      assert!(hidden.iter().all(|row| row.says != "Hibernate Now"));
    }

    let Ok(desktop) = rows(PowerSource::WithoutBattery);
    assert!(desktop.is_empty());
    Ok(())
  }

  #[test]
  fn distinguishes_ram_only_swap_from_other_reasons_hibernation_is_unavailable() {
    let header = "Filename Type Size Used Priority\n";
    let ram = format!("{header}/dev/zram0 partition 200 0 100\n/dev/zram12 partition 100 0 50\n");
    assert_eq!(unavailable(header), Ok(Capability::NoDiskSwap));
    assert_eq!(unavailable(&ram), Ok(Capability::NoDiskSwap));

    for disk in [
      "/swap/swapfile file",
      "/dev/nvme0n1p2 partition",
      "/dev/zram-backup partition",
    ] {
      assert_eq!(
        unavailable(&format!("{ram}{disk} 123 0 1")),
        Ok(Capability::Unavailable)
      );
    }

    assert_eq!(unavailable(""), Ok(Capability::Unavailable));
    let Ok(rows) = controls(
      Some(Delay::Minute),
      Capability::NoDiskSwap,
      Capability::Unavailable,
    );
    assert_eq!(
      rows.first().map(|row| row.aside.as_str()),
      Some("Suspend only · needs disk swap")
    );
  }

  #[test]
  fn reports_a_full_sleep_interval_instead_of_the_instantaneous_wake_draw() {
    let Ok(row) = reading(Sleep {
      woke: 50240,
      asleep: Seconds(50237.5),
      watthours: WattHours(5.51),
    });
    assert_eq!(row.aside, "13.95 h · 5.51 Wh · 0.39 W");
  }
}
