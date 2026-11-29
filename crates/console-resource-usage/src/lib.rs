//! Resource readings, their log format, and usage calculated from those readings.

use std::collections::BTreeMap;

use console_core_never::Never;
use console_core_number_conversion::{Float, index};

mod record;
pub use record::{MAX_RECORD_BYTES, of, read_moments};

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

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "this is the scalar representation of battery energy in watt-hours"
  )
)]
pub struct WattHours(pub f64);

#[derive(Debug, Clone, PartialEq)]
pub struct Moment {
  pub at: u64,
  pub up: Option<Seconds>,
  pub slept: Seconds,
  pub energy: Option<WattHours>,
  pub draw: Option<f64>,
  pub gpu: Option<f64>,
  pub percent: Option<i32>,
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

fn json_string(text: &str) -> Result<String, Never> {
  Ok(serde_json::Value::String(text.to_string()).to_string())
}

pub fn serialize(moment: &Moment) -> Result<String, Never> {
  let mut text = format!("{{\"at\":{}", moment.at);

  match moment.up {
    Some(Seconds(up)) => text.push_str(&format!(",\"up\":{up:.1}")),
    None => {}
  }

  let Seconds(slept) = moment.slept;
  text.push_str(&format!(",\"slept\":{slept:.1}"));

  match moment.energy {
    Some(WattHours(energy)) => text.push_str(&format!(",\"energy\":{energy:.3}")),
    None => {}
  }

  match moment.draw {
    Some(draw) => text.push_str(&format!(",\"draw\":{draw:.2}")),
    None => {}
  }

  match moment.gpu {
    Some(gpu) => text.push_str(&format!(",\"gpu\":{gpu:.2}")),
    None => {}
  }

  match moment.percent {
    Some(percent) => text.push_str(&format!(",\"percent\":{percent}")),
    None => {}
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

fn object(named: &[(String, f64)], places: u32) -> Result<String, Never> {
  let Ok(places_2) = index(places);
  let mut text = String::from("{");
  let mut first = true;

  for (named_2, amount) in named {
    match ::core::primitive::bool::then_some(first, ()) {
      ::core::option::Option::Some(()) => {}
      ::core::option::Option::None => text.push(','),
    }

    first = false;

    let Ok(named_3) = json_string(named_2);

    text.push_str(&format!(
      "{named}:{amount:.places$}",
      named = named_3,
      places = places_2
    ));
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
  let mut drawn = (NONE, NONE);
  let mut busy: BTreeMap<String, f64> = BTreeMap::new();
  let mut restarted: BTreeMap<String, f64> = BTreeMap::new();
  let mut crashed: BTreeMap<String, f64> = BTreeMap::new();

  for pair in moments.windows(2) {
    let (before, after) = match (pair.first(), pair.last()) {
      (Some(before), Some(after)) => (before, after),
      (None, _) | (_, None) => continue,
    };

    let went = match (before.up, after.up) {
      (Some(Seconds(was)), Some(Seconds(is))) => Seconds(is - was),
      (None, _) | (_, None) => continue,
    };

    match ::core::primitive::bool::then_some(went.0 > NONE, ()) {
      ::core::option::Option::Some(()) => {}
      ::core::option::Option::None => continue,
    }

    let Ok(()) = account_window(&mut used, before, after, went);

    match after.gpu {
      Some(watts) => drawn = (drawn.0 + watts, drawn.1 + 1.0),
      None => {}
    }

    let Ok(()) = add_growth(
      Counted {
        before: &before.busy,
        after: &after.busy,
        unseen: Unseen::Unknown,
      },
      &mut busy,
    );
    let Ok(()) = add_growth(
      Counted {
        before: &before.restarts,
        after: &after.restarts,
        unseen: Unseen::None,
      },
      &mut restarted,
    );
    let Ok(()) = add_growth(
      Counted {
        before: &before.crashes,
        after: &after.crashes,
        unseen: Unseen::None,
      },
      &mut crashed,
    );
  }

  match ::core::primitive::bool::then_some(used.awake.0 > NONE, ()) {
    ::core::option::Option::Some(()) => {}
    ::core::option::Option::None => return Ok(None),
  }

  used.gpu = match ::core::primitive::bool::then_some(drawn.1 > NONE, ()) {
    ::core::option::Option::Some(()) => Some(drawn.0 / drawn.1),
    ::core::option::Option::None => None,
  };

  let Ok(busy_2) = largest(busy);
  let Ok(grew) = grew(moments);
  let Ok(restarted_2) = largest(restarted);
  let Ok(crashed_2) = largest(crashed);

  used.busy = busy_2;
  used.grew = grew;
  used.restarted = restarted_2;
  used.crashed = crashed_2;

  Ok(Some(used))
}

fn account_window(
  used: &mut Used,
  before: &Moment,
  after: &Moment,
  Seconds(elapsed): Seconds,
) -> Result<(), Never> {
  let Ok(wall) = after.at.saturating_sub(before.at).float();
  let asleep = (after.slept.0 - before.slept.0).max(NONE);
  let awake = (elapsed - asleep).max(NONE);

  used.awake.0 += awake;
  used.asleep.0 += asleep;

  let dropped = match (before.energy, after.energy) {
    (Some(WattHours(was)), Some(WattHours(is))) => (was - is).max(NONE),
    (None, _) | (_, None) => NONE,
  };

  match (dropped > NONE, asleep > NONE) {
    (true, false) => {
      used.watthours.0 += dropped;
      used.flat.0 += wall / HOUR;
    }
    (true, true) | (false, false) | (false, true) => {}
  }

  match (dropped > NONE, asleep > awake) {
    (true, true) => {
      let slept = Sleep {
        woke: after.at,
        asleep: Seconds(asleep),
        watthours: WattHours(dropped),
      };
      let Ok(worse) = worse(used.worst_sleep, slept);

      used.worst_sleep = Some(worse);
    }
    (true, false) | (false, true) | (false, false) => {}
  }

  Ok(())
}

fn worse(held: Option<Sleep>, slept: Sleep) -> Result<Sleep, Never> {
  let held_3 = match held {
    Some(held_2) => held_2,
    None => return Ok(slept),
  };
  let Ok(was) = held_3.at_most();
  let Ok(is) = slept.at_most();

  Ok(match ::core::primitive::bool::then_some(is > was, ()) {
    ::core::option::Option::Some(()) => slept,
    ::core::option::Option::None => held_3,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unseen {
  Unknown,
  None,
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

  'over_names: for (named, amount) in counted.after {
    let was = match (earlier.get(named.as_str()), counted.unseen) {
      (Some(was), Unseen::Unknown | Unseen::None) => *was,
      (None, Unseen::None) => NONE,
      (None, Unseen::Unknown) => continue 'over_names,
    };
    let since = amount - was;

    match ::core::primitive::bool::then_some(since > NONE, ()) {
      ::core::option::Option::Some(()) => *into.entry(named.clone()).or_insert(NONE) += since,
      ::core::option::Option::None => {}
    }
  }

  Ok(())
}

fn grew(moments: &[Moment]) -> Result<Vec<(String, f64)>, Never> {
  let mut read = moments.iter().filter(|moment| !moment.held.is_empty());

  let (first, last) = match (read.next(), read.next_back()) {
    (Some(first), Some(last)) => (first, last),
    (None, _) | (_, None) => return Ok(Vec::new()),
  };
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

    match ::core::primitive::bool::then_some(since > NONE, ()) {
      ::core::option::Option::Some(()) => {
        grown.insert(named.clone(), since);
      }
      ::core::option::Option::None => {}
    }
  }

  largest(grown)
}

pub fn watts(used: &Used) -> Result<Option<f64>, Never> {
  Ok(match (used.flat.0 > NONE, used.watthours.0 > NONE) {
    (true, true) => Some(used.watthours.0 / used.flat.0),
    (true, false) | (false, true) | (false, false) => None,
  })
}

fn stretch(Seconds(seconds): Seconds) -> Result<String, Never> {
  let Ok(hours) = console_core_number_conversion::toward_zero_u64(seconds / HOUR);
  let Ok(minutes) = console_core_number_conversion::toward_zero_u64((seconds / 60.0) % 60.0);

  Ok(format!("{hours}h {minutes:02}m"))
}

fn counts(text: &mut String, heading: &str, counted: &[(String, f64)]) -> Result<(), Never> {
  match ::core::primitive::bool::then_some(counted.is_empty(), ()) {
    ::core::option::Option::Some(()) => {}
    ::core::option::Option::None => {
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

  match ::core::primitive::bool::then_some(used.grew.is_empty(), ()) {
    ::core::option::Option::Some(()) => {}
    ::core::option::Option::None => {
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
