//! Read live applet state, render enabled slots and open desktop entries.

use std::path::Path;
use std::process::Command;

use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_device_applications::launch;
use console_device_locations::LocalPlaces;
pub use console_device_status_bar_configuration::applets::{
  Applet, discover, enabled, folders, live_folder,
};
use console_device_status_bar_configuration::applets::{IndicatorTone, label};
use console_operating_system::files::RegularFiles;
use console_operating_system_atomic_writes::filesystem::missing_is_gone;
use console_operating_system_atomic_writes::{Effect, read_bounded_text};

use crate::preferences::{Preferences, Visibility};
use crate::reading::Tone;
use crate::showing::{BarAction, Face, Lit, Slot, Span};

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

        let Ok((text, tone)) = indicator(applet, live);
        let Ok(application) = applet.desktop_entry();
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
              action: application.map(|_| BarAction::Applet(position)),
            },
          )
        })
      })
      .collect(),
  )
}

fn indicator(applet: &Applet, folder: Option<&Path>) -> Result<(String, Tone), Never> {
  let Ok(live) = live_text(applet, folder);
  Ok(match applet.states.len() {
    0 => match live {
      Some(text) => (text, Tone::Plain),
      None => (applet.text.clone(), Tone::Plain),
    },
    1.. => {
      let tone = live
        .as_deref()
        .and_then(|state| applet.states.get(state))
        .copied()
        .map_or(Tone::Secondary, Tone::from);
      (applet.text.clone(), tone)
    }
  })
}

fn live_text(applet: &Applet, folder: Option<&Path>) -> Result<Option<String>, Never> {
  let directory = match folder {
    Some(path) => path,
    None => return Ok(None),
  };
  let Ok(path) = applet.live_path(directory);

  match read_bounded_text(&path, 512).run(&mut RegularFiles) {
    Ok(text) => label(&text).map(Some),
    Err(error) => match missing_is_gone(error) {
      Ok(()) => Ok(None),
      Err(fault) => {
        console_core_logging::warn!("{}: {fault}", path.display());
        Ok(None)
      }
    },
  }
}

pub fn command(applet: &Applet) -> Result<Option<Command>, Never> {
  let Ok(entry) = applet.desktop_entry();
  let application = match entry {
    Some(application) => application,
    None => return Ok(None),
  };
  let Ok(roots) = LocalPlaces::run(console_device_locations::applications());
  let Ok(path) = console_operating_system_atomic_writes::LocalFiles::run(
    launch::find_desktop_file(application, &roots),
  );

  match path {
    Some(file) => {
      let Ok(command) = console_operating_system::gio::launch_command(&file);

      Ok(Some(command))
    }
    None => {
      console_core_logging::warn!("{}: desktop entry {application} was not found", applet.id);

      Ok(None)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::preferences::{Item, Placement};
  use std::path::PathBuf;

  fn make_test_folders<'path>(
    folders: impl IntoIterator<Item = &'path Path>,
  ) -> Result<(), Box<dyn std::error::Error>> {
    for folder in folders {
      console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::create_directory(folder),
      )?;
    }

    Ok(())
  }

  fn write_build_manifests(manifests: &Path) -> Result<(), Box<dyn std::error::Error>> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(
        &manifests.join("org.example.Build.json"),
        br#"{"name":"Build status","text":"Ready","application":"org.example.Build.desktop"}"#,
      ),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(
        &manifests.join("invalid.json"),
        br#"{"name":"Invalid","application":"../invalid.desktop"}"#,
      ),
    )?;

    Ok(())
  }

  #[test]
  fn preferences_enable_discovered_applets_and_live_text_can_hide_or_replace_them()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("bar-applets"),
    )?;
    let Ok(root) = console_operating_system_atomic_writes::filesystem::TemporaryPath::directory(
      folder,
      |_, fault| console_core_logging::warn!("cleaning the applet fixture: {fault}"),
    );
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
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(&status, b"Build complete\n"),
    )?;
    assert_eq!(
      reading(),
      Some(("Build complete".to_owned(), Some(BarAction::Applet(0))))
    );
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(&status, b""),
    )?;
    assert_eq!(reading(), None);
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(&status, &[b'x'; 513]),
    )?;
    assert_eq!(
      reading(),
      Some(("Ready".to_owned(), Some(BarAction::Applet(0))))
    );
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(status),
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
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("obs-applet"),
    )?;
    let Ok(root) = console_operating_system_atomic_writes::filesystem::TemporaryPath::directory(
      folder,
      |_, fault| console_core_logging::warn!("cleaning the OBS fixture: {fault}"),
    );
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
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(
        &manifest_folder.join("obs.json"),
        include_bytes!("../../../files/usr/local/share/console/bar-applets/obs.json"),
      ),
    )?;
    let Ok(absent) = discover(&manifests, &applications);
    assert!(absent.is_empty());
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::whole(
        &application_folder.join("com.obsproject.Studio.desktop"),
        b"[Desktop Entry]\nName=OBS Studio\n",
      ),
    )?;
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
      console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::whole(&status, state.as_bytes()),
      )?;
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
