//! An install request is data. Only the destination can choose sources,
//! grant permissions, or decide which display modes its hardware supports.

use super::{Configuration, SCHEMA, VERSION, invalid, invalid_section};
use console_core_never::Never;
use console_core_schema::{Codec, Identity, Refine, Schema, Text, Unsigned};
use console_core_words::Words;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io;

mod displays;
use super::super::bounded_sequence;
pub use super::super::first_connection::Panel;
pub use displays::{LAYOUT, Layout, MonitorIdentity, Output};
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Plan {
  #[serde(deserialize_with = "bounded_sequence::<_, _, 4096>")]
  pub packages: Vec<Package>,
  #[serde(deserialize_with = "bounded_sequence::<_, _, 64>")]
  pub layouts: Vec<Layout>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub filters: Option<Filters>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub audio: Option<Audio>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub accessibility: Option<Accessibility>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub updates: Option<Updates>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub power: Option<Power>,
}

pub type Checked<T> = Refine<Identity<T>, io::Error>;

pub const PLAN: Checked<Plan> = Refine {
  schema: Identity::SCHEMA,
  rule: |plan| {
    (plan.packages.len() <= 4096 && plan.layouts.len() <= 64)
      .then_some(())
      .ok_or_else(|| invalid("too many packages or display layouts"))?;
    let mut seen = BTreeSet::new();

    for package in &plan.packages {
      PACKAGE.check(package).map_err(invalid_section)?;
      seen
        .insert(package)
        .then_some(())
        .ok_or_else(|| invalid("duplicate package request"))?;
    }

    for layout in &plan.layouts {
      LAYOUT.check(layout).map_err(invalid_section)?;
    }

    plan
      .audio
      .as_ref()
      .map(|value| AUDIO.check(value))
      .transpose()
      .map_err(invalid_section)?;
    plan
      .accessibility
      .as_ref()
      .map(|value| ACCESSIBILITY.check(value))
      .transpose()
      .map_err(invalid_section)?;
    Ok(())
  },
};

/// Never copy a catalogue entry wholesale. Origins, launcher paths, descriptions,
/// local profiles and package manager options have no representation here.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Package {
  Pacman(String),
  Aur(String),
  Nixpkgs(String),
  Mise(String),
  Flatpak {
    id: String,
    scope: Scope,
    branch: String,
  },
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize, Words)]
#[schema(word)]
#[serde(rename_all = "kebab-case")]
pub enum Scope {
  #[words(word = "user")]
  User,
  #[words(word = "system")]
  System,
}

pub const IDENTIFIER: Text<io::Error> = Text(|name| {
  if name.len() > 255 || !name.starts_with(|c: char| c.is_ascii_alphanumeric()) {
    return Err(invalid("invalid software identifier"));
  }
  for part in name.split('.') {
    if part.is_empty()
      || !part
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'+'))
    {
      return Err(invalid("invalid software identifier"));
    }
  }
  Ok(())
});

pub const PACKAGE: Checked<Package> = Refine {
  schema: Identity::SCHEMA,
  rule: |item| match item {
    Package::Pacman(id) | Package::Aur(id) | Package::Nixpkgs(id) | Package::Mise(id) => {
      IDENTIFIER.check(id)
    }
    Package::Flatpak { id, branch, .. } => {
      IDENTIFIER.check(id)?;
      IDENTIFIER.check(branch)?;
      if id.split('.').count() < 3 || id.contains('+') {
        return Err(invalid("invalid Flatpak application ID"));
      }
      Ok(())
    }
  },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Words)]
#[schema(word)]
#[serde(rename_all = "kebab-case")]
pub enum Switch {
  #[words(word = "on")]
  On,
  #[words(word = "off")]
  Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Words)]
#[schema(word)]
#[serde(rename_all = "kebab-case")]
pub enum ColorFilter {
  #[words(word = "off")]
  Off,
  #[words(word = "grayscale")]
  Grayscale,
  #[words(word = "protanopia")]
  Protanopia,
  #[words(word = "deuteranopia")]
  Deuteranopia,
  #[words(word = "tritanopia")]
  Tritanopia,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filters {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub color: Option<ColorFilter>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub invert: Option<Switch>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub ads: Option<Switch>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub trackers: Option<Switch>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub third_party_cookies: Option<Switch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Words)]
#[schema(word)]
#[serde(rename_all = "kebab-case")]
pub enum AudioOutput {
  #[words(word = "automatic")]
  Automatic,
  #[words(word = "speakers")]
  Speakers,
  #[words(word = "headphones")]
  Headphones,
  #[words(word = "display")]
  Display,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Audio {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub output: Option<AudioOutput>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub volume_percent: Option<u32>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub mute: Option<Switch>,
}

pub const AUDIO: Checked<Audio> = Refine {
  schema: Identity::SCHEMA,
  rule: |audio| {
    audio
      .volume_percent
      .map(|volume| Unsigned(0..=100).check(&volume))
      .transpose()
      .map_err(|_| invalid("invalid playback volume"))?;
    Ok(())
  },
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accessibility {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub text_percent: Option<u32>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub high_contrast: Option<Switch>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub reduced_motion: Option<Switch>,
}

pub const ACCESSIBILITY: Checked<Accessibility> = Refine {
  schema: Identity::SCHEMA,
  rule: |access| {
    access
      .text_percent
      .map(|scale| Unsigned(50..=400).check(&scale))
      .transpose()
      .map_err(|_| invalid("invalid text scale"))?;
    Ok(())
  },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Words)]
#[schema(word)]
#[serde(rename_all = "kebab-case")]
pub enum Updates {
  #[words(word = "manual")]
  Manual,
  #[words(word = "notify")]
  Notify,
  #[words(word = "automatic")]
  Automatic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Words)]
#[schema(word)]
#[serde(rename_all = "kebab-case")]
pub enum Energy {
  #[words(word = "power-saver")]
  PowerSaver,
  #[words(word = "balanced")]
  Balanced,
  #[words(word = "performance")]
  Performance,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Power {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub on_battery: Option<Energy>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub plugged_in: Option<Energy>,
}

/// Stricter than a local checkpoint. A setup can be checked without any I/O.
pub struct Transfer(pub MonitorIdentity);

impl Schema for Transfer {
  type Value = Configuration;
  type Encoded = str;
  type Requirements = ();
  type Error = io::Error;
  type Description = MonitorIdentity;

  fn describe(&self) -> Result<MonitorIdentity, Never> {
    Ok(self.0)
  }

  fn check(&self, document: &Configuration) -> io::Result<()> {
    SCHEMA.check(document)?;
    document
      .installation
      .as_ref()
      .ok_or_else(|| invalid("missing installation plan"))?;
    self.0.check(document)?;

    for kind in [
      super::Kind::Pictures,
      super::Kind::WebPages,
      super::Kind::Text,
    ] {
      let Ok(editor) = kind.preference();
      let id = document
        .preferences
        .applications
        .get(editor.key)
        .ok_or_else(|| invalid("missing editor"))?;
      IDENTIFIER.check(id)?;
    }

    Ok(())
  }

  fn read(&self, text: &str, context: &mut ()) -> io::Result<Configuration> {
    SCHEMA.read(text, context)
  }

  fn write(&self, document: &Configuration, context: &mut ()) -> io::Result<String> {
    SCHEMA.write(document, context)
  }
}

impl Configuration {
  /// Only explicit exports enumerate installed software. Never turn catalogue
  /// metadata into a command or silently turn absence into a removal request.
  pub fn export_setup(
    mut self,
    monitors: MonitorIdentity,
    packages: Vec<Package>,
  ) -> io::Result<String> {
    (self.version == VERSION)
      .then_some(())
      .ok_or_else(|| invalid("take a new OS checkpoint before exporting setup"))?;
    let mut plan = match self.installation.take() {
      Some(previous) => previous,
      None => Plan::default(),
    };
    let layouts = displays::capture(&self.displays)?;
    plan.packages = packages;
    match layouts.as_slice() {
      [] => {}
      [_, ..] => plan.layouts = layouts,
    }

    let Ok(()) = monitors.project(&mut self);
    self.installation = Some(plan);
    Transfer(monitors).encode(&self)
  }
}
