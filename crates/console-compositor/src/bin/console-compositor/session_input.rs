use console_core_atomic_writes::LocalFiles;
use console_core_iteration::reject::*;
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use std::io;
use std::path::Path;

use console_concurrency::for_each;
use console_core_never::Never;
use console_core_places::Base;
use console_core_places::LocalPlaces;
use console_input_alphabets::wearing;

#[derive(Clone, Copy)]
enum Preference {
  PointerSpeed,
  PointerAcceleration,
  CapsLock,
  WindowPlacement,
}

const PREFERENCES: [Preference; 4] = [
  Preference::PointerSpeed,
  Preference::PointerAcceleration,
  Preference::CapsLock,
  Preference::WindowPlacement,
];

impl Preference {
  fn file(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::PointerSpeed => "pointer-speed",
      Self::PointerAcceleration => "pointer-acceleration",
      Self::CapsLock => "caps-lock",
      Self::WindowPlacement => "new-window-workspace",
    })
  }

  fn read(self, folder: &Path) -> io::Result<Option<String>> {
    let Ok(name) = self.file();
    #[cfg_attr(
      dylint_lib = "explicit086_no_climbing_join",
      expect(
        explicit086_no_climbing_join,
        reason = "Preference::file returns only the four literal names declared on the enum"
      )
    )]
    let path = folder.join(name);
    let bytes = match LocalFiles::run(console_core_atomic_writes::read_prefix(&path, 16)) {
      Ok(bytes) => bytes,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => return Ok(None),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
      },
    };
    let text = std::str::from_utf8(&bytes).map_err(io::Error::other)?;
    let Ok(field) = self.field(text.trim());

    Ok(field)
  }

  fn field(self, value: &str) -> Result<Option<String>, Never> {
    Ok(match self {
      Self::PointerSpeed => {
        let Ok(field) = pointer_speed(value);

        field
      }
      Self::PointerAcceleration => {
        let Ok(field) = pointer_acceleration(value);

        field
      }
      Self::CapsLock => (value == "super").then(|| "kb_options = \"caps:super\"".to_owned()),
      Self::WindowPlacement => (value == "new").then(|| "new_workspace = true".to_owned()),
    })
  }
}

pub(super) fn script() -> Result<String, Never> {
  let Ok(account) = LocalPlaces::run(console_core_places::home());
  let Ok(configuration) = LocalPlaces::run(Base::Configuration.ours());
  let selected = account.as_deref().and_then(|directory| {
    let Ok(saved) = LocalFiles::run(wearing::physical_layout(directory));
    saved.reject(|name| match name.as_str() {
      "" => true,
      _ => !name.bytes().all(|byte| byte.is_ascii_lowercase()),
    })
  });
  let layout = match selected.as_deref() {
    Some(saved) => saved,
    None => "us",
  };
  let Ok(quoted) = console_compositor::quote(layout);
  let mut fields = vec![format!("kb_layout = {quoted}")];

  match configuration {
    Some(directory) => {
      let Ok(preferences) = read_preferences(&directory);

      fields.extend(preferences);
    }
    None => {}
  }

  Ok(format!("return {{ {} }}", fields.join(", ")))
}

fn pointer_speed(value: &str) -> Result<Option<String>, Never> {
  Ok(match value.parse::<i32>() {
    Ok(speed @ -100..=100) => Some(format!("sensitivity = {:.2}", f64::from(speed) / 100.0)),
    Ok(_) => None,
    Err(_invalid_speed_uses_the_default) => None,
  })
}

fn pointer_acceleration(value: &str) -> Result<Option<String>, Never> {
  Ok(match value {
    "adaptive" | "flat" => {
      let Ok(profile) = console_compositor::quote(value);
      Some(format!("accel_profile = {profile}"))
    }
    _ => None,
  })
}

fn read_preferences(directory: &Path) -> Result<Vec<String>, Never> {
  let Ok(cores) = SystemProcessorBudget::run(cores());
  let results = match for_each(cores, &PREFERENCES, |preference| preference.read(directory)) {
    Ok(results) => results,
    Err(fault) => {
      console_core_logging::warn!("console-compositor: reading preferences: {fault}");
      return Ok(Vec::new());
    }
  };
  let Ok(fields) = collected_preferences(results);

  Ok(fields)
}

fn collected_preferences(results: Vec<io::Result<Option<String>>>) -> Result<Vec<String>, Never> {
  let mut fields = Vec::new();

  for (preference, result) in PREFERENCES.into_iter().zip(results) {
    let Ok(()) = collected_preference(&mut fields, preference, result);
  }

  Ok(fields)
}

fn collected_preference(
  fields: &mut Vec<String>,
  preference: Preference,
  result: io::Result<Option<String>>,
) -> Result<(), Never> {
  match result {
    Ok(Some(field)) => fields.push(field),
    Ok(None) => {}
    Err(fault) => {
      let Ok(name) = preference.file();
      console_core_logging::warn!("console-compositor: reading {name}: {fault}");
    }
  }

  Ok(())
}
