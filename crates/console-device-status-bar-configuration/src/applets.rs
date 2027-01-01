//! Installed applet manifests and the desktop entries they require.

use std::collections::{BTreeMap, btree_map::Entry};
use std::io;
use std::path::{Path, PathBuf};

use console_core_iteration::reject::*;
use console_core_never::Never;
use console_device_applications::launch;
use console_device_locations::LocalPlaces;
use console_operating_system_atomic_writes::filesystem::missing_is_gone;
use console_panel_user_interface::icons::Icon;
use serde::{Deserialize, Deserializer, de};

use crate::preferences::Preferences;

const DIRECTORY: &str = "bar-applets";

pub fn folders() -> Result<Vec<PathBuf>, Never> {
  let Ok(data) = LocalPlaces::run(console_device_locations::data());

  Ok(
    data
      .into_iter()
      .map(|root| {
        root
          .join(console_device_locations::APPLICATION)
          .join(DIRECTORY)
      })
      .collect(),
  )
}

pub fn live_folder() -> Result<Option<PathBuf>, Never> {
  let Ok(runtime) = LocalPlaces::run(console_device_locations::application_runtime());

  Ok(runtime.map(|folder| folder.join(DIRECTORY)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
  name: Text,
  text: Option<Text>,
  #[serde(rename = "settings-icon")]
  settings_icon: Option<Text>,
  application: Option<DesktopEntry>,
  #[serde(default, rename = "requires-application")]
  requires_application: ApplicationRequirement,
  #[serde(default)]
  states: BTreeMap<String, IndicatorTone>,
}

#[derive(Default, Deserialize)]
#[serde(from = "bool")]
enum ApplicationRequirement {
  #[default]
  Optional,
  Required,
}

impl From<bool> for ApplicationRequirement {
  fn from(required: bool) -> Self {
    match required {
      true => Self::Required,
      false => Self::Optional,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IndicatorTone {
  Plain,
  Accent,
  Warning,
  Error,
}

struct Text(String);

impl<'de> Deserialize<'de> for Text {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let text = String::deserialize(deserializer)?;
    let Ok(label) = label(&text);

    Ok(Self(label))
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DesktopEntry(String);

impl<'de> Deserialize<'de> for DesktopEntry {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let filename = String::deserialize(deserializer)?;
    let id = filename
      .strip_suffix(".desktop")
      .ok_or_else(|| de::Error::custom("expected a desktop entry name"))?;
    let Ok(validity) = id_validity(id);

    match validity {
      IdValidity::Valid => Ok(Self(filename)),
      IdValidity::Invalid => Err(de::Error::custom("expected a desktop entry name")),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppletFileName(String);

impl AsRef<Path> for AppletFileName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applet {
  pub id: String,
  pub name: String,
  pub settings_icon: Icon,
  pub text: String,
  pub states: BTreeMap<String, IndicatorTone>,
  live_name: AppletFileName,
  application: Application,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Application {
  None,
  Optional(DesktopEntry),
  Required(DesktopEntry),
}

enum Availability {
  Available,
  MissingApplication,
}

impl From<bool> for Availability {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Available,
      false => Self::MissingApplication,
    }
  }
}

pub enum IdValidity {
  Valid,
  Invalid,
}

impl From<bool> for IdValidity {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Valid,
      false => Self::Invalid,
    }
  }
}

pub fn id_validity(id: &str) -> Result<IdValidity, Never> {
  let bytes = id.as_bytes();

  Ok(match (bytes.len(), bytes) {
    (1..=120, [b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9', rest @ ..]) => IdValidity::from(
      rest
        .iter()
        .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'_' | b'-')),
    ),
    (_, _) => IdValidity::Invalid,
  })
}

pub fn label(text: &str) -> Result<String, Never> {
  Ok(
    text
      .split_whitespace()
      .collect::<Vec<_>>()
      .join(" ")
      .chars()
      .reject(|character| character.is_control())
      .take(80)
      .collect(),
  )
}

fn manifest(at: &Path, id: &str) -> io::Result<Option<Applet>> {
  let optional = crate::read_optional(at, 4096)?;
  let text = match optional {
    Some(text) => text,
    None => return Ok(None),
  };
  let manifest: Manifest = serde_json::from_str(&text)?;
  applet_from_manifest(manifest, id).map(Some)
}

fn applet_from_manifest(manifest: Manifest, id: &str) -> io::Result<Applet> {
  match manifest.name.0.as_str() {
    "" => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "the applet needs a name",
      ));
    }
    _ => {}
  }

  let application = application_for(manifest.requires_application, manifest.application)?;
  let Ok((settings_icon, fallback)) =
    appearance(&manifest.name.0, manifest.settings_icon, manifest.text);
  Ok(Applet {
    id: id.to_owned(),
    name: manifest.name.0,
    settings_icon,
    live_name: AppletFileName(format!("{id}.txt")),
    text: fallback,
    application,
    states: manifest.states,
  })
}

fn application_for(
  requirement: ApplicationRequirement,
  desktop: Option<DesktopEntry>,
) -> io::Result<Application> {
  Ok(match (requirement, desktop) {
    (ApplicationRequirement::Optional, None) => Application::None,
    (ApplicationRequirement::Optional, Some(entry)) => Application::Optional(entry),
    (ApplicationRequirement::Required, Some(entry)) => Application::Required(entry),
    (ApplicationRequirement::Required, None) => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "an applet that requires an application needs a desktop entry",
      ));
    }
  })
}

fn appearance(
  name: &str,
  icon: Option<Text>,
  text: Option<Text>,
) -> Result<(Icon, String), Never> {
  let Ok(settings_icon) = manifest_named_icon(icon);
  let fallback = match text {
    Some(value) => value.0,
    None => {
      let Ok(default) = label(name);

      default
    }
  };

  Ok((settings_icon, fallback))
}

fn manifest_named_icon(icon: Option<Text>) -> Result<Icon, Never> {
  let named_icon = icon.and_then(|Text(name)| {
    let Ok(found) = Icon::from_name(&name);
    found
  });

  Ok(match named_icon {
    Some(found) => found,
    None => Icon::Applet,
  })
}

#[doc = "The running bar needs only enabled IDs, in the same order as full discovery in Settings."]
pub fn enabled(
  folders: &[PathBuf],
  applications: &[PathBuf],
  preferences: &Preferences,
) -> Result<Vec<Applet>, Never> {
  let Ok(ids) = preferences.enabled_applets();
  let selected = ids.flat_map(|id| {
    let Ok(found) = first_manifest(folders, id);
    let applet = found?;
    let Ok(available) = applet.availability(applications);

    match available {
      Availability::Available => Some(applet),
      Availability::MissingApplication => None,
    }
  });

  Ok(selected.collect())
}

fn first_manifest(folders: &[PathBuf], id: &str) -> Result<Option<Applet>, Never> {
  let Ok(validity) = id_validity(id);

  match validity {
    IdValidity::Invalid => return Ok(None),
    IdValidity::Valid => {}
  }

  let filename = AppletFileName(format!("{id}.json"));
  Ok(folders.iter().find_map(|folder| {
    let path = folder.join(&filename);

    match manifest(&path, id) {
      Ok(found) => found,
      Err(error) => {
        console_core_logging::warn!("{}: {error}", path.display());
        None
      }
    }
  }))
}

pub fn discover(folders: &[PathBuf], applications: &[PathBuf]) -> Result<Vec<Applet>, Never> {
  let mut applets = BTreeMap::new();

  for folder in folders {
    let Ok(()) = discover_folder(folder, &mut applets);
  }

  Ok(
    applets
      .into_values()
      .reject(|applet| {
        let Ok(available) = applet.availability(applications);

        !matches!(available, Availability::Available)
      })
      .collect(),
  )
}

fn discover_folder(folder: &Path, applets: &mut BTreeMap<String, Applet>) -> Result<(), Never> {
  let entries = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(folder),
  ) {
    Ok(entries) => entries,
    Err(error) => return directory_error(folder, error),
  };

  for entry in entries {
    match entry {
      Ok(file) => {
        let Ok(()) = discover_entry(&file.path(), applets);
      }
      Err(error) => console_core_logging::warn!("{}: {error}", folder.display()),
    }
  }

  Ok(())
}

fn directory_error(folder: &Path, error: io::Error) -> Result<(), Never> {
  match missing_is_gone(error) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("{}: {fault}", folder.display());
    }
  }

  Ok(())
}

fn discover_entry(path: &Path, applets: &mut BTreeMap<String, Applet>) -> Result<(), Never> {
  let id = match (
    path.extension().and_then(|ext| ext.to_str()),
    path.file_stem().and_then(|stem| stem.to_str()),
  ) {
    (Some("json"), Some(id)) => id,
    _ => return Ok(()),
  };
  let Ok(validity) = id_validity(id);

  match validity {
    IdValidity::Valid => insert_applet(path, id, applets),
    IdValidity::Invalid => Ok(()),
  }
}

fn insert_applet(
  path: &Path,
  id: &str,
  applets: &mut BTreeMap<String, Applet>,
) -> Result<(), Never> {
  let available = match applets.entry(id.to_owned()) {
    Entry::Vacant(slot) => slot,
    Entry::Occupied(_preferred_applet) => return Ok(()),
  };

  match manifest(path, id) {
    Ok(Some(applet)) => {
      available.insert(applet);
    }
    Ok(None) => {}
    Err(error) => console_core_logging::warn!("{}: {error}", path.display()),
  }

  Ok(())
}

impl Applet {
  #[must_use]
  fn availability(&self, roots: &[PathBuf]) -> Result<Availability, Never> {
    match &self.application {
      Application::None | Application::Optional(_) => Ok(Availability::Available),
      Application::Required(application) => {
        let Ok(found) = console_operating_system_atomic_writes::LocalFiles::run(
          launch::find_desktop_file(&application.0, roots),
        );

        Ok(Availability::from(found.is_some()))
      }
    }
  }

  pub fn desktop_entry(&self) -> Result<Option<&str>, Never> {
    Ok(match &self.application {
      Application::None => None,
      Application::Optional(entry) | Application::Required(entry) => Some(&entry.0),
    })
  }

  pub fn live_path(&self, folder: &Path) -> Result<PathBuf, Never> {
    Ok(folder.join(&self.live_name))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn make_test_folders(folders: &[PathBuf]) -> io::Result<()> {
    for folder in folders {
      console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::create_directory(folder),
      )?;
    }

    Ok(())
  }

  #[test]
  fn enabled_ids_respect_discovery_order_and_cannot_leave_the_manifest_folder()
  -> Result<(), Box<dyn std::error::Error>> {
    let directory =
      console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
        console_operating_system_temporary_directories::fresh("enabled-applets"),
      )?;
    let Ok(root) = console_operating_system_atomic_writes::filesystem::TemporaryPath::directory(
      directory,
      |_, fault| console_core_logging::warn!("cleaning the applet fixture: {fault}"),
    );
    let folders = [root.join("user"), root.join("system")];
    make_test_folders(&folders)?;
    let [user, system] = folders.each_ref().map(PathBuf::as_path);

    for (folder, id, label) in [
      (system, "z", "Second"),
      (system, "a", "Shadowed"),
      (user, "a", "First"),
      (user, "hidden", "Disabled"),
      (root.as_ref(), "outside", "Outside"),
    ] {
      let data = format!(r#"{{"name":"{label}"}}"#);
      console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::whole(
          &folder.join(AppletFileName(format!("{id}.json"))),
          data.as_bytes(),
        ),
      )?;
    }

    let mut preferences = Preferences::default();

    for id in ["z", "../outside", "missing", "a"] {
      let Ok(()) = preferences.toggle_applet(id);
    }

    let Ok(catalogue) = discover(&folders, &[]);
    let discovered: Vec<_> = catalogue.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(discovered, ["First", "Disabled", "Second"]);

    let Ok(shown) = enabled(&folders, &[], &preferences);
    let names: Vec<_> = shown.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["First", "Second"]);

    Ok(())
  }
}
