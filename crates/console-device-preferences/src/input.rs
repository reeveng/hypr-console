//! The desktop part of the Console defaults schema. Each field identifies its
//! editor, storage key, and the old single-value file with the same name.
//! A valid value in defaults supersedes that file without modifying it.

mod migration;
mod structure;

use console_operating_system_atomic_writes::{Effect, Reader};
use console_core_never::Never;
use console_core_schema::{Codec, Identity, Integer, RecordError, Schema, Struct, Unknown};
use console_core_words::Words;
pub use migration::Migration;
use std::path::Path;

use crate::{FACTORY, LocalDefaults, NAMED, Profile, Setting, Unread, profile};
pub use console_program_contract::services::desktop::ViewerDelay;

pub const CAPS_LOCK: &str = "caps-lock";
pub const WINDOW_PLACEMENT: &str = "new-window-workspace";
pub const SPEED: &str = "pointer-speed";
pub const ACCELERATION: &str = "pointer-acceleration";
pub const LAYOUT: &str = "keyboard-layout";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speed(i32);

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidSpeed;

impl Speed {
  pub fn parse(value: &str) -> Result<Self, InvalidSpeed> {
    Self::BOUNDS
      .decode(value)
      .map(Self)
      .map_err(|_| InvalidSpeed)
  }

  const BOUNDS: Integer = Integer(Self::MIN..=Self::MAX);
  pub const NEUTRAL: Self = Self(0);
  pub const MIN: i32 = -100;
  pub const MAX: i32 = 100;

  pub fn new(speed: i32) -> Result<Self, InvalidSpeed> {
    Self::BOUNDS.check(&speed).map_err(|_| InvalidSpeed)?;
    Ok(Self(speed))
  }

  pub fn percent(self) -> Result<i32, Never> {
    Ok(self.0)
  }

  pub fn sensitivity(self) -> Result<f64, Never> {
    Ok(f64::from(self.0) / 100.0)
  }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Words)]
#[schema(value)]
pub enum Acceleration {
  #[default]
  #[words(value = "", label = "Device default")]
  Default,
  #[words(value = "adaptive", label = "Adaptive")]
  Adaptive,
  #[words(value = "flat", label = "Flat")]
  Flat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pointer {
  pub speed: Speed,
  pub acceleration: Acceleration,
}

impl Default for Pointer {
  fn default() -> Self {
    Self {
      speed: Speed::NEUTRAL,
      acceleration: Acceleration::Default,
    }
  }
}

impl Profile {
  pub fn pointer(&self) -> Result<Pointer, Never> {
    let Ok(raw) = self.value(SPEED);
    let Ok(acceleration) = self.value(ACCELERATION);
    let speed = match raw.map(Speed::parse) {
      Some(Ok(speed)) => speed,
      Some(Err(InvalidSpeed)) | None => Speed::NEUTRAL,
    };

    Ok(Pointer {
      speed,
      acceleration: match Acceleration::SCHEMA.decode_or(acceleration, Acceleration::Default) {
        Ok(mode) => mode,
        Err(Unknown::Encoding | Unknown::Value) => Acceleration::Default,
      },
    })
  }

  pub fn viewer_delay(&self) -> Result<ViewerDelay, Never> {
    let Ok(value) = self.value(ViewerDelay::FILE);

    match value {
      Some(text) => ViewerDelay::from_setting(text),
      None => Ok(ViewerDelay::default()),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapsLock {
  Default,
  Super,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
  Current,
  New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
  CapsLock,
  Placement,
  Speed,
  Acceleration,
  Delay,
}

#[derive(Clone, Copy)]
pub struct Definition {
  pub key: &'static str,
  pub group: &'static str,
  pub detail: &'static str,
  pub label: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
  CapsLock(CapsLock),
  Placement(Placement),
  Speed(Speed),
  Acceleration(Acceleration),
  Delay(ViewerDelay),
}

pub enum Editor {
  Toggle { enabled: Value, disabled: Value },
  Percentage { min: i32, max: i32 },
  Choices(Vec<Value>),
}

#[derive(Default)]
pub struct Layers<'a> {
  pub user: &'a str,
  pub legacy: Profile,
  pub factory: &'a str,
}

#[non_exhaustive]
pub struct ConfigurationSchema {
  pub record: &'static str,
  pub factory: &'static str,
  fields: &'static [Field],
}

pub const INPUT: ConfigurationSchema = ConfigurationSchema {
  record: NAMED,
  factory: FACTORY,
  fields: &[Field::Speed, Field::Acceleration, Field::Delay],
};

pub const DESKTOP: ConfigurationSchema = ConfigurationSchema {
  record: NAMED,
  factory: FACTORY,
  fields: &[
    Field::Placement,
    Field::CapsLock,
    Field::Speed,
    Field::Acceleration,
    Field::Delay,
  ],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidField(pub Field);

impl ConfigurationSchema {
  fn assignments(&self) -> Result<Struct<'static, Field>, Never> {
    Ok(Struct {
      fields: self.fields,
      key: |field| {
        let Ok(definition) = field.describe();
        Ok(definition.key)
      },
    })
  }
}

impl From<RecordError<'_, Field>> for InvalidField {
  fn from(error: RecordError<'_, Field>) -> Self {
    match error {
      RecordError::Duplicate(field) | RecordError::NonCanonical(field) => Self(*field),
      RecordError::Invalid(_, fault) => fault,
    }
  }
}

impl Schema for ConfigurationSchema {
  type Value = Profile;
  type Description = &'static [Field];
  type Encoded = str;
  type Requirements = ();
  type Error = InvalidField;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(self.fields)
  }

  fn check(&self, value: &Profile) -> Result<(), InvalidField> {
    let Ok(fields) = self.assignments();
    fields.check(&value.0).map_err(InvalidField::from)
  }

  fn read(&self, encoded: &str, _: &mut ()) -> Result<Profile, InvalidField> {
    let Ok(profile) = Profile::from_text(encoded);
    let Ok(fields) = self.assignments();
    fields
      .normalize(profile.0)
      .map(Profile)
      .map_err(InvalidField::from)
  }

  fn write(&self, value: &Profile, _: &mut ()) -> Result<String, InvalidField> {
    let mut text = String::new();

    for (key, entry) in &value.0 {
      text.push_str(&format!("{key}={entry}\n"));
    }

    Ok(text)
  }
}

impl Field {
  pub const COMPOSITOR: [Self; 4] = [
    Self::Speed,
    Self::Acceleration,
    Self::CapsLock,
    Self::Placement,
  ];
  pub const POINTER: [Self; 2] = [Self::Speed, Self::Acceleration];
}

impl Field {
  pub fn editor(self) -> Result<Editor, Never> {
    Ok(match self {
      Self::Placement => Editor::Toggle {
        enabled: Value::Placement(Placement::New),
        disabled: Value::Placement(Placement::Current),
      },
      Self::CapsLock => Editor::Toggle {
        enabled: Value::CapsLock(CapsLock::Super),
        disabled: Value::CapsLock(CapsLock::Default),
      },
      Self::Speed => Editor::Percentage {
        min: Speed::MIN,
        max: Speed::MAX,
      },
      Self::Acceleration => Editor::Choices(
        Acceleration::VARIANTS
          .iter()
          .copied()
          .map(Value::Acceleration)
          .collect(),
      ),
      Self::Delay => {
        Editor::Choices(ViewerDelay::OPTIONS.into_iter().map(Value::Delay).collect())
      }
    })
  }
}

impl Schema for Field {
  type Value = Value;
  type Description = Definition;
  type Encoded = str;
  type Requirements = ();
  type Error = InvalidField;

  fn describe(&self) -> Result<Definition, Never> {
    Ok(match self {
      Self::Placement => Definition {
        key: WINDOW_PLACEMENT,
        group: "Windows",
        detail: "",
        label: "Open new windows on a new workspace",
      },
      Self::CapsLock => Definition {
        key: CAPS_LOCK,
        group: "Keyboard",
        detail: "",
        label: "Use the Caps Lock key as Super",
      },
      Self::Speed => Definition {
        key: SPEED,
        group: "Mouse and touchpad",
        detail: "",
        label: "Pointer speed",
      },
      Self::Acceleration => Definition {
        key: ACCELERATION,
        group: "Mouse and touchpad",
        detail: "",
        label: "Pointer acceleration",
      },
      Self::Delay => Definition {
        key: ViewerDelay::FILE,
        group: "ConsoleOS VM",
        detail: "Wayland viewer",
        label: "Input delay",
      },
    })
  }

  fn check(&self, value: &Value) -> Result<(), InvalidField> {
    let Ok(field) = value.field();
    let Ok(valid) = Identity::<Field>::SCHEMA.when_equivalent(&field, self, || ());
    valid.ok_or(InvalidField(*self))
  }

  fn read(&self, raw: &str, _: &mut ()) -> Result<Value, InvalidField> {
    let text = raw.trim();
    let Ok(editor) = self.editor();

    match editor {
      Editor::Percentage { .. } => Speed::parse(text)
        .map(Value::Speed)
        .map_err(|InvalidSpeed| InvalidField(*self)),
      Editor::Toggle { enabled, disabled } => self.choice(text, [enabled, disabled]),
      Editor::Choices(options) => self.choice(text, options),
    }
  }

  fn write(&self, value: &Value, _: &mut ()) -> Result<String, InvalidField> {
    let Ok(encoded) = value.encode();
    Ok(encoded)
  }
}

impl Field {
  fn choice(
    self,
    text: &str,
    options: impl IntoIterator<Item = Value>,
  ) -> Result<Value, InvalidField> {
    options
      .into_iter()
      .find_map(|value| {
        let Ok(encoded) = value.encode();
        let Ok(found) =
          Identity::<&str>::SCHEMA.when_equivalent(&encoded.as_str(), &text, || value);
        found
      })
      .ok_or(InvalidField(self))
  }

  pub fn current(self, settings: &Profile) -> Result<Value, Never> {
    let Ok(chosen) = self.chosen(settings);

    match chosen {
      Some(value) => Ok(value),
      None => self.fallback(),
    }
  }

  fn fallback(self) -> Result<Value, Never> {
    Ok(match self {
      Self::Placement => Value::Placement(Placement::Current),
      Self::CapsLock => Value::CapsLock(CapsLock::Default),
      Self::Speed => Value::Speed(Speed::NEUTRAL),
      Self::Acceleration => Value::Acceleration(Acceleration::Default),
      Self::Delay => Value::Delay(ViewerDelay::default()),
    })
  }
}

impl Placement {
  fn text(self) -> Result<(&'static str, &'static str), Never> {
    Ok(match self {
      Self::New => ("new", "New workspace"),
      Self::Current => ("current", "Current workspace"),
    })
  }
}

impl CapsLock {
  fn text(self) -> Result<(&'static str, &'static str), Never> {
    Ok(match self {
      Self::Super => ("super", "Super"),
      Self::Default => ("default", "Caps Lock"),
    })
  }
}

impl Value {
  pub fn field(self) -> Result<Field, Never> {
    Ok(match self {
      Self::Placement(_) => Field::Placement,
      Self::CapsLock(_) => Field::CapsLock,
      Self::Speed(_) => Field::Speed,
      Self::Acceleration(_) => Field::Acceleration,
      Self::Delay(_) => Field::Delay,
    })
  }

  pub fn encode(self) -> Result<String, Never> {
    Ok(match self {
      Self::Placement(placement) => {
        let Ok((encoded, _)) = placement.text();
        encoded.to_owned()
      }
      Self::CapsLock(caps_lock) => {
        let Ok((encoded, _)) = caps_lock.text();
        encoded.to_owned()
      }
      Self::Speed(speed) => speed.0.to_string(),
      Self::Acceleration(profile) => {
        let Ok(name) = profile.value();
        name.to_owned()
      }
      Self::Delay(delay) => {
        let Ok(ms) = delay.milliseconds();
        ms.to_string()
      }
    })
  }

  pub fn label(self) -> Result<String, Never> {
    Ok(match self {
      Self::CapsLock(caps_lock) => {
        let Ok((_, label)) = caps_lock.text();
        label.to_owned()
      }
      Self::Placement(placement) => {
        let Ok((_, label)) = placement.text();
        label.to_owned()
      }
      Self::Speed(speed) => format!("{:+}%", speed.0),
      Self::Acceleration(profile) => {
        let Ok(label) = profile.label();
        label.to_owned()
      }
      Self::Delay(delay) => {
        let Ok(ms) = delay.milliseconds();
        format!("{ms} ms")
      }
    })
  }
}

impl ConfigurationSchema {
  #[must_use = "read the editable fields and preserve unrelated defaults"]
  pub fn load<Files: Reader>(&self, folder: &Path) -> impl Effect<Profile, Never, Files> {
    self.selected(folder, self.fields)
  }

  #[must_use = "only consult legacy files for fields used by this reader"]
  pub fn selected<Files: Reader>(
    &self,
    folder: &Path,
    fields: &[Field],
  ) -> impl Effect<Profile, Never, Files> {
    move |files: &mut Files| {
      let Ok(user) = profile::layer(&folder.join(NAMED), files);
      let Ok(factory) = profile::layer(&folder.join(FACTORY), files);
      Self::layered(folder, fields, &user, &factory, files, |fault| {
        console_core_logging::warn!("console-device-preferences: {fault}");
        Ok(())
      })
    }
  }

  #[doc = "A persisted snapshot must preserve the previous values on a failed read."]
  #[must_use]
  pub fn snapshot<Files: Reader>(
    &self,
    folder: &Path,
  ) -> impl Effect<Profile, crate::Unread, Files> {
    move |files: &mut Files| {
      let user = profile::text(&folder.join(NAMED), files)?;
      let factory = profile::text(&folder.join(FACTORY), files)?;
      Self::layered(folder, self.fields, &user, &factory, files, Err)
    }
  }

  fn layered<Failure>(
    folder: &Path,
    fields: &[Field],
    user: &str,
    factory: &str,
    files: &mut impl Reader,
    on_unread: impl Fn(Unread) -> Result<(), Failure>,
  ) -> Result<Profile, Failure> {
    let Ok(central) = Profile::from_text(user);
    let mut legacy = Profile::default();

    let inherited = fields.iter().flat_map(|field| {
      let Ok(chosen) = field.chosen(&central);
      chosen.is_none().then_some(field)
    });

    for field in inherited {
      let read = field.read_legacy(folder, &mut legacy, files);
      read.or_else(&on_unread)?;
    }

    let Ok(starting) = Profile::from_text(factory);
    let Ok(profile) = combined(central, &legacy, starting, fields);
    Ok(profile)
  }

  pub fn resolve(&self, layers: Layers<'_>) -> Result<Profile, Never> {
    let Ok(central) = Profile::from_text(layers.user);
    let Ok(starting) = Profile::from_text(layers.factory);

    combined(central, &layers.legacy, starting, self.fields)
  }

  #[must_use = "toggle against the latest saved choice under the defaults lock"]
  pub fn toggle_placement(
    &self,
    folder: &Path,
  ) -> impl Effect<(), std::io::Error, LocalDefaults> {
    move |_: &mut LocalDefaults| {
      crate::edit_file(&folder.join(NAMED), |text| {
        let Ok(profile) = Profile::from_text(text);
        let Ok(chosen) = Field::Placement.chosen(&profile);
        let current = match chosen {
          Some(value) => value,
          None => inherited_placement(folder)?,
        };
        let next = switched_placement(current)?;
        let Ok(value) = Value::Placement(next).encode();
        let Ok(updated) = crate::with_setting(
          text,
          Setting {
            key: WINDOW_PLACEMENT,
            value: &value,
          },
        );
        Ok(updated)
      })
    }
  }

  #[must_use = "persist only this validated override"]
  pub fn save(
    &self,
    folder: &Path,
    value: Value,
  ) -> impl Effect<(), std::io::Error, LocalDefaults> {
    move |defaults: &mut LocalDefaults| {
      let Ok(field) = value.field();
      let Ok(definition) = field.describe();
      let Ok(text) = value.encode();
      let setting = Setting {
        key: definition.key,
        value: &text,
      };
      crate::save_in(&folder.join(NAMED), setting).run(defaults)
    }
  }
}

impl Field {
  fn read_legacy(
    self,
    folder: &Path,
    legacy: &mut Profile,
    files: &mut impl Reader,
  ) -> Result<(), Unread> {
    let Ok(definition) = self.describe();
    let previous = self.legacy(folder, files).map_err(|fault| Unread {
      at: folder.join(definition.key),
      fault: fault.to_string(),
    })?;

    match previous {
      Some(value) => {
        let Ok(text) = value.encode();
        legacy.0.insert(definition.key.to_owned(), text);
      }
      None => {}
    }

    Ok(())
  }

  fn chosen(self, layer: &Profile) -> Result<Option<Value>, Never> {
    let Ok(definition) = self.describe();
    let Ok(raw) = layer.value(definition.key);

    match raw {
      Some(text) => match self.decode(text) {
        Ok(value) => Ok(Some(value)),
        Err(InvalidField(_)) => Ok(None),
      },
      None => Ok(None),
    }
  }
}

fn switched_placement(current: Value) -> std::io::Result<Placement> {
  match current {
    Value::Placement(Placement::New) => Ok(Placement::Current),
    Value::Placement(Placement::Current) => Ok(Placement::New),
    Value::CapsLock(_) | Value::Acceleration(_) | Value::Speed(_) | Value::Delay(_) => {
      Err(std::io::Error::from(std::io::ErrorKind::InvalidData))
    }
  }
}

fn inherited_placement(folder: &Path) -> std::io::Result<Value> {
  let mut files = console_operating_system_atomic_writes::LocalFiles;

  let previous = Field::Placement.legacy(folder, &mut files)?;

  match previous {
    Some(legacy) => Ok(legacy),
    None => {
      let factory =
        profile::text(&folder.join(FACTORY), &mut files).map_err(std::io::Error::other)?;
      let Ok(profile) = Profile::from_text(&factory);
      let Ok(current) = Field::Placement.current(&profile);
      Ok(current)
    }
  }
}

fn combined(
  mut central: Profile,
  legacy: &Profile,
  starting: Profile,
  fields: &[Field],
) -> Result<Profile, Never> {
  for field in fields {
    let Ok(definition) = field.describe();
    let Ok(chosen) = field.chosen(&central);
    let Ok(old) = field.chosen(legacy);
    let Ok(initial) = field.current(&starting);
    let Ok(value) = resolve(chosen, old, initial);
    let Ok(text) = value.encode();
    central.0.insert(definition.key.to_owned(), text);
  }

  central.inheriting(starting)
}

fn resolve<T>(central: Option<T>, legacy: Option<T>, initial: T) -> Result<T, Never> {
  Ok(match (central, legacy) {
    (Some(value), _) | (None, Some(value)) => value,
    (None, None) => initial,
  })
}

#[cfg(kani)]
mod proofs {
  use super::*;

  #[kani::proof]
  fn pointer_speed_is_bounded_and_personal_choices_win() {
    let saved: Option<i32> = kani::any();
    let legacy: Option<i32> = kani::any();
    let starting: Option<i32> = kani::any();
    let valid = |n| match Speed::new(n) {
      Ok(speed) => Some(speed),
      Err(InvalidSpeed) => None,
    };
    let Ok(initial) = resolve(starting.and_then(valid), None, Speed::NEUTRAL);
    let Ok(speed) = resolve(saved.and_then(valid), legacy.and_then(valid), initial);
    let Ok(percent) = speed.percent();
    assert!((-100..=100).contains(&percent));
    match (saved, legacy, starting) {
      (Some(n @ -100..=100), _, _) => assert_eq!(percent, n),
      (_, Some(n @ -100..=100), _) => assert_eq!(percent, n),
      (_, _, Some(n @ -100..=100)) => assert_eq!(percent, n),
      _ => assert_eq!(percent, 0),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::{LocalFiles, filesystem, read_text, whole};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, fresh};

  const SHIPPED: &str =
    include_str!("../../../files/home/@user@/.config/console/factory-defaults");

  #[test]
  fn acceleration_spelling_and_label_share_one_choice_table() {
    for mode in Acceleration::VARIANTS {
      let Ok(stored) = mode.value();
      let Ok(label) = mode.label();
      assert_eq!(Acceleration::SCHEMA.decode(stored), Ok(*mode));
      assert_eq!(Value::Acceleration(*mode).encode().as_deref(), Ok(stored));
      assert_eq!(Acceleration::from_label(label), Ok(Some(*mode)));
    }

    assert_eq!(Acceleration::Default.value(), Ok(""));
    assert_eq!(Acceleration::Default.label(), Ok("Device default"));
  }

  #[test]
  fn shipped_fields_are_unique_and_all_choices_round_trip() {
    let Ok(shipped) = Profile::from_text(SHIPPED);
    let Ok(entries) = crate::read(SHIPPED);
    assert_eq!(entries.len(), shipped.0.len());
    let mut keys = std::collections::BTreeSet::new();

    for field in DESKTOP.fields {
      let Ok(definition) = field.describe();
      assert!(keys.insert(definition.key));
      let Ok(decoded) = field.chosen(&shipped);
      assert!(
        decoded.is_some(),
        "invalid shipped value for {}",
        definition.key
      );
      let Ok(editor) = field.editor();
      let values = match editor {
        Editor::Toggle { enabled, disabled } => vec![enabled, disabled],
        Editor::Percentage { .. } => (Speed::MIN..=Speed::MAX)
          .map(|n| Value::Speed(Speed(n)))
          .collect(),
        Editor::Choices(options) => options,
      };

      for value in values {
        let Ok(raw) = value.encode();
        assert_eq!(field.decode(&raw), Ok(value));
        assert_eq!(value.field(), Ok(*field));
      }
    }
  }

  #[test]
  fn older_files_precede_factory_values_and_invalid_input_falls_back() {
    let Ok(legacy) =
      Profile::from_text("pointer-speed=-37\npointer-acceleration=\nconsoleos-input-delay-ms=8");
    let Ok(settings) = INPUT.resolve(Layers {
      user: "pointer-speed=101\nconsoleos-input-delay-ms=invalid",
      legacy,
      factory: "pointer-speed=22\npointer-acceleration=flat\nconsoleos-input-delay-ms=4",
    });
    let Ok(pointer) = settings.pointer();
    assert_eq!(pointer.speed.percent(), Ok(-37));
    assert_eq!(pointer.acceleration, Acceleration::Default);
    assert_eq!(settings.viewer_delay(), Ok(ViewerDelay::Eight));
  }

  #[test]
  fn snapshots_require_readable_inherited_values_but_live_settings_can_fall_back()
  -> Result<(), Unread> {
    struct Files(&'static str);

    impl Reader for Files {
      fn bytes_up_to(&mut self, at: &Path, _: u64) -> std::io::Result<Vec<u8>> {
        match at.file_name().and_then(std::ffi::OsStr::to_str) {
          Some(NAMED) => Ok(self.0.as_bytes().to_vec()),
          Some(FACTORY) => Ok(b"pointer-speed=22".to_vec()),
          Some(SPEED) => Err(std::io::Error::other("legacy file unreadable")),
          Some(ACCELERATION) => Ok(b"flat".to_vec()),
          Some(_) | None => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
        }
      }
    }

    let folder = Path::new("settings");
    let mut files = Files("");
    assert_eq!(
      DESKTOP.snapshot(folder).run(&mut files),
      Err(Unread {
        at: folder.join(SPEED),
        fault: "legacy file unreadable".to_owned(),
      })
    );
    let Ok(live) = DESKTOP.load(folder).run(&mut files);
    assert_eq!(live.value(SPEED), Ok(Some("22")));
    assert_eq!(live.value(ACCELERATION), Ok(Some("flat")));

    let saved = DESKTOP
      .snapshot(folder)
      .run(&mut Files("pointer-speed=-37"))?;
    assert_eq!(saved.value(SPEED), Ok(Some("-37")));
    assert_eq!(saved.value(ACCELERATION), Ok(Some("flat")));
    Ok(())
  }

  #[test]
  fn legacy_choices_migrate_on_edit_without_freezing_unrelated_defaults()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = LocalTemporaryDirectories::run(fresh("input-defaults"))?;
    older_installation(&folder)?;
    let Ok(first) = LocalFiles::run(INPUT.load(&folder));
    assert_eq!(first.value(SPEED), Ok(Some("-37")));
    check_edit(&folder)?;
    LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
    Ok(())
  }

  fn older_installation(folder: &Path) -> Result<(), Box<dyn std::error::Error>> {
    LocalFiles::run(whole(
      &folder.join(FACTORY),
      b"pointer-speed=22\nclock=24\n",
    ))?;
    LocalFiles::run(whole(&folder.join(SPEED), b"-37\n"))?;
    LocalFiles::run(whole(&folder.join(NAMED), b"# mine\nsearch=wikipedia\n"))?;
    Ok(())
  }

  fn check_edit(folder: &Path) -> Result<(), Box<dyn std::error::Error>> {
    for _ in 0..2 {
      LocalDefaults::run(INPUT.save(folder, Value::Speed(Speed(16))))?;
    }

    let written = LocalFiles::run(read_text(&folder.join(NAMED)))?;
    let old = LocalFiles::run(read_text(&folder.join(SPEED)))?;
    assert_eq!(written, "# mine\nsearch=wikipedia\npointer-speed=16\n");
    assert_eq!(old, "-37\n");
    let Ok(second) = LocalFiles::run(INPUT.load(folder));
    assert_eq!(second.value(SPEED), Ok(Some("16")));
    assert_eq!(second.value("clock"), Ok(Some("24")));
    Ok(())
  }
}

#[cfg(test)]
mod codec_tests {
  use super::*;

  #[test]
  fn strict_codec_round_trips_a_sparse_record_and_rejects_mismatched_values()
  -> Result<(), InvalidField> {
    let profile = DESKTOP.decode("clock=12\npointer-speed=+1\npointer-speed=3")?;
    let encoded = DESKTOP.encode(&profile)?;
    assert_eq!(encoded, "clock=12\npointer-speed=1\n");
    assert_eq!(DESKTOP.decode(&encoded), Ok(profile));
    assert_eq!(
      DESKTOP.decode("pointer-speed=-101"),
      Err(InvalidField(Field::Speed))
    );
    assert_eq!(
      Field::Speed.encode(&Value::Delay(ViewerDelay::Eight)),
      Err(InvalidField(Field::Speed))
    );
    Ok(())
  }
}
