//! Select the initial XKB layout for a Linux seat without opening an input device.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use console_operating_system_atomic_writes::{LocalFiles, Reader};
use console_core_iteration::RejectSome;
use console_core_never::Never;
use console_device_locations::{Base, LocalPlaces, Locations};
use console_device_preferences::Profile;
use console_input_alphabets::{LAYOUT, US, wearing};
use console_operating_system_keyboard::Effect;
pub use console_operating_system_keyboard::{layout, lookup};
use layout::KeyboardLayout;

#[derive(Debug, PartialEq, Eq)]
pub struct Layout {
  pub name: String,
  pub variant: String,
}

impl Default for Layout {
  fn default() -> Self {
    Self {
      name: US.to_owned(),
      variant: String::new(),
    }
  }
}

pub struct Keyboard<Places = LocalPlaces, Files = LocalFiles> {
  places: Places,
  files: Files,
}

impl Default for Keyboard {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      files: LocalFiles,
    }
  }
}

impl<Places: Locations, Files: Reader> KeyboardLayout for Keyboard<Places, Files> {
  type Layout = Layout;

  fn selected(&mut self) -> Result<Option<Layout>, Never> {
    let Ok(home) = console_device_locations::home().run(&mut self.places);
    let saved = match home {
      Some(directory) => {
        let Ok(name) = wearing::physical_layout(&directory).run(&mut self.files);
        let Ok(remembered) = LAYOUT.read(name.as_deref());
        remembered
      }
      None => None,
    };
    let Ok(configuration) = Base::Configuration.ours().run(&mut self.places);
    let initial = match configuration {
      Some(folder) => {
        let Ok(settings) = Profile::available(&folder).run(&mut self.files);
        let Ok(name) = LAYOUT.resolve(&settings);
        name
      }
      None => None,
    };
    let Ok(layout) = self.places.variable_text("XKB_DEFAULT_LAYOUT");
    let Ok(variant) = self.places.variable_text("XKB_DEFAULT_VARIANT");
    resolve(saved, initial, layout, variant)
  }
}

fn resolve(
  saved: Option<String>,
  initial: Option<String>,
  layout: Option<String>,
  variant: Option<String>,
) -> Result<Option<Layout>, Never> {
  let selected = saved.or(initial);
  let system = layout.reject(String::is_empty);

  let system_name = match (system, &selected, &variant) {
    (None, None, None) => return Ok(None),
    (Some(name), _, _) => name,
    (None, _, _) => US.to_owned(),
  };
  let name = match selected {
    Some(chosen) => chosen,
    None => system_name.clone(),
  };
  let active_variant = match (name.cmp(&system_name), variant) {
    (core::cmp::Ordering::Equal, Some(value)) => value,
    (core::cmp::Ordering::Less | core::cmp::Ordering::Greater, _) | (_, None) => String::new(),
  };

  Ok(Some(Layout {
    name,
    variant: active_variant,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::Stored;
  use std::ffi::OsString;
  use std::io;
  use std::path::Path;

  struct Environment {
    system: Option<&'static str>,
    variant: Option<&'static str>,
  }

  impl Locations for Environment {
    fn variable(&mut self, name: &str) -> Result<Option<OsString>, Never> {
      assert_eq!(name, "HOME");
      Ok(Some(OsString::from("/home/player")))
    }

    fn variable_text(&mut self, name: &str) -> Result<Option<String>, Never> {
      let value = match name {
        "XKB_DEFAULT_LAYOUT" => self.system,
        "XKB_DEFAULT_VARIANT" => self.variant,
        _ => None,
      };
      Ok(value.map(str::to_owned))
    }

    fn user_id(&mut self) -> Result<u32, Never> {
      Ok(1000)
    }

    fn user_directories(&mut self, _: &Path) -> Result<Stored, Never> {
      Ok(Stored::Absent)
    }
  }

  struct Alphabets(Option<&'static str>, Option<&'static str>);

  impl Reader for Alphabets {
    fn bytes_up_to(&mut self, path: &Path, _: u64) -> io::Result<Vec<u8>> {
      let assignment = match path.to_str() {
        Some("/home/player/.config/console/defaults") => {
          self.1.map(|name| format!("keyboard-layout={name}\n"))
        }
        Some("/home/player/.local/state/console/alphabets") => self
          .0
          .map(|name| format!("screen = fr\nphysical-layout = {name}\n")),
        Some(_) | None => None,
      };

      assignment
        .map(String::into_bytes)
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }
  }

  #[test]
  fn a_valid_default_beats_the_session_and_a_remembered_layout_beats_both() {
    for (saved, default, expected, variant) in [
      (None, "fr", "fr", ""),
      (None, "../bad", "de", "neo"),
      (None, "", "de", "neo"),
      (Some("../invalid"), "fr", "fr", ""),
      (Some("us"), "fr", "us", ""),
    ] {
      let mut keyboard = Keyboard {
        places: Environment {
          system: Some("de"),
          variant: Some("neo"),
        },
        files: Alphabets(saved, Some(default)),
      };
      let Ok(selected) = layout::configured().run(&mut keyboard);
      assert_eq!(selected.name, expected);
      assert_eq!(selected.variant, variant);
    }
  }

  #[test]
  fn absent_settings_use_us_and_a_variant_only_follows_its_own_layout() {
    for (saved, system, variant, name, expected) in [
      (None, None, None, "us", ""),
      (None, Some(""), Some("intl"), "us", "intl"),
      (None, Some("de"), Some("neo"), "de", "neo"),
      (Some("de"), Some("de"), Some("neo"), "de", "neo"),
      (Some("custom_2"), Some("de"), Some("neo"), "custom_2", ""),
      (Some("../invalid"), Some("de"), Some("neo"), "de", "neo"),
      (Some("el"), None, Some("intl"), "el", ""),
      (Some("us"), None, Some("intl"), "us", "intl"),
      (Some("bad/name"), None, None, "us", ""),
    ] {
      let mut keyboard = Keyboard {
        places: Environment { system, variant },
        files: Alphabets(saved, None),
      };
      let Ok(layout) = layout::configured().run(&mut keyboard);
      assert_eq!(layout.name, name);
      assert_eq!(layout.variant, expected);
    }
  }
}
