//! Versioned, portable OS settings. Local process records and launch commands
//! never enter this document. Only fields owned by a registered schema can
//! become assignments in the destination's defaults file.

use super::{DisplayServices, Profile};
use crate::{FileFailure, Unresumed};
use console_compositor::socket::Connection;
use console_core_battery::{Levels, Thresholds};
use console_core_never::Never;
use console_core_schema::{Assignments, Codec, Conversion, Identity, Refine, Schema};
use console_device_default_applications::{
  clock::CLOCK,
  editors::Kind,
  engines::SEARCH,
  keyboard::{Automatic, AutomaticAction},
};
use console_device_locations::{Base, Locations};
use console_device_lock_configuration::{METHOD, idle};
use console_device_preferences::setup::Answers;
use console_device_preferences::{Preference, brightness, haptics, input::DESKTOP};
use console_device_reading_preferences::{ColorRole, FACE, SIZE};
use console_device_status_bar_configuration::preferences as bar;
use console_input_dictation::languages::DICTATION;
use console_media_sound_effects::SoundEffects;
use console_operating_system_atomic_writes::{Effect, Reader, Stored};
use console_program_response_times::measuring::MEASURING;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

pub const DEFAULT: &str = "default";
pub const FILE: &str = "os.json";
const VERSION: u32 = 4;

pub use console_session_contract::Backend;

mod answers;
mod appearance;
mod applications;
pub mod installation;
pub mod personalization;

mod backend {
  use super::Backend;
  use console_core_schema::Codec;
  use serde::{Deserialize, Deserializer, Serializer};

  pub fn serialize<S: Serializer>(backend: &Backend, serializer: S) -> Result<S::Ok, S::Error> {
    let Ok(word) = backend.word();
    serializer.serialize_str(word)
  }

  pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Backend, D::Error> {
    let word = String::deserialize(deserializer)?;
    Backend::SCHEMA
      .decode(&word)
      .map_err(|_| serde::de::Error::custom("unknown compositor"))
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
  #[serde(with = "backend")]
  pub compositor: Backend,
  preferences: Preferences,
  #[serde(default, with = "answers", skip_serializing_if = "Answers::is_empty")]
  setup: Answers,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  status_bar: Option<bar::Preferences>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  night_light: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub theme: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  calculator: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  shortcuts: Option<console_input_actions::portable::Assignments>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub wallpaper: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub installation: Option<installation::Plan>,
  pub(super) displays: Vec<Profile>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
  desktop: Assignments,
  keyboard: Assignments,
  applications: Assignments,
  battery: Assignments,
  #[serde(default, skip_serializing_if = "Assignments::is_empty")]
  books: Assignments,
  #[serde(default, skip_serializing_if = "Assignments::is_empty")]
  idle: Assignments,
  #[serde(default, skip_serializing_if = "Assignments::is_empty")]
  device: Assignments,
}

fn invalid(message: &'static str) -> io::Error {
  io::Error::new(io::ErrorKind::InvalidData, message)
}

impl Configuration {
  pub fn from_defaults(
    compositor: Backend,
    profile: &console_device_preferences::Profile,
  ) -> io::Result<Self> {
    let preferences = Preferences::capture(profile, VERSION)?;

    Ok(Self {
      version: VERSION,
      compositor,
      preferences,
      setup: Answers::new(),
      status_bar: None,
      night_light: None,
      theme: None,
      calculator: None,
      shortcuts: None,
      wallpaper: None,
      installation: None,
      displays: Vec::new(),
    })
  }

  #[doc = "Keep layouts for hardware combinations the incoming document has never seen."]
  #[must_use]
  pub fn with_local_displays<F: Reader>(mut self, at: &Path) -> impl Effect<Self, Unresumed, F> {
    move |files: &mut F| {
      let profiles = super::read(at, files)?;
      let mut known: BTreeMap<_, _> = self
        .displays
        .iter_mut()
        .map(|profile| {
          let Ok(keys) = identities(profile);
          (keys, profile)
        })
        .collect();
      let mut local = Vec::new();

      for profile in profiles {
        let Ok(keys) = identities(&profile);

        match known.remove(&keys) {
          None => local.push(profile),
          Some(incoming) if self.installation.is_some() && incoming.workspaces.is_empty() => {
            incoming.workspaces = profile.workspaces;

            for (target, screen) in incoming.screens.0.iter_mut().zip(profile.screens.0) {
              target.active = screen.active;
            }
          }
          Some(_) => {}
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

  /// In version 4 a missing power override inherits the general timer.
  /// Earlier backups have no authority over the destination's overrides.
  pub fn inherited_timers(&self) -> Result<Vec<&'static str>, Never> {
    let mut keys = Vec::new();
    if self.version == VERSION {
      let Ok(timers) = power_timers();
      for timer in timers {
        if !self.preferences.idle.contains_key(timer.key) {
          keys.push(timer.key);
        }
      }
    }
    Ok(keys)
  }

  pub fn assignments(&self) -> io::Result<Assignments> {
    check_preferences(&self.preferences, self.version)?;
    let Ok(sections) = self.preferences.sections();

    Ok(
      sections
        .into_iter()
        .flat_map(|section| section.clone())
        .collect(),
    )
  }
}

fn power_timers() -> Result<impl Iterator<Item = Preference<idle::DelaySchema>>, Never> {
  Ok(idle::Action::VARIANTS.iter().flat_map(|action| {
    [idle::Profile::OnBattery, idle::Profile::PluggedIn].map(|power| {
      let Ok(timer) = action.preference(power);
      timer
    })
  }))
}

impl Preferences {
  fn sections(&self) -> Result<[&Assignments; 7], Never> {
    Ok([
      &self.desktop,
      &self.keyboard,
      &self.applications,
      &self.battery,
      &self.books,
      &self.idle,
      &self.device,
    ])
  }

  fn capture(profile: &console_device_preferences::Profile, version: u32) -> io::Result<Self> {
    let mut result = Self::default();
    result.capture_desktop(profile)?;
    preference(&mut result.applications, &CLOCK, profile)?;
    preference(&mut result.applications, &SEARCH, profile)?;
    result.capture_keyboard(profile)?;
    result.battery = battery(profile)?;

    // Validate each version against its own keys. Adding fallbacks to an
    // older document would overwrite newer choices on the destination.
    match version {
      1 => return Ok(result),
      2 => {}
      3 | VERSION => result.capture_device(profile)?,
      _ => return Err(invalid("unsupported OS configuration version")),
    }

    result.capture_applications(profile)?;
    preference(&mut result.keyboard, &DICTATION, profile)?;
    result.capture_books(profile)?;
    result.capture_idle(profile)?;
    if version == VERSION {
      result.capture_overrides(profile)?;
    }
    Ok(result)
  }

  fn capture_overrides(
    &mut self,
    profile: &console_device_preferences::Profile,
  ) -> io::Result<()> {
    let Ok(timers) = power_timers();
    for timer in timers {
      let Ok(stored) = profile.value(timer.key);
      let Some(text) = stored else { continue };
      let canonical = timer
        .schema
        .translate(text, &timer.schema)
        .map_err(|_| invalid("invalid idle override"))?;
      self.idle.insert(timer.key.to_owned(), canonical);
    }
    Ok(())
  }

  fn capture_applications(
    &mut self,
    profile: &console_device_preferences::Profile,
  ) -> io::Result<()> {
    for kind in [Kind::Pictures, Kind::WebPages, Kind::Text] {
      let Ok(editor) = kind.preference();
      preference(&mut self.applications, &editor, profile)?;
    }

    let Ok(sound) = SoundEffects::preference();
    preference(&mut self.applications, &sound, profile)?;
    preference(&mut self.applications, &MEASURING, profile)
  }

  fn capture_books(&mut self, profile: &console_device_preferences::Profile) -> io::Result<()> {
    for role in ColorRole::VARIANTS {
      let Ok(color) = role.preference();
      preference(&mut self.books, &color, profile)?;
    }

    preference(&mut self.books, &FACE, profile)?;
    preference(&mut self.books, &SIZE, profile)
  }

  fn capture_idle(&mut self, profile: &console_device_preferences::Profile) -> io::Result<()> {
    for action in idle::Action::VARIANTS {
      let Ok(timer) = action.preference(idle::Profile::General);
      preference(&mut self.idle, &timer, profile)?;
    }

    preference(&mut self.idle, &idle::SUSPEND_LOCK, profile)?;
    preference(&mut self.idle, &METHOD, profile)
  }

  fn capture_device(&mut self, profile: &console_device_preferences::Profile) -> io::Result<()> {
    for field in [brightness::MINIMUM, brightness::MAXIMUM, brightness::STEP] {
      preference(&mut self.device, &field, profile)?;
    }

    preference(&mut self.device, &brightness::FOLLOW, profile)?;

    for field in [haptics::ROUTER, haptics::GAME] {
      preference(&mut self.device, &field, profile)?;
    }

    preference(
      &mut self.device,
      &console_night_light_client::SCHEDULE,
      profile,
    )
  }

  fn capture_desktop(&mut self, profile: &console_device_preferences::Profile) -> io::Result<()> {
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

  fn capture_keyboard(
    &mut self,
    profile: &console_device_preferences::Profile,
  ) -> io::Result<()> {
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
  profile: &console_device_preferences::Profile,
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

fn battery(profile: &console_device_preferences::Profile) -> io::Result<Assignments> {
  let mut values = String::new();
  for step in console_core_battery::EVERY {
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
  let Ok(fields) = console_device_preferences::read(&text);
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
    Ok(&[
      "compositor",
      "preferences",
      "setup",
      "status_bar",
      "night_light",
      "theme",
      "calculator",
      "shortcuts",
      "wallpaper",
      "installation",
      "displays",
    ])
  }

  fn check(&self, value: &Configuration) -> io::Result<()> {
    Backend::SCHEMA
      .check(&value.compositor)
      .map_err(|_| invalid("unknown compositor"))?;
    check_preferences(&value.preferences, value.version)?;
    value.check_appearance()?;
    let _record = value.check_applications()?;

    match (value.version, &value.installation) {
      (_, None) => {}
      (VERSION, Some(plan)) => installation::PLAN.check(plan).map_err(invalid_section)?,
      (_, Some(_)) => return Err(invalid("unexpected installation plan in an older backup")),
    }
    match (value.version, value.setup.is_empty()) {
      (1, false) => return Err(invalid("unexpected setup answers in version 1")),
      _ => console_device_preferences::setup::Saved.check(&value.setup)?,
    }
    DISPLAYS.check(&value.displays).map_err(invalid_section)
  }

  fn read(&self, text: &str, _: &mut ()) -> io::Result<Configuration> {
    bounded(text)?;
    serde_json::from_str(text).map_err(|_| invalid("malformed OS configuration"))
  }

  fn write(&self, value: &Configuration, _: &mut ()) -> io::Result<String> {
    let text = serde_json::to_string(value).map_err(io::Error::other)?;
    bounded(&text)?;
    Ok(text)
  }
}

fn bounded(text: &str) -> io::Result<()> {
  let bytes = u32::try_from(text.len()).map_err(|_| io::ErrorKind::FileTooLarge)?;
  match bytes.cmp(&console_operating_system_atomic_writes::MAX_TEXT_BYTES) {
    std::cmp::Ordering::Greater => Err(io::Error::from(io::ErrorKind::FileTooLarge)),
    std::cmp::Ordering::Equal | std::cmp::Ordering::Less => Ok(()),
  }
}

const DISPLAYS: Refine<Identity<Vec<Profile>>, io::Error> = Refine {
  schema: Identity::SCHEMA,
  rule: |profiles| check_displays(profiles),
};

fn invalid_section(error: Conversion<Never, io::Error>) -> io::Error {
  let Conversion::Rule(fault) = error;
  fault
}

fn check_preferences(value: &Preferences, version: u32) -> io::Result<()> {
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
  let Ok(profile) = console_device_preferences::Profile::from_text(&text);
  let canonical = Preferences::capture(&profile, version)?;
  match &canonical == value {
    true => Ok(()),
    false => Err(invalid("unknown, missing or invalid preference")),
  }
}

fn identities(profile: &Profile) -> Result<Vec<super::Display>, Never> {
  Ok(
    profile
      .screens
      .iter()
      .map(|screen| screen.display.clone())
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
    let Ok(stored) = console_operating_system_atomic_writes::read(file).run(files);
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
  let folder = directory.ok_or_else(|| {
    Unresumed::File(FileFailure::Read(
      file.clone(),
      "missing settings directory".to_owned(),
    ))
  })?;
  let unread = |fault: console_device_preferences::Unread| {
    Unresumed::File(FileFailure::Read(fault.at, fault.fault))
  };
  let defaults = DESKTOP
    .snapshot(&folder)
    .run(services.files())
    .map_err(unread)?;
  let fault =
    |error: io::Error| Unresumed::File(FileFailure::Read(file.clone(), error.to_string()));
  let mut current = Configuration::from_defaults(backend, &defaults).map_err(fault)?;
  let Ok(home) = console_device_locations::home().run(services.compositor().locations());
  current
    .capture_appearance(&folder, home.as_deref(), services.files())
    .map_err(fault)?;
  current
    .capture_applications(&folder, home.as_deref(), services.files())
    .map_err(fault)?;
  current.setup = answers::load(home.as_deref(), services.files()).map_err(fault)?;
  current.displays = displays;
  let Ok(stored) = console_operating_system_atomic_writes::read(&file).run(services.files());
  current.installation = match &stored {
    Stored::Text(previous) => {
      let prior = SCHEMA.decode(previous).map_err(fault)?;
      prior.installation
    }
    Stored::Absent | Stored::Failed(_) => None,
  };
  let text = SCHEMA.encode(&current).map_err(fault)?;

  match stored {
    Stored::Text(previous) if text == previous => Ok(()),
    Stored::Failed(message) => Err(Unresumed::File(FileFailure::Read(file, message))),
    Stored::Text(_) | Stored::Absent => {
      console_operating_system_atomic_writes::whole_with_folders(&file, text.as_bytes())
        .run(services.files())
        .map_err(|error| Unresumed::File(FileFailure::Unwritten(error)))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  const FACTORY: &str =
    include_str!("../../../../../files/home/@user@/.config/console/factory-defaults");

  #[test]
  fn imports_require_complete_canonical_preferences_in_their_own_sections() -> io::Result<()> {
    let Ok(profile) = console_device_preferences::Profile::from_text(FACTORY);
    let document = Configuration::from_defaults(Backend::Console, &profile)?;
    let encoded = document.encoded()?;

    for (key, bad) in [
      ("picture-editor", "/opt/paint.desktop"),
      ("text-editor", "writer.desktop\ncommand=run"),
      ("web-page-editor", "browser"),
      ("measuring", "yes"),
      ("dictation", "unknown"),
      ("sound-effects", "1"),
      ("books-background", "NaN 0 0"),
      ("books-text", "0 0"),
      ("books-typeface", "other"),
      ("books-text-size", "999"),
      ("screen-dim-idle-delay", "0"),
      ("screen-blank-idle-delay", "1m"),
      ("system-suspend-idle-delay", "4294968"),
      ("lock-screen-idle-delay", "-1"),
      ("lock-screen-on-suspend", "no"),
      ("lock-screen-method", "none"),
      ("controller-router-haptics", "enabled"),
      ("controller-game-haptics", "true"),
      ("brightness-minimum", "-1"),
      ("brightness-maximum", "1001"),
      ("brightness-step", "0"),
      ("follow-light", "maybe"),
      ("night-light-schedule", "3000 6500 120 30 3 19:30 07:00"),
    ] {
      let Ok(value) = profile.value(key);
      let original = value.ok_or_else(|| invalid("missing factory preference"))?;
      let from = serde_json::to_string(original)?;
      let to = serde_json::to_string(bad)?;
      let changed = encoded.replace(&format!(r#""{key}":{from}"#), &format!(r#""{key}":{to}"#));
      assert!(matches!(SCHEMA.decode(&changed), Err(_invalid)), "{key}");
    }

    let mut broken = document;
    let removed = broken.preferences.books.remove("books-text-size");
    assert!(matches!(broken.encoded(), Err(_missing)));
    let size = removed.ok_or_else(|| invalid("expected size"))?;
    broken
      .preferences
      .desktop
      .insert("books-text-size".to_owned(), size);
    assert!(matches!(broken.encoded(), Err(_misplaced)));
    Ok(())
  }

  #[test]
  fn all_factory_preferences_and_setup_answers_round_trip_separately() -> io::Result<()> {
    use console_device_preferences::setup::{Defaults, SHIPPED};
    let Ok(expected) = console_device_preferences::read(FACTORY);
    let Ok(profile) = console_device_preferences::Profile::from_text(FACTORY);
    let mut document = Configuration::from_defaults(Backend::Console, &profile)?;
    document.setup = Defaults.decode(SHIPPED)?;
    let text = SCHEMA.encode(&document)?;
    let restored = SCHEMA.decode(&text)?;
    assert_eq!(restored, document);
    let assignments = restored.assignments()?;
    assert_eq!(assignments.len(), expected.len());
    assert_eq!(assignments, expected.into_iter().collect());
    assert_eq!(restored.setup.len(), 16);
    Ok(())
  }

  #[test]
  fn older_backups_keep_their_own_assignments_and_setup_policy() -> io::Result<()> {
    use console_device_preferences::setup::Item;
    let Ok(profile) = console_device_preferences::Profile::from_text(FACTORY);

    for (version, count) in [(1, 14), (2, 30)] {
      let mut document = Configuration::from_defaults(Backend::Console, &profile)?;
      document.version = version;
      document.preferences = Preferences::capture(&profile, version)?;
      let text = document.encoded()?;
      let decoded = SCHEMA.decode(&text)?;
      let fields = decoded.assignments()?;
      assert_eq!(fields.len(), count);
      assert!(!fields.contains_key(brightness::MINIMUM.key));
      document.setup.insert(Item::Login, true);

      match version {
        1 => {
          assert!(!fields.contains_key(SIZE.key));
          assert!(document.encoded().is_err());
        }
        _ => {
          assert_eq!(fields.get(SIZE.key).map(String::as_str), Some("22"));
          let text = document.encoded()?;
          assert_eq!(SCHEMA.decode(&text)?, document);
        }
      }
    }

    Ok(())
  }

  #[test]
  fn bad_setup_answers_cannot_be_staged() -> io::Result<()> {
    let document = Configuration::from_defaults(
      Backend::Console,
      &console_device_preferences::Profile::default(),
    )?;
    let text = document.encoded()?;

    for invalid in [
      r#"{"host":true}"#,
      r#"{"login":1}"#,
      r#"{"gtk":"no"}"#,
      "null",
      "[]",
    ] {
      let body = text.replacen('{', &format!(r#"{{"setup":{invalid},"#), 1);
      assert!(SCHEMA.decode(&body).is_err(), "{invalid}");
    }

    Ok(())
  }

  #[test]
  fn the_os_schema_round_trips_only_registered_preferences() -> io::Result<()> {
    let Ok(profile) =
      console_device_preferences::Profile::from_text("clock=12\ncommand=private\n");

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
    let settings = Configuration::from_defaults(
      Backend::Console,
      &console_device_preferences::Profile::default(),
    )?;
    let text = settings.encoded()?;
    for (before, after) in [
      (r#""version":4"#, r#""version":5"#),
      (r#""version":4"#, r#""version":2"#),
      (r#""version":4"#, r#""version":1"#),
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
