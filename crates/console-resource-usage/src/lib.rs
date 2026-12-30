//! Resource readings, their log format, and usage calculated from those readings.

#![no_std]
#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsSubtract;
extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use console_core_never::Never;
use console_core_number_conversion::{Float, index};

use core::cmp::Ordering;

pub mod hardware;
mod hardware_report;
pub use hardware_report::summarize_hardware;
mod record;
pub use record::{MAX_RECORD_BYTES, of};

const FRACTION: u32 = 1;

const WHOLE_NUMBER: u32 = 0;

const HOUR: f64 = 3_600.0;

const WHOLE: f64 = 100.0;

const NONE: f64 = 0.0;

const NAMED: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "this is the scalar representation of the Seconds unit for wall and CPU time"
  )
)]
pub struct Seconds(pub f64);

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "partial hours are the time denominator when turning battery energy into watts"
  )
)]
pub struct Hours(pub f64);

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "this is the scalar representation of battery energy in watt-hours"
  )
)]
pub struct WattHours(pub f64);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sample {
  #[default]
  Periodic,
  BeforeSleep,
  AfterSleep,
  PluggedIn,
  Unplugged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Supply {
  Mains,
  Battery,
  WithoutBattery,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Power {
  pub sample: Sample,
  pub supply: Option<Supply>,
  pub full: Option<WattHours>,
  pub design: Option<WattHours>,
  pub profile: Option<String>,
  pub brightness_percent: Option<u32>,
  pub refresh_millihertz: Option<u32>,
  pub boot: Option<String>,
  pub build: Option<String>,
  pub monotonic_ns: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Moment {
  pub at: u64,
  pub up: Option<Seconds>,
  pub slept: Seconds,
  pub energy: Option<WattHours>,
  pub draw: Option<f64>,
  pub gpu: Option<f64>,
  pub percent: Option<i32>,
  pub power: Power,
  pub hardware: Option<hardware::Hardware>,
  pub busy: Vec<(String, f64)>,
  pub held: Vec<(String, f64)>,
  pub restarts: Vec<(String, f64)>,
  pub crashes: Vec<(String, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Used {
  pub awake: Seconds,
  pub asleep: Seconds,
  pub watthours: WattHours,
  pub flat: Hours,
  pub gpu: Option<f64>,
  pub busy: Vec<(String, f64)>,
  pub grew: Vec<(String, f64)>,
  pub restarted: Vec<(String, f64)>,
  pub crashed: Vec<(String, f64)>,
  pub worst_sleep: Option<Sleep>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sleep {
  pub woke: u64,
  pub asleep: Seconds,
  pub watthours: WattHours,
}

impl Sleep {
  pub fn at_most(self) -> Result<f64, Never> {
    Ok(self.watthours.0 / (self.asleep.0 / HOUR))
  }
}

#[doc = "Only consecutive battery samples across a suspend and resume can measure sleep drain."]
pub fn last_battery_sleep(moments: &[Moment]) -> Result<Option<Sleep>, Never> {
  Ok(
    moments
      .array_windows::<2>()
      .rev()
      .find_map(|[before, after]| {
        let Ok(sleep) = battery_sleep(before, after);
        sleep
      }),
  )
}

fn battery_sleep(before: &Moment, after: &Moment) -> Result<Option<Sleep>, Never> {
  let endpoints = (&before.power, &after.power);

  match endpoints {
    (
      Power {
        sample: Sample::BeforeSleep,
        supply: Some(Supply::Battery),
        boot: Some(_),
        ..
      },
      Power {
        sample: Sample::AfterSleep,
        supply: Some(Supply::Battery),
        boot: Some(_),
        ..
      },
    ) => {}
    _ => return Ok(None),
  }

  let Ok(interval) = elapsed(before, after);
  Ok(interval.and_then(|duration| {
    let (WattHours(start), WattHours(end)) = before.energy.zip(after.energy)?;
    let Ok(asleep) = sleep_duration(before, after, duration);

    match start.partial_cmp(&end) {
      Some(Ordering::Equal | Ordering::Greater) => {}
      Some(Ordering::Less) | None => return None,
    }

    match asleep.0.partial_cmp(&(duration.0 / 2.0)) {
      Some(Ordering::Greater) => Some(Sleep {
        woke: after.at,
        asleep,
        watthours: WattHours(start - end),
      }),
      Some(Ordering::Less | Ordering::Equal) | None => None,
    }
  }))
}

fn json_string(text: &str) -> Result<String, Never> {
  Ok(serde_json::Value::String(text.to_string()).to_string())
}

pub type EncodingError = serde_json::Error;

pub fn serialize(moment: &Moment) -> Result<String, EncodingError> {
  let mut text = format!("{{\"at\":{}", moment.at);

  match moment.up {
    Some(Seconds(up)) => text.push_str(&format!(",\"up\":{up:.1}")),
    None => {}
  }

  let Seconds(slept) = moment.slept;
  text.push_str(&format!(",\"slept\":{slept:.1}"));

  let Ok(()) = serialize_energy(moment, &mut text);

  let encoded_power = serialize_encoded_power(moment, &mut text)?;

  match encoded_power {
    Some(power) => text.push_str(&format!(",\"power\":{power}")),
    None => {}
  }

  if let Some(reading) = &moment.hardware {
    let encoded = serde_json::to_string(reading)?;
    text.push_str(",\"hardware\":");
    text.push_str(&encoded);
  }

  let Ok(busy) = object(&moment.busy, FRACTION);
  let Ok(held) = object(&moment.held, FRACTION);
  let Ok(restarts) = object(&moment.restarts, WHOLE_NUMBER);
  let Ok(crashes) = object(&moment.crashes, WHOLE_NUMBER);

  text.push_str(&format!(
    ",\"busy\":{busy},\"held\":{held},\"restarts\":{restarts},\"crashes\":{crashes}}}"
  ));

  Ok(text)
}

fn serialize_energy(moment: &Moment, text: &mut String) -> Result<(), Never> {
  match moment.energy {
    Some(WattHours(energy)) => text.push_str(&format!(",\"energy\":{energy:.3}")),
    None => {}
  }

  match moment.draw {
    Some(draw) => text.push_str(&format!(",\"draw\":{draw:.2}")),
    None => {}
  }

  Ok(())
}

fn serialize_encoded_power(
  moment: &Moment,
  text: &mut String,
) -> Result<Option<String>, EncodingError> {
  match moment.gpu {
    Some(gpu) => text.push_str(&format!(",\"gpu\":{gpu:.2}")),
    None => {}
  }

  match moment.percent {
    Some(percent) => text.push_str(&format!(",\"percent\":{percent}")),
    None => {}
  }

  match &moment.power {
    Power {
      sample: Sample::Periodic,
      supply: None,
      full: None,
      design: None,
      profile: None,
      brightness_percent: None,
      refresh_millihertz: None,
      boot: None,
      build: None,
      monotonic_ns: None,
    } => Ok(None),
    recorded => serde_json::to_string(recorded).map(Some),
  }
}

fn object(named: &[(String, f64)], places: u32) -> Result<String, Never> {
  let Ok(places_2) = index(places);
  let mut text = String::from("{");
  let mut separator = "";

  for (named_2, amount) in named {
    let Ok(named_3) = json_string(named_2);

    text.push_str(&format!(
      "{separator}{named}:{amount:.places$}",
      named = named_3,
      places = places_2
    ));
    separator = ",";
  }

  text.push('}');

  Ok(text)
}

pub fn largest(summed: BTreeMap<String, f64>) -> Result<Vec<(String, f64)>, Never> {
  let mut gathered: Vec<(String, f64)> = summed.into_iter().collect();

  let Ok(named) = index(NAMED);

  gathered.sort_by(|one, another| another.1.total_cmp(&one.1));
  gathered.truncate(named);

  Ok(gathered)
}

pub fn usage_between(moments: &[Moment]) -> Result<Option<Used>, Never> {
  let mut used = Used {
    awake: Seconds(NONE),
    asleep: Seconds(NONE),
    watthours: WattHours(NONE),
    flat: Hours(NONE),
    gpu: None,
    busy: Vec::new(),
    grew: Vec::new(),
    restarted: Vec::new(),
    crashed: Vec::new(),
    worst_sleep: None,
  };
  let Ok(gpu) = account_windows(moments, &mut used);

  match (used.awake.0 + used.asleep.0).partial_cmp(&NONE) {
    Some(Ordering::Greater) => {}
    Some(Ordering::Less | Ordering::Equal) | None => return Ok(None),
  }

  let Ok(counted) = regular_counts(moments);
  let Ok(grew) = grew(moments);
  let Ok(busy) = largest(counted.busy);
  let Ok(restarted) = largest(counted.restarted);
  let Ok(crashed) = largest(counted.crashed);
  used.gpu = gpu;
  used.busy = busy;
  used.grew = grew;
  used.restarted = restarted;
  used.crashed = crashed;

  Ok(Some(used))
}

fn account_windows(moments: &[Moment], used: &mut Used) -> Result<Option<f64>, Never> {
  let mut drawn = (NONE, NONE);

  for [before, after] in moments.array_windows::<2>() {
    let Ok(window) = elapsed(before, after);

    let went = match window {
      Some(went) => went,
      None => continue,
    };

    let Ok(()) = account_window(used, before, after, went);

    let Ok(()) = account_windows_for_pair(&mut drawn, after);
  }

  Ok(match drawn.1.partial_cmp(&NONE) {
    Some(Ordering::Greater) => Some(drawn.0 / drawn.1),
    Some(Ordering::Less | Ordering::Equal) | None => None,
  })
}

fn account_windows_for_pair(drawn: &mut (f64, f64), after: &Moment) -> Result<(), Never> {
  match after.gpu {
    Some(watts) => *drawn = (drawn.0 + watts, drawn.1 + 1.0),
    None => {}
  }

  Ok(())
}

fn elapsed(before: &Moment, after: &Moment) -> Result<Option<Seconds>, Never> {
  let boots = before.power.boot.as_ref().zip(after.power.boot.as_ref());

  match boots.map(|(earlier, later)| earlier.cmp(later)) {
    Some(Ordering::Less | Ordering::Greater) => return Ok(None),
    Some(Ordering::Equal) | None => {}
  }

  Ok(
    before
      .up
      .zip(after.up)
      .and_then(|(Seconds(was), Seconds(is))| match is.partial_cmp(&was) {
        Some(Ordering::Greater) => Some(Seconds(is - was)),
        Some(Ordering::Less | Ordering::Equal) | None => None,
      }),
  )
}

#[derive(Default)]
struct CounterTotals {
  busy: BTreeMap<String, f64>,
  restarted: BTreeMap<String, f64>,
  crashed: BTreeMap<String, f64>,
}

fn regular_counts(moments: &[Moment]) -> Result<CounterTotals, Never> {
  let mut totals = CounterTotals::default();
  let mut regular = moments.iter().flat_map(|moment| match moment.power.sample {
    Sample::Periodic => Some(moment),
    Sample::BeforeSleep | Sample::AfterSleep | Sample::PluggedIn | Sample::Unplugged => None,
  });
  let mut previous = match regular.next() {
    Some(first) => first,
    None => return Ok(totals),
  };

  for after in regular {
    let before = core::mem::replace(&mut previous, after);
    let Ok(window) = elapsed(before, after);

    match window {
      Some(Seconds(_)) => {}
      None => continue,
    }

    let Ok(()) = add_growth(
      Counted {
        before: &before.busy,
        after: &after.busy,
        unseen: Unseen::Unknown,
      },
      &mut totals.busy,
    );
    let Ok(()) = add_growth(
      Counted {
        before: &before.restarts,
        after: &after.restarts,
        unseen: Unseen::None,
      },
      &mut totals.restarted,
    );
    let Ok(()) = add_growth(
      Counted {
        before: &before.crashes,
        after: &after.crashes,
        unseen: Unseen::None,
      },
      &mut totals.crashed,
    );
  }

  Ok(totals)
}

fn sleep_duration(
  before: &Moment,
  after: &Moment,
  Seconds(elapsed): Seconds,
) -> Result<Seconds, Never> {
  let paired = (before.power.sample, after.power.sample);
  Ok(Seconds(
    match (paired, before.power.monotonic_ns, after.power.monotonic_ns) {
      ((Sample::BeforeSleep, Sample::AfterSleep), None, _)
      | ((Sample::BeforeSleep, Sample::AfterSleep), _, None) => elapsed,
      _ => (after.slept.0 - before.slept.0).clamp(NONE, elapsed),
    },
  ))
}

fn account_window(
  used: &mut Used,
  before: &Moment,
  after: &Moment,
  Seconds(elapsed): Seconds,
) -> Result<(), Never> {
  let Ok(Seconds(asleep)) = sleep_duration(before, after, Seconds(elapsed));
  let awake = (elapsed - asleep).max(NONE);

  used.awake.0 += awake;
  used.asleep.0 += asleep;

  let Ok(WattHours(dropped)) = battery_drain(before, after);

  match dropped.partial_cmp(&NONE) {
    Some(Ordering::Greater) => {}
    Some(Ordering::Less | Ordering::Equal) | None => return Ok(()),
  }

  match asleep.partial_cmp(&NONE) {
    Some(Ordering::Less | Ordering::Equal) | None => {
      let Ok(wall) = after.at.within_limits_subtract(before.at).float();
      used.watthours.0 += dropped;
      used.flat.0 += wall / HOUR;
    }
    Some(Ordering::Greater) => {}
  }

  match asleep.partial_cmp(&awake) {
    Some(Ordering::Greater) => {
      let slept = Sleep {
        woke: after.at,
        asleep: Seconds(asleep),
        watthours: WattHours(dropped),
      };
      let Ok(worse) = worse(used.worst_sleep, slept);

      used.worst_sleep = Some(worse);
    }
    Some(Ordering::Less | Ordering::Equal) | None => {}
  }

  Ok(())
}

fn battery_drain(before: &Moment, after: &Moment) -> Result<WattHours, Never> {
  match (before.power.supply, after.power.supply) {
    (Some(Supply::Battery) | None, Some(Supply::Battery) | None) => {}
    (Some(Supply::Battery), Some(Supply::Mains)) => match after.power.sample {
      Sample::PluggedIn => {}
      Sample::Periodic | Sample::BeforeSleep | Sample::AfterSleep | Sample::Unplugged => {
        return Ok(WattHours(NONE));
      }
    },
    (Some(Supply::Mains | Supply::WithoutBattery), Some(_) | None)
    | (None, Some(Supply::Mains))
    | (Some(Supply::Battery) | None, Some(Supply::WithoutBattery)) => return Ok(WattHours(NONE)),
  }

  let readings = before.energy.zip(after.energy);

  Ok(WattHours(
    readings.map_or(NONE, |(was, is)| (was.0 - is.0).max(NONE)),
  ))
}

fn worse(held: Option<Sleep>, slept: Sleep) -> Result<Sleep, Never> {
  let held_3 = match held {
    Some(held_2) => held_2,
    None => return Ok(slept),
  };
  let Ok(was) = held_3.at_most();
  let Ok(is) = slept.at_most();

  Ok(match is.partial_cmp(&was) {
    Some(Ordering::Greater) => slept,
    Some(Ordering::Less | Ordering::Equal) | None => held_3,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unseen {
  Unknown,
  None,
}

impl Unseen {
  fn baseline(self) -> Result<Option<f64>, Never> {
    Ok(match self {
      Self::Unknown => None,
      Self::None => Some(NONE),
    })
  }
}

struct Counted<'a> {
  before: &'a [(String, f64)],
  after: &'a [(String, f64)],
  unseen: Unseen,
}

fn add_growth(counted: Counted<'_>, into: &mut BTreeMap<String, f64>) -> Result<(), Never> {
  let earlier: BTreeMap<&str, f64> = counted
    .before
    .iter()
    .map(|(named, amount)| (named.as_str(), *amount))
    .collect();

  let Ok(unseen) = counted.unseen.baseline();

  for (named, amount) in counted.after {
    let since = match earlier.get(named.as_str()).copied().or(unseen) {
      Some(was) => amount - was,
      None => continue,
    };

    match since.partial_cmp(&NONE) {
      Some(Ordering::Greater) => *into.entry(named.clone()).or_insert(NONE) += since,
      Some(Ordering::Less | Ordering::Equal) | None => {}
    }
  }

  Ok(())
}

fn grew(moments: &[Moment]) -> Result<Vec<(String, f64)>, Never> {
  let mut read = moments
    .iter()
    .flat_map(|moment| match moment.held.as_slice() {
      [] => None,
      [_, ..] => Some(moment),
    });

  let (first, last) = match read.next().zip(read.next_back()) {
    Some(pair) => pair,
    None => return Ok(Vec::new()),
  };
  let Ok(grown) = grew_grown(first, last);

  largest(grown)
}

fn grew_grown(first: &Moment, last: &Moment) -> Result<BTreeMap<String, f64>, Never> {
  let earlier: BTreeMap<&str, f64> = first
    .held
    .iter()
    .map(|(named, megabytes)| (named.as_str(), *megabytes))
    .collect();
  let mut grown: BTreeMap<String, f64> = BTreeMap::new();

  for (named, megabytes) in &last.held {
    let since = match earlier.get(named.as_str()) {
      Some(was) => megabytes - was,
      None => continue,
    };

    match since.partial_cmp(&NONE) {
      Some(Ordering::Greater) => {
        grown.insert(named.clone(), since);
      }
      Some(Ordering::Less | Ordering::Equal) | None => {}
    }
  }

  Ok(grown)
}

pub fn watts(used: &Used) -> Result<Option<f64>, Never> {
  match used.flat.0.partial_cmp(&NONE) {
    Some(Ordering::Greater) => {}
    Some(Ordering::Less | Ordering::Equal) | None => return Ok(None),
  }

  Ok(match used.watthours.0.partial_cmp(&NONE) {
    Some(Ordering::Greater) => Some(used.watthours.0 / used.flat.0),
    Some(Ordering::Less | Ordering::Equal) | None => None,
  })
}

fn stretch(Seconds(seconds): Seconds) -> Result<String, Never> {
  let Ok(hours) = console_core_number_conversion::toward_zero_u64(seconds / HOUR);
  let Ok(minutes) = console_core_number_conversion::toward_zero_u64((seconds / 60.0) % 60.0);

  Ok(format!("{hours}h {minutes:02}m"))
}

fn counts(text: &mut String, heading: &str, counted: &[(String, f64)]) -> Result<(), Never> {
  match counted.len() {
    0 => {}
    1.. => {
      text.push_str(&format!("\n{heading}\n"));

      for (named, times) in counted {
        text.push_str(&format!("  {named:<24}{times:>6.0} times\n"));
      }
    }
  }

  Ok(())
}

pub fn summarize(used: &Used) -> Result<String, Never> {
  let Ok(awake) = stretch(used.awake);
  let Ok(asleep) = stretch(used.asleep);
  let mut text = format!("{awake} awake, {asleep} asleep\n");
  let Ok(drawn) = watts(used);

  match drawn {
    Some(drawn_2) => {
      let Ok(flat) = stretch(Seconds(used.flat.0 * HOUR));

      text.push_str(&format!(
        "{drawn:.1} W awake, {:.1} Wh over {flat} of it\n",
        used.watthours.0,
        drawn = drawn_2
      ));
    }
    None => text
      .push_str("never awake off the cable for a whole reading, so nothing says what it draws\n"),
  }

  let Ok(()) = summarize_push_str(used, &mut text);

  match used.grew.len() {
    0 => {}
    1.. => {
      text.push_str("\nwhat grew in memory from the first reading to the last\n");

      for (named, megabytes) in &used.grew {
        text.push_str(&format!("  {named:<24}{megabytes:>6.1} MB\n"));
      }
    }
  }

  let Ok(()) = counts(&mut text, "what systemd started again", &used.restarted);
  let Ok(()) = counts(&mut text, "what dumped core", &used.crashed);

  Ok(text)
}

fn summarize_push_str(used: &Used, text: &mut String) -> Result<(), Never> {
  match used.gpu {
    Some(gpu) => text.push_str(&format!("the graphics drew {gpu:.1} W\n")),
    None => {}
  }

  match used.worst_sleep {
    Some(slept) => {
      let Ok(asleep_2) = stretch(slept.asleep);
      let Ok(at_most) = slept.at_most();

      text.push_str(&format!(
                  "the worst sleep drew at most {at_most:.2} W: {:.1} Wh over {asleep} asleep, woken at {}\n",
                  slept.watthours.0, slept.woke
              , asleep = asleep_2));
    }
    None => {}
  }

  text.push_str("\nwhat spent the time awake\n");

  for (named, seconds) in &used.busy {
    let share = seconds / used.awake.0 * WHOLE;

    text.push_str(&format!("  {named:<24}{share:>6.1} % of a core\n"));
  }

  Ok(())
}
