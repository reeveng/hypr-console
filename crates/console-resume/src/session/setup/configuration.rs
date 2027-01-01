//! Versioned, portable OS settings. Local process records and launch commands
//! never enter this document. Only fields owned by a registered schema can
//! become assignments in the destination's defaults file.

use super::{DisplayServices, Profile};
use crate::{FileFailure, Unresumed};
use console_battery::{Levels, Thresholds};
use console_compositor::socket::Connection;
use console_core_atomic_writes::{Effect, Reader, Stored};
use console_core_never::Never;
use console_core_places::{Base, Locations};
use console_core_schema::{Assignments, Codec, Conversion, Identity, Refine, Schema};
use console_default_applications::{
  clock::CLOCK,
  engines::SEARCH,
  keyboard::{Automatic, AutomaticAction},
};
use console_defaults::{Preference, input::DESKTOP};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

pub const DEFAULT: &str = "default";
pub const FILE: &str = "os.json";
const VERSION: u32 = 1;

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, console_core_words::Words, Serialize, Deserialize,
)]
#[serde(try_from = "String", into = "String")]
#[schema(word)]
pub enum Backend {
  #[words(word = "hyprland")]
  Hyprland,
  #[words(word = "console")]
  Console,
}

impl TryFrom<String> for Backend {
  type Error = io::Error;
  fn try_from(word: String) -> io::Result<Self> {
    Self::SCHEMA
      .decode(&word)
      .map_err(|_| invalid("unknown compositor"))
  }
}

impl From<Backend> for String {
  fn from(backend: Backend) -> String {
    let Ok(word) = backend.word();
    word.to_owned()
  }
}

#[must_use]
pub fn directory<P: Locations>() -> impl Effect<Option<PathBuf>, Never, P> {
  |places: &mut P| {
    let Ok(configured) = places.variable("CONSOLE_RESUME_PATH");
    match configured {
      Some(path) => Ok(Some(PathBuf::from(path))),
      None => {
        let Ok(ours) = Base::Share.ours().run(places);
        Ok(ours.map(|path| path.join(crate::APPLICATION)))
      }
    }
  }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
  version: u32,
  pub compositor: Backend,
  preferences: Preferences,
  pub(super) displays: Vec<Profile>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
  desktop: Assignments,
  keyboard: Assignments,
  applications: Assignments,
  battery: Assignments,
}

fn invalid(message: &'static str) -> io::Error {
  io::Error::new(io::ErrorKind::InvalidData, message)
}

impl Configuration {
  pub fn from_defaults(
    compositor: Backend,
    profile: &console_defaults::Profile,
  ) -> io::Result<Self> {
    let preferences = Preferences::capture(profile)?;

    Ok(Self {
      version: VERSION,
      compositor,
      preferences,
      displays: Vec::new(),
    })
  }

  #[doc = "Keep layouts for hardware combinations the incoming document has never seen."]
  #[must_use]
  pub fn with_local_displays<F: Reader>(mut self, at: &Path) -> impl Effect<Self, Unresumed, F> {
    move |files: &mut F| {
      let profiles = super::read(at, files)?;
      let known: BTreeSet<_> = self
        .displays
        .iter()
        .map(|profile| {
          let Ok(keys) = identities(profile);
          keys
        })
        .collect();
      let mut local = Vec::new();

      for profile in profiles {
        let Ok(keys) = identities(&profile);

        match known.contains(&keys) {
          true => {}
          false => local.push(profile),
        }
      }

      local.append(&mut self.displays);
      self.displays = local;

      Ok(self)
    }
  }

  pub fn encoded(&self) -> io::Result<String> {
    SCHEMA.encode(self)
  }

  pub fn assignments(&self) -> io::Result<Assignments> {
    PREFERENCES
      .check(&self.preferences)
      .map_err(invalid_section)?;
    let Ok(sections) = self.preferences.sections();

    Ok(
      sections
        .into_iter()
        .flat_map(|section| section.clone())
        .collect(),
    )
  }
}

impl Preferences {
  fn sections(&self) -> Result<[&Assignments; 4], Never> {
    Ok([
      &self.desktop,
      &self.keyboard,
      &self.applications,
      &self.battery,
    ])
  }

  fn capture(profile: &console_defaults::Profile) -> io::Result<Self> {
    let mut result = Self::default();
    result.capture_desktop(profile)?;
    preference(&mut result.applications, &CLOCK, profile)?;
    preference(&mut result.applications, &SEARCH, profile)?;
    result.capture_keyboard(profile)?;
    result.battery = battery(profile)?;

    Ok(result)
  }

  fn capture_desktop(&mut self, profile: &console_defaults::Profile) -> io::Result<()> {
    let Ok(fields) = DESKTOP.describe();

    for field in fields {
      let Ok(definition) = field.describe();
      let Ok(value) = field.current(profile);
      let text = field
        .encode(&value)
        .map_err(|_| invalid("invalid desktop preference"))?;
      self.desktop.insert(definition.key.to_owned(), text);
    }

    Ok(())
  }

  fn capture_keyboard(&mut self, profile: &console_defaults::Profile) -> io::Result<()> {
    preference(
      &mut self.keyboard,
      &console_input_alphabets::LAYOUT,
      profile,
    )?;

    let Ok(alphabets) = console_input_alphabets::preference();
    preference(&mut self.keyboard, &alphabets, profile)?;

    for action in AutomaticAction::EVERY {
      let Ok(toggle) = action.schema();
      let Ok(setting) = toggle.preference(Automatic::On);
      preference(&mut self.keyboard, &setting, profile)?;
    }
    Ok(())
  }
}

fn preference<S: Codec<Encoded = str>>(
  section: &mut Assignments,
  setting: &Preference<S>,
  profile: &console_defaults::Profile,
) -> io::Result<()>
where
  S::Value: Clone,
  S::Error: std::fmt::Debug,
{
  let Ok(value) = setting.resolve(profile);
  let text = setting
    .schema
    .encode(&value)
    .map_err(|_| invalid("invalid preference"))?;
  section.insert(setting.key.to_owned(), text);
  Ok(())
}

fn battery(profile: &console_defaults::Profile) -> io::Result<Assignments> {
  let mut values = String::new();
  for step in console_battery::EVERY {
    let Ok(key) = step.key();
    let Ok(value) = profile.value(key);
    match value {
      Some(text) => values.push_str(&format!("{key}={text}\n")),
      None => {}
    }
  }
  let Ok(levels) = Levels::read(&values);
  let text = Thresholds
    .encode(&levels)
    .map_err(|_| invalid("invalid battery thresholds"))?;
  let Ok(fields) = console_defaults::read(&text);
  Ok(fields.into_iter().collect())
}

pub struct OperatingSystem;
pub const SCHEMA: OperatingSystem = OperatingSystem;

impl Schema for OperatingSystem {
  type Value = Configuration;
  type Encoded = str;
  type Description = &'static [&'static str];
  type Requirements = ();
  type Error = io::Error;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(&["compositor", "preferences", "displays"])
  }

  fn check(&self, value: &Configuration) -> io::Result<()> {
    Backend::SCHEMA
      .check(&value.compositor)
      .map_err(|_| invalid("unknown compositor"))?;
    match value.version {
      VERSION => {}
      _ => return Err(invalid("unsupported OS configuration version")),
    }
    PREFERENCES
      .check(&value.preferences)
      .map_err(invalid_section)?;
    DISPLAYS.check(&value.displays).map_err(invalid_section)
  }

  fn read(&self, text: &str, _: &mut ()) -> io::Result<Configuration> {
    bounded(text)?;
    serde_json::from_str(text).map_err(io::Error::other)
  }

  fn write(&self, value: &Configuration, _: &mut ()) -> io::Result<String> {
    let text = serde_json::to_string(value).map_err(io::Error::other)?;
    bounded(&text)?;
    Ok(text)
  }
}

fn bounded(text: &str) -> io::Result<()> {
  let bytes = u32::try_from(text.len()).map_err(|_| io::ErrorKind::FileTooLarge)?;
  match bytes.cmp(&console_core_atomic_writes::MAX_TEXT_BYTES) {
    std::cmp::Ordering::Greater => Err(io::Error::from(io::ErrorKind::FileTooLarge)),
    std::cmp::Ordering::Equal | std::cmp::Ordering::Less => Ok(()),
  }
}

const PREFERENCES: Refine<Identity<Preferences>, io::Error> = Refine {
  schema: Identity::SCHEMA,
  rule: check_preferences,
};

const DISPLAYS: Refine<Identity<Vec<Profile>>, io::Error> = Refine {
  schema: Identity::SCHEMA,
  rule: |profiles| check_displays(profiles),
};

fn invalid_section(error: Conversion<Never, io::Error>) -> io::Error {
  let Conversion::Rule(fault) = error;
  fault
}

fn check_preferences(value: &Preferences) -> io::Result<()> {
  let Ok(sections) = value.sections();
  let mut text = String::new();

  for (name, setting) in sections.into_iter().flatten() {
    match (
      name.contains(['\n', '\r', '=', '\0']),
      setting.contains(['\n', '\r', '\0']),
    ) {
      (false, false) => text.push_str(&format!("{name}={setting}\n")),
      _ => return Err(invalid("invalid assignment")),
    }
  }
  let Ok(profile) = console_defaults::Profile::from_text(&text);
  let canonical = Preferences::capture(&profile)?;
  match &canonical == value {
    true => Ok(()),
    false => Err(invalid("unknown, missing or invalid preference")),
  }
}

fn identities(profile: &Profile) -> Result<Vec<&super::Display>, Never> {
  Ok(
    profile
      .screens
      .iter()
      .map(|screen| &screen.display)
      .collect(),
  )
}

fn check_displays(profiles: &[Profile]) -> io::Result<()> {
  let mut topologies = BTreeSet::new();
  for profile in profiles {
    let mut panels = BTreeSet::new();
    let mut sources = BTreeSet::new();
    for screen in profile.screens.iter() {
      let geometry = &screen.geometry;
      let scale = f64::from(geometry.scale);
      let refresh = f64::from(geometry.refresh);
      match (
        scale.is_finite(),
        scale > 0.0,
        refresh.is_finite(),
        refresh > 0.0,
        geometry.mode,
        geometry.transform,
      ) {
        (true, true, true, true, (1.., 1..), 0..=7) => {}
        _ => return Err(invalid("invalid display geometry")),
      }
      match geometry.mirror {
        None => {
          sources.insert(&screen.display);
        }
        Some(_) => {}
      }
      panels.insert(&screen.display);
    }
    let ordered = panels
      .iter()
      .copied()
      .eq(profile.screens.iter().map(|screen| &screen.display));
    let valid_mirrors = profile
      .screens
      .iter()
      .flat_map(|screen| screen.geometry.mirror.as_ref())
      .all(|source| sources.contains(source));
    let targets = profile
      .workspaces
      .values()
      .all(|target| panels.contains(target));
    match (
      panels.is_empty(),
      ordered,
      valid_mirrors,
      targets,
      topologies.insert(panels),
    ) {
      (false, true, true, true, true) => {}
      _ => {
        return Err(invalid(
          "invalid display topology, mirror or workspace target",
        ));
      }
    }
  }
  Ok(())
}

#[must_use]
pub fn load<F: Reader>(file: &Path) -> impl Effect<Option<Configuration>, io::Error, F> {
  move |files: &mut F| {
    let Ok(stored) = console_core_atomic_writes::read(file).run(files);
    match stored {
      Stored::Absent => Ok(None),
      Stored::Failed(message) => Err(io::Error::other(message)),
      Stored::Text(text) => SCHEMA.decode(&text).map(Some),
    }
  }
}

pub(super) fn read(
  at: &Path,
  files: &mut impl Reader,
) -> Result<Option<Configuration>, Unresumed> {
  let file = at.join(FILE);
  load(&file)
    .run(files)
    .map_err(|fault| Unresumed::File(FileFailure::Read(file, fault.to_string())))
}

pub(super) fn publish(
  at: &Path,
  displays: Vec<Profile>,
  services: &mut impl DisplayServices,
) -> Result<(), Unresumed> {
  let file = at.join(FILE);
  let Ok(native) = services.compositor().native_control();
  let backend = match native {
    Some(_) => Backend::Console,
    None => Backend::Hyprland,
  };

  let Ok(directory) = Base::Configuration
    .ours()
    .run(services.compositor().locations());
  let defaults = match directory {
    Some(folder) => DESKTOP
      .snapshot(&folder)
      .run(services.files())
      .map_err(|fault| Unresumed::File(FileFailure::Read(fault.at, fault.fault)))?,
    None => {
      return Err(Unresumed::File(FileFailure::Read(
        file,
        "missing settings directory".to_owned(),
      )));
    }
  };
  let fault =
    |error: io::Error| Unresumed::File(FileFailure::Read(file.clone(), error.to_string()));
  let mut current = Configuration::from_defaults(backend, &defaults).map_err(fault)?;
  current.displays = displays;
  let text = SCHEMA.encode(&current).map_err(fault)?;
  let Ok(stored) = console_core_atomic_writes::read(&file).run(services.files());

  match stored {
    Stored::Text(previous) if text == previous => Ok(()),
    Stored::Failed(message) => Err(Unresumed::File(FileFailure::Read(file, message))),
    Stored::Text(_) | Stored::Absent => {
      console_core_atomic_writes::whole_with_folders(&file, text.as_bytes())
        .run(services.files())
        .map_err(|error| Unresumed::File(FileFailure::Unwritten(error)))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn the_os_schema_round_trips_only_registered_preferences() -> io::Result<()> {
    let Ok(profile) = console_defaults::Profile::from_text("clock=12\ncommand=private\n");
    for backend in [Backend::Console, Backend::Hyprland] {
      let value = Configuration::from_defaults(backend, &profile)?;
      let text = SCHEMA.encode(&value)?;
      assert!(!text.contains("private"));
      let decoded = SCHEMA.decode(&text)?;
      assert_eq!(decoded, value);
      let fields = decoded.assignments()?;
      assert_eq!(fields.get("clock").map(String::as_str), Some("12"));
    }
    Ok(())
  }

  #[test]
  fn imports_reject_unknown_fields_versions_layout_errors_and_injected_defaults() -> io::Result<()>
  {
    let settings =
      Configuration::from_defaults(Backend::Console, &console_defaults::Profile::default())?;
    let text = settings.encoded()?;
    for (before, after) in [
      (r#""version":1"#, r#""version":2"#),
      (r#""console""#, r#""other""#),
      (r#""desktop":{"#, r#""desktop":{"exec":"bad","#),
      (
        r#""applications":{"#,
        r#""applications":{"x":"ok\nexec=bad","#,
      ),
      (
        r#""displays":[]"#,
        r#""displays":[{"screens":[],"workspaces":{}}]"#,
      ),
      (r#""displays":[]"#, r#""displays":[],"clients":[]"#),
    ] {
      assert!(
        matches!(SCHEMA.decode(&text.replace(before, after)), Err(_refusal)),
        "{after}"
      );
    }
    let display = json!({"make":"sample","model":"panel","serial":"001","connector":null});
    let screen = json!({
      "display":display, "active":"1", "focused":true,
      "geometry":{"mode":[1920,1080],"refresh":60,"position":[0,0],"scale":1,"transform":0,"mirror":null}
    });
    let profile = json!({"screens":[screen],"workspaces":{"1":display}});
    let mut valid = settings;
    valid.displays = serde_json::from_value(json!([profile]))?;
    let encoded = SCHEMA.encode(&valid)?;
    let decoded = SCHEMA.decode(&encoded)?;
    assert_eq!(decoded, valid);
    valid.displays = serde_json::from_value(json!([profile, profile]))?;
    assert!(matches!(SCHEMA.encode(&valid), Err(_duplicate)));
    let broken = encoded.replace(r#""mirror":null"#, &format!(r#""mirror":{display}"#));
    assert!(matches!(SCHEMA.decode(&broken), Err(_self_mirror)));
    Ok(())
  }
}
