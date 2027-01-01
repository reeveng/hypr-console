//! logind owns the lid and chooses the supported sleep operation at request
//! time. The page observes capability separately from the saved preference.
//! Only a missing choice permits reading the packaged default. An unreadable
//! or unrecognised choice leaves the delay unknown in both Settings and the CLI.
use console_core_iteration::reject::*;
use std::io;

use console_application_settings_controls::rows::{Offered, one_of_with};
use console_core_battery::PowerSource;
use console_operating_system_atomic_writes::filesystem::FileSystem;
use console_operating_system_atomic_writes::{Effect, LocalFiles, filesystem};
use console_device_external_programs::{LocalPrograms, Program};
use console_core_never::Never;
use console_core_words::Words;
use console_operating_system::resource_usage::{self, LocalResources};
use console_panel_user_interface::page::{Aside, Row};
use console_panel_user_interface::tasks::Task;
use console_program_contract::{Command, ExitStatus, Notification};
use console_core_resource_usage::Sleep;

const DEFAULT: &str = "/etc/systemd/sleep.conf.d/60-console.conf";
const CHOICE: &str = "/etc/systemd/sleep.conf.d/70-console-choice.conf";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
#[schema(instance)]
pub enum Delay {
  #[words(
    instance = "off",
    label = "Never",
    directive = "AllowSuspendThenHibernate=no"
  )]
  Off,
  #[words(
    instance = "1min",
    label = "1 min",
    directive = "HibernateDelaySec=1min"
  )]
  Minute,
  #[words(
    instance = "15min",
    label = "15 min",
    directive = "HibernateDelaySec=15min"
  )]
  QuarterHour,
  #[words(
    instance = "30min",
    label = "30 min",
    directive = "HibernateDelaySec=30min"
  )]
  HalfHour,
  #[words(
    instance = "60min",
    label = "1 hour",
    directive = "HibernateDelaySec=60min"
  )]
  Hour,
}

impl Delay {
  fn from_preset(contents: &str) -> Result<Option<Self>, Never> {
    Ok(contents.lines().find_map(|line| {
      let Ok(delay) = Self::from_directive(line.trim());

      delay
    }))
  }

  pub fn unit(self) -> Result<String, Never> {
    let Ok(instance) = self.instance();

    Ok(format!("console-adaptive-sleep@{instance}.service"))
  }

  fn offer(self) -> Result<Offered, Never> {
    let Ok(unit) = self.unit();
    let Ok(label) = self.label();
    let Ok(runs) = Command::external(Program::Systemctl, &["start", &unit]);

    Ok(Offered {
      said: label.to_owned(),
      runs,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn saved_delay<Files: FileSystem>() -> impl Effect<Option<Delay>, io::Error, Files> {
  move |files: &mut Files| {
    resolve(files, |source, path| {
      filesystem::read_text(path).run(source)
    })
  }
}

fn resolve<Files>(
  files: &mut Files,
  read: impl Fn(&mut Files, &'static str) -> io::Result<String>,
) -> io::Result<Option<Delay>> {
  let preset = match read(files, CHOICE) {
    Ok(preset) => preset,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => read(files, DEFAULT)?,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
    },
  };
  let Ok(delay) = Delay::from_preset(&preset);
  Ok(delay)
}

fn change(command: Command) -> Result<Task, Never> {
  let Ok(created) = Task::of(command);
  let Ok(task) = created.from_application(console_notifications_client::Application("Settings"));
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

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
enum Capability {
  #[words(timed = "Ready on battery")]
  Available,
  #[words(timed = "Suspend only (hibernation unavailable)")]
  Unavailable,
  #[words(timed = "Suspend only (needs disk swap)")]
  NoDiskSwap,
  #[words(timed = "Hibernation needs permission")]
  Denied,
  #[words(timed = "Could not check hibernation")]
  Unknown,
}

impl Capability {
  fn status(self, delay: Option<Delay>) -> Result<&'static str, Never> {
    match (delay, self) {
      (None, Self::NoDiskSwap) => Ok("Hibernation needs disk swap"),
      (None, _) => Ok("System policy unknown"),
      (Some(Delay::Off), _) => Ok("Suspend only"),
      (Some(_), support) => support.timed(),
    }
  }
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

  match lines.find(|line| matches!(zram_partition(line), Ok(None))) {
    Some(_other_swap) => Ok(Capability::Unavailable),
    None => Ok(Capability::NoDiskSwap),
  }
}

fn zram_partition(line: &str) -> Result<Option<&str>, Never> {
  let mut fields = line.split_whitespace();
  let zram = fields.next().and_then(|path| {
    let Ok(number) = zram_number(std::path::Path::new(path));
    number
  });

  Ok(match (zram, fields.next()) {
    (Some(number), Some("partition")) => Some(number),
    _ => None,
  })
}

fn zram_number(device: &std::path::Path) -> Result<Option<&str>, Never> {
  let name = match device.strip_prefix("/dev") {
    Ok(path) => path,
    Err(_other_device) => return Ok(None),
  };
  Ok(
    name
      .to_str()
      .and_then(|file| file.strip_prefix("zram"))
      .reject(|number| match number.as_bytes() {
        [] => true,
        _ => !number.bytes().all(|byte| byte.is_ascii_digit()),
      }),
  )
}

fn probe(method: &str) -> Result<Capability, Never> {
  match LocalPrograms::run(console_bus_freedesktop::cli::capture(&[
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
  let Ok(state) = support.status(delay);
  let Ok(title) = Row::naming("Adaptive Sleep", Aside(state));
  let mut rows = vec![title];

  match delay {
    Some(selected) => {
      let Ok(picker) = one_of_with(
        "Hibernate on Battery After",
        (Delay::VARIANTS, Some(selected)),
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
  let detail = format!("{hours:.2} h, {energy:.2} Wh, {watts:.2} W");
  Row::text("Last Sleep on Battery", Aside(&detail))
}

fn selected_delay() -> Result<Option<Delay>, Never> {
  Ok(match LocalFiles::run(saved_delay()) {
    Ok(delay) => delay,
    Err(fault) => {
      console_core_logging::warn!("settings: reading adaptive sleep policy: {fault}");
      None
    }
  })
}

pub(super) fn rows(source: PowerSource) -> Result<Vec<Row>, Never> {
  match source {
    PowerSource::WithoutBattery => return Ok(Vec::new()),
    PowerSource::PluggedIn | PowerSource::OnBattery => {}
  }

  let Ok(delay) = selected_delay();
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
  use console_core_resource_usage::{Seconds, WattHours};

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
    assert_eq!(presets.len(), Delay::VARIANTS.len());

    for (&delay, contents) in Delay::VARIANTS.iter().zip(presets) {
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
  fn only_an_absent_choice_uses_the_default() {
    use io::ErrorKind::{NotFound, PermissionDenied};

    let cases = [
      (Ok("AllowSuspendThenHibernate=no"), Ok(Some(Delay::Off))),
      (Ok("HibernateDelaySec=1min"), Ok(Some(Delay::Minute))),
      (Ok("HibernateDelaySec=15min"), Ok(Some(Delay::QuarterHour))),
      (Ok("HibernateDelaySec=30min"), Ok(Some(Delay::HalfHour))),
      (Ok("HibernateDelaySec=60min"), Ok(Some(Delay::Hour))),
      (Ok("HibernateDelaySec=off"), Ok(None)),
      (Ok(""), Ok(None)),
      (Err(NotFound), Err(NotFound)),
      (Err(PermissionDenied), Err(PermissionDenied)),
    ];

    for (choice, saved) in cases {
      for (default, packaged) in cases {
        let mut reads = [(CHOICE, choice), (DEFAULT, default)].into_iter();
        let result = resolve(&mut reads, |pending, path| {
          let (expected, contents) = pending.next().ok_or(io::ErrorKind::InvalidInput)?;
          assert_eq!(path, expected);

          contents.map(str::to_owned).map_err(io::Error::from)
        });
        let absent = saved == Err(NotFound);
        let expected = match absent.then_some(packaged) {
          Some(fallback) => fallback,
          None => saved,
        };
        assert_eq!(reads.next().is_none(), absent);
        assert_eq!(
          result.map_err(|error| error.kind()),
          expected,
          "{choice:?} {default:?}"
        );
      }
    }
  }

  #[test]
  fn the_first_recognised_directive_wins() {
    for &first in Delay::VARIANTS {
      for &second in Delay::VARIANTS {
        let Ok(start) = first.directive();
        let Ok(end) = second.directive();
        let contents = format!("[Sleep]\nHibernateDelaySec=5min\n  {start}  \n{end}");
        assert_eq!(Delay::from_preset(&contents), Ok(Some(first)));
      }
    }
  }

  #[test]
  fn logind_replies_distinguish_denial_from_missing_support() {
    assert_eq!(capability("s \"yes\"\n"), Ok(Capability::Available));
    assert_eq!(capability("s \"na\""), Ok(Capability::Unavailable));
    assert_eq!(capability("s \"no\""), Ok(Capability::Denied));
    assert_eq!(capability("s \"challenge\""), Ok(Capability::Denied));
    assert_eq!(capability(""), Ok(Capability::Unknown));
  }

  #[test]
  fn the_saved_delay_is_distinct_from_logind_support() -> Result<(), &'static str> {
    use Capability::{Available, Denied, NoDiskSwap, Unavailable, Unknown};

    let unknown = "System policy unknown";

    let capabilities = [
      (Available, unknown, "Ready on battery"),
      (
        Unavailable,
        unknown,
        "Suspend only (hibernation unavailable)",
      ),
      (
        NoDiskSwap,
        "Hibernation needs disk swap",
        "Suspend only (needs disk swap)",
      ),
      (Denied, unknown, "Hibernation needs permission"),
      (Unknown, unknown, "Could not check hibernation"),
    ];

    for (support, missing, timed) in capabilities {
      let delays = [
        (None, missing, None),
        (Some(Delay::Off), "Suspend only", Some(0)),
        (Some(Delay::Minute), timed, Some(1)),
        (Some(Delay::QuarterHour), timed, Some(2)),
        (Some(Delay::HalfHour), timed, Some(3)),
        (Some(Delay::Hour), timed, Some(4)),
      ];

      for (delay, status, chosen) in delays {
        for &direct in Capability::VARIANTS {
          let Ok(rendered) = controls(delay, support, direct);
          let mut offered = rendered.iter();
          let title = offered.next().ok_or("missing title")?;
          assert_eq!(title.aside, status, "{delay:?} {support:?} {direct:?}");

          let selections = rendered.iter().flat_map(|row| row.choices.as_ref());
          assert!(selections.map(|options| options.chosen).eq(chosen));
          let picker = chosen.map(|_| "Hibernate on Battery After");
          let immediate = (direct == Available).then_some("Hibernate Now");
          let expected = picker.into_iter().chain(immediate);
          assert!(offered.map(|row| row.says.as_str()).eq(expected));
        }
      }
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
      Some("Suspend only (needs disk swap)")
    );
  }

  #[test]
  fn reports_a_full_sleep_interval_instead_of_the_instantaneous_wake_draw() {
    let Ok(row) = reading(Sleep {
      woke: 50240,
      asleep: Seconds(50237.5),
      watthours: WattHours(5.51),
    });
    assert_eq!(row.aside, "13.95 h, 5.51 Wh, 0.39 W");
  }
}
