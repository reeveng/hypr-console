//! Balanced playback lives in WirePlumber. The CLI, panel and backup reader
//! share the same six settings. Device routes and per-app bypasses are separate.

use console_core_controls::Switch;
use console_core_never::Never;
use console_core_schema::{Assignments, Choices, Codec, Integer, Variant};
use console_core_words::Words;
use console_device_external_programs::{
  Effect, ExternalCommand as _, Program, Programs, capture_text,
};
use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
#[schema(word, key, label)]
pub enum Band {
  #[words(word = "bass", key = "console.balanced-playback.bass", label = "Bass")]
  Bass,
  #[words(
    word = "midrange",
    key = "console.balanced-playback.mid",
    label = "Midrange"
  )]
  Midrange,
  #[words(
    word = "treble",
    key = "console.balanced-playback.treble",
    label = "Treble"
  )]
  Treble,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
#[schema(key, label)]
pub enum Leveling {
  #[words(
    key = "console.balanced-playback.automatic-leveling",
    label = "Automatic Leveling"
  )]
  Automatic,
  #[words(key = "console.balanced-playback.night-mode", label = "Night Mode")]
  Night,
  #[words(
    key = "console.balanced-playback.output-leveling",
    label = "Output Leveling"
  )]
  Output,
}

pub const GAIN: Integer = Integer(-6..=6);
pub const FLAT: i32 = 0;

pub const BOOLEAN: Choices<Switch> = Choices(&[
  Variant {
    encoded: "true",
    value: Switch::On,
  },
  Variant {
    encoded: "false",
    value: Switch::Off,
  },
]);

pub(crate) const CLI_SWITCH: Choices<Switch> = Choices(&[
  Variant {
    encoded: "on",
    value: Switch::On,
  },
  Variant {
    encoded: "off",
    value: Switch::Off,
  },
]);

pub struct Preference<S: Codec<Encoded = str>> {
  key: &'static str,
  schema: S,
  pub default: S::Value,
}

impl Band {
  pub const fn preference(self) -> Result<Preference<Integer>, Never> {
    let Ok(key) = self.key();
    Ok(Preference {
      key,
      schema: GAIN,
      default: FLAT,
    })
  }
}

impl Leveling {
  pub const fn preference(self) -> Result<Preference<Choices<Switch>>, Never> {
    let Ok(key) = self.key();
    let default = match self {
      Self::Automatic | Self::Output => Switch::On,
      Self::Night => Switch::Off,
    };

    Ok(Preference {
      key,
      schema: BOOLEAN,
      default,
    })
  }
}

impl<S: Codec<Encoded = str>> Preference<S>
where
  S::Error: std::fmt::Debug,
{
  pub const fn key(&self) -> Result<&'static str, Never> {
    Ok(self.key)
  }

  pub const fn schema(&self) -> Result<&S, Never> {
    Ok(&self.schema)
  }

  /// The live value precedes any parenthesized saved value in wpctl output.
  pub fn reported(&self, report: &str) -> io::Result<S::Value> {
    let token = report
      .strip_prefix("Value: ")
      .and_then(|value| value.split_whitespace().next())
      .ok_or_else(|| self.invalid("missing wpctl value"))?;
    self
      .schema
      .decode(token)
      .map_err(|fault| self.invalid(fault))
  }

  fn invalid(&self, fault: impl std::fmt::Debug) -> io::Error {
    io::Error::new(
      io::ErrorKind::InvalidData,
      format!("{}: {fault:?}", self.key),
    )
  }

  #[must_use = "read the live value using the supplied program provider"]
  pub fn current<P: Programs>(&self) -> impl Effect<S::Value, io::Error, P> {
    move |programs: &mut P| {
      let report = wpctl(programs, &["settings", self.key])?;
      self.reported(&report)
    }
  }

  #[must_use = "validate before asking WirePlumber to persist this value"]
  pub fn save<P: Programs>(&self, next: S::Value) -> impl Effect<(), io::Error, P> {
    move |programs: &mut P| {
      let mut encoded = self
        .schema
        .encode(&next)
        .map_err(|fault| self.invalid(fault))?;
      // A leading JSON space keeps negative gains out of wpctl's option parser.
      if encoded.starts_with('-') {
        encoded.insert(0, ' ');
      }
      let _reply = wpctl(programs, &["settings", "--save", self.key, &encoded])?;
      Ok(())
    }
  }

  fn export<P: Programs>(&self, programs: &mut P, values: &mut Assignments) -> io::Result<()> {
    let value = self.current().run(programs)?;
    let encoded = self
      .schema
      .encode(&value)
      .map_err(|fault| self.invalid(fault))?;
    values.insert(self.key.to_owned(), encoded);
    Ok(())
  }
}

/// Export the effective values in canonical WirePlumber spelling. The six
/// observations are sequential. A failed read returns no partial backup.
#[must_use = "supply the program provider to read WirePlumber"]
pub fn export<P: Programs>() -> impl Effect<Assignments, io::Error, P> {
  move |programs: &mut P| {
    let mut values = Assignments::new();
    for mode in Leveling::VARIANTS {
      let Ok(setting) = mode.preference();
      setting.export(programs, &mut values)?;
    }
    for band in Band::VARIANTS {
      let Ok(setting) = band.preference();
      setting.export(programs, &mut values)?;
    }
    Ok(values)
  }
}

fn wpctl(programs: &mut impl Programs, arguments: &[&str]) -> io::Result<String> {
  let Ok(mut command) = Program::Wpctl.command();
  command.args(arguments);
  capture_text(command).run(programs)
}
