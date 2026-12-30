//! Applets publish text or an indicator state in the session runtime directory.
//! Their manifests supply the label and an optional desktop entry to open.

use console_core_iteration::reject::*;
use console_core_places::LocalPlaces;
use std::collections::{BTreeMap, btree_map::Entry};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use console_applications::launch;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_panel_user_interface::icons::{EVERY, Icon};
use serde::{Deserialize, Deserializer, de};

use crate::preferences::{Preferences, Visibility};
use crate::reading::Tone;
use crate::showing::{BarAction, Face, Lit, Slot, Span};

const DIRECTORY: &str = "bar-applets";

pub fn folders() -> Result<Vec<PathBuf>, Never> {
  let Ok(data) = LocalPlaces::run(console_core_places::data());

  Ok(
    data
      .into_iter()
      .map(|root| root.join(console_core_places::APPLICATION).join(DIRECTORY))
      .collect(),
  )
}

pub fn live_folder() -> Result<Option<PathBuf>, Never> {
  let Ok(runtime) = LocalPlaces::run(console_core_places::application_runtime());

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
enum IndicatorTone {
  Plain,
  Accent,
  Warning,
  Error,
}

impl From<IndicatorTone> for Tone {
  fn from(tone: IndicatorTone) -> Self {
    match tone {
      IndicatorTone::Plain => Self::Plain,
      IndicatorTone::Accent => Self::Pressed,
      IndicatorTone::Warning => Self::Low,
      IndicatorTone::Error => Self::Error,
    }
  }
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
  live_name: AppletFileName,
  text: String,
  application: Application,
  states: BTreeMap<String, IndicatorTone>,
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

enum IdValidity {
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

fn id_validity(id: &str) -> Result<IdValidity, Never> {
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

fn label(text: &str) -> Result<String, Never> {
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
  let named_icon = icon.and_then(|Text(named)| {
    EVERY
      .iter()
      .copied()
      .find(|candidate| candidate.name() == Ok(named.as_str()))
  });
  let Ok(settings_icon) = manifest_named_icon(named_icon);
  let fallback = match text {
    Some(value) => value.0,
    None => {
      let Ok(default) = label(name);

      default
    }
  };

  Ok((settings_icon, fallback))
}

fn manifest_named_icon(named_icon: Option<Icon>) -> core::result::Result<Icon, Never> {
  Ok(match named_icon {
    Some(icon) => icon,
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
  let entries = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(folder),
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
  match error.kind().cmp(&io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      console_core_logging::warn!("{}: {error}", folder.display());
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

pub fn slots(
  applets: &[Applet],
  preferences: &Preferences,
  live: Option<&Path>,
) -> Result<Vec<Slot>, Never> {
  let Ok(arranged) = arranged_slots(applets, preferences, live);

  Ok(arranged.into_iter().map(|(_, slot)| slot).collect())
}

pub fn arranged_slots(
  applets: &[Applet],
  preferences: &Preferences,
  live: Option<&Path>,
) -> Result<Vec<(crate::arrangement::Widget, Slot)>, Never> {
  Ok(
    applets
      .iter()
      .enumerate()
      .flat_map(|(offset, applet)| {
        let Ok(visibility) = preferences.applet_visibility(&applet.id);

        match visibility {
          Visibility::Shown => {}
          Visibility::Hidden => return None,
        }

        let Ok((text, tone)) = applet.indicator(live);
        let Ok(position) = fixed_index(offset);

        (!text.is_empty()).then(|| {
          (
            crate::arrangement::Widget::Applet(applet.id.clone()),
            Slot {
              spans: vec![Span {
                text,
                face: Face::Reading,
              }],
              tone,
              lit: Lit::No,
              action: match applet.application {
                Application::None => None,
                Application::Optional(_) | Application::Required(_) => {
                  Some(BarAction::Applet(position))
                }
              },
            },
          )
        })
      })
      .collect(),
  )
}

impl Applet {
  #[must_use]
  fn availability(&self, roots: &[PathBuf]) -> Result<Availability, Never> {
    match &self.application {
      Application::None | Application::Optional(_) => Ok(Availability::Available),
      Application::Required(application) => {
        let Ok(found) = console_core_atomic_writes::LocalFiles::run(launch::find_desktop_file(
          &application.0,
          roots,
        ));

        Ok(Availability::from(found.is_some()))
      }
    }
  }

  fn indicator(&self, folder: Option<&Path>) -> Result<(String, Tone), Never> {
    let Ok(live) = self.live_text(folder);
    Ok(match self.states.len() {
      0 => match live {
        Some(text) => (text, Tone::Plain),
        None => (self.text.clone(), Tone::Plain),
      },
      1.. => {
        let tone = live
          .as_deref()
          .and_then(|state| self.states.get(state))
          .copied()
          .map_or(Tone::Secondary, Tone::from);
        (self.text.clone(), tone)
      }
    })
  }

  fn live_text(&self, folder: Option<&Path>) -> Result<Option<String>, Never> {
    match folder {
      Some(folder_2) => {
        let path = folder_2.join(&self.live_name);

        match crate::read_optional(&path, 512) {
          Ok(Some(text)) => {
            let Ok(text_2) = label(&text);
            return Ok(Some(text_2));
          }
          Ok(None) => {}
          Err(error) => console_core_logging::warn!("{}: {error}", path.display()),
        }
      }
      None => {}
    }

    Ok(None)
  }

  pub fn command(&self) -> Result<Option<Command>, Never> {
    let application = match &self.application {
      Application::Optional(application) | Application::Required(application) => application,
      Application::None => return Ok(None),
    };
    let Ok(roots) = LocalPlaces::run(console_core_places::applications());
    let Ok(path) = console_core_atomic_writes::LocalFiles::run(launch::find_desktop_file(
      &application.0,
      &roots,
    ));

    match path {
      Some(file) => {
        let Ok(command) = console_operating_system::gio::launch_command(&file);

        Ok(Some(command))
      }
      None => {
        let name = &application.0;
        console_core_logging::warn!("{}: desktop entry {name} was not found", self.id);

        Ok(None)
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::preferences::{Item, Placement};

  fn make_test_folders<'path>(
    folders: impl IntoIterator<Item = &'path Path>,
  ) -> Result<(), Box<dyn std::error::Error>> {
    for folder in folders {
      console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::create_directory(folder),
      )?;
    }

    Ok(())
  }

  fn write_build_manifests(manifests: &Path) -> Result<(), Box<dyn std::error::Error>> {
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &manifests.join("org.example.Build.json"),
      br#"{"name":"Build status","text":"Ready","application":"org.example.Build.desktop"}"#,
    ))?;
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &manifests.join("invalid.json"),
      br#"{"name":"Invalid","application":"../invalid.desktop"}"#,
    ))?;

    Ok(())
  }

  #[test]
  fn enabled_ids_respect_discovery_order_and_cannot_leave_the_manifest_folder()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("enabled-applets"),
    )?;
    let folders = [root.join("user"), root.join("system")];
    let [user, system] = &folders;
    make_test_folders([user.as_path(), system.as_path()])?;

    for (folder, id, label) in [
      (system, "z", "Second"),
      (system, "a", "Shadowed"),
      (user, "a", "First"),
      (user, "hidden", "Disabled"),
      (&root, "outside", "Outside"),
    ] {
      let data = format!(r#"{{"name":"{label}"}}"#);
      console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
        &folder.join(AppletFileName(format!("{id}.json"))),
        data.as_bytes(),
      ))?;
    }

    let mut preferences = Preferences::default();

    for id in ["z", "../outside", "missing", "a"] {
      let Ok(()) = preferences.toggle_applet(id);
    }

    let Ok(shown) = enabled(&folders, &[], &preferences);
    let names: Vec<_> = shown.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["First", "Second"]);

    Ok(())
  }

  #[test]
  fn preferences_enable_discovered_applets_and_live_text_can_hide_or_replace_them()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("bar-applets"),
    )?;
    let manifests = root.join("manifests");
    let live = root.join("live");
    let config = root.join("config/status-bar.json");
    let id = "org.example.Build";
    let status = live.join("org.example.Build.txt");
    make_test_folders([manifests.as_path(), live.as_path()])?;
    write_build_manifests(&manifests)?;
    let Ok(found) = discover(&[manifests], &[]);
    assert_eq!(found.len(), 1);
    let defaults = Preferences::load(&config)?;
    assert_eq!(defaults.placement, Placement::Top);
    assert!(
      Item::EVERY
        .into_iter()
        .all(|item| defaults.visibility(item) == Ok(Visibility::Shown))
    );
    let Ok(empty) = slots(&found, &defaults, Some(&live));
    assert!(empty.is_empty());

    Preferences::update(&config, |preferences| {
      preferences.placement = Placement::Right;
      let Ok(()) = preferences.toggle_applet(id);
    })?;
    check_config(&live, &config, status, &found)
  }

  #[cfg(test)]
  fn check_config(
    live: &Path,
    config: &Path,
    status: PathBuf,
    found: &[Applet],
  ) -> Result<(), Box<dyn std::error::Error>> {
    Preferences::update(config, |preferences| {
      let Ok(()) = preferences.toggle(Item::Clock);
    })?;
    let preferences = Preferences::load(config)?;
    assert_eq!(preferences.placement, Placement::Right);
    assert_eq!(preferences.visibility(Item::Clock), Ok(Visibility::Hidden));
    let reading = || {
      let Ok(slots) = slots(found, &preferences, Some(live));

      slots.into_iter().next().and_then(|slot| {
        slot
          .spans
          .into_iter()
          .next()
          .map(|span| (span.text, slot.action))
      })
    };
    assert_eq!(
      reading(),
      Some(("Ready".to_owned(), Some(BarAction::Applet(0))))
    );
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &status,
      b"Build complete\n",
    ))?;
    assert_eq!(
      reading(),
      Some(("Build complete".to_owned(), Some(BarAction::Applet(0))))
    );
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(&status, b""))?;
    assert_eq!(reading(), None);
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_file(status),
    )?;
    assert_eq!(
      reading(),
      Some(("Ready".to_owned(), Some(BarAction::Applet(0))))
    );

    Ok(())
  }

  #[test]
  fn the_installed_obs_applet_uses_one_dot_after_the_user_enables_it()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("obs-applet"),
    )?;
    let Ok(root) =
      console_core_atomic_writes::filesystem::TemporaryPath::directory(folder, |_, fault| {
        console_core_logging::warn!("cleaning the OBS fixture: {fault}")
      });
    let config = root.join("status-bar.json");
    let (installed, live) = install_obs(&root)?;
    let preferences = enable_obs(&config, &installed, &live)?;
    check_obs(&installed, &preferences, &live)?;
    check_update(&live, &config, &installed)
  }

  fn install_obs(root: &Path) -> Result<(Vec<Applet>, PathBuf), Box<dyn std::error::Error>> {
    let applications = [root.join("applications")];
    let manifests = [root.join("bar-applets")];
    let live = root.join("live");
    let [application_folder] = &applications;
    let [manifest_folder] = &manifests;
    make_test_folders([
      application_folder.as_path(),
      manifest_folder.as_path(),
      live.as_path(),
    ])?;
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &manifest_folder.join("obs.json"),
      include_bytes!("../../../files/usr/local/share/console/bar-applets/obs.json"),
    ))?;
    let Ok(absent) = discover(&manifests, &applications);
    assert!(absent.is_empty());
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &application_folder.join("com.obsproject.Studio.desktop"),
      b"[Desktop Entry]\nName=OBS Studio\n",
    ))?;
    let Ok(installed) = discover(&manifests, &applications);
    Ok((installed, live))
  }

  fn enable_obs(
    config: &Path,
    installed: &[Applet],
    live: &Path,
  ) -> Result<Preferences, Box<dyn std::error::Error>> {
    let defaults = Preferences::load(config)?;
    let Ok(hidden) = slots(installed, &defaults, Some(live));
    assert!(hidden.is_empty());
    Preferences::update(config, |preferences| {
      let Ok(()) = preferences.toggle_applet("obs");
    })?;
    let enabled = Preferences::load(config)?;
    Ok(enabled)
  }

  fn check_obs(
    installed: &[Applet],
    preferences: &Preferences,
    live: &Path,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let status = live.join("obs.txt");
    let reading = || slots(installed, preferences, Some(live));
    let Ok(closed) = reading();
    let dot = closed.first().ok_or("missing closed OBS indicator")?;
    assert_eq!(dot.action, Some(BarAction::Applet(0)));
    assert_eq!(dot.tone, Tone::Secondary);
    assert_eq!(
      dot.spans,
      [Span {
        text: "●".to_owned(),
        face: Face::Reading
      }]
    );

    for (state, tone) in [
      ("idle", Tone::Plain),
      ("live", Tone::Pressed),
      ("limited", Tone::Low),
      ("unavailable", Tone::Error),
    ] {
      console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
        &status,
        state.as_bytes(),
      ))?;
      let Ok(standing) = reading();
      let indicator = standing.first().ok_or("missing OBS indicator")?;
      assert_eq!(indicator.tone, tone, "{state}");
      assert_eq!(indicator.spans, dot.spans, "{state}");
    }

    Ok(())
  }

  #[cfg(test)]
  fn check_update(
    live: &Path,
    config: &Path,
    installed: &[Applet],
  ) -> Result<(), Box<dyn std::error::Error>> {
    Preferences::update(config, |preferences_2| {
      let Ok(()) = preferences_2.toggle_applet("obs");
    })?;
    let hidden_2 = Preferences::load(config)?;
    let Ok(standing) = slots(installed, &hidden_2, Some(live));
    assert!(standing.is_empty());

    Ok(())
  }
}
