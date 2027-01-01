//! Save touchpad feedback for the next controller profile switch.

use std::path::Path;

use console_core_never::Never;
use console_device_preferences::haptics::{self, Buzz, GAME, ROUTER};
use console_device_preferences::{LocalDefaults, Preference, Profile, Toggle};
use console_panel_user_interface::page::{Aside, Row};

pub(super) const TITLE: &str = "Controller touchpad haptics";

pub(super) fn rows(folder: &Path, settings: &Profile) -> Result<[Row; 3], Never> {
  let Ok(heading) = Row::naming(TITLE, Aside("Applies at the next profile switch"));
  let Ok(desktop) = control(folder, &ROUTER, settings);
  let Ok(game) = control(folder, &GAME, settings);
  Ok([heading, desktop, game])
}

fn control(
  folder: &Path,
  preference: &'static Preference<Toggle<Buzz>>,
  settings: &Profile,
) -> Result<Row, Never> {
  let Ok(current) = preference.resolve(settings);
  let directory = folder.to_path_buf();
  crate::preferences::toggle(preference.schema, current, move |showing, next| {
    match LocalDefaults::run(haptics::save(&directory, preference, next)) {
      Ok(()) => showing.refresh(),
      Err(fault) => {
        console_core_logging::warn!("settings-panel: saving {}: {fault:?}", preference.key);
        let Ok(()) = crate::preferences::notify("Could not save touchpad haptics", None);
      }
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_controls::Switch;
  use console_core_schema::{Effect, first_by_key};
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, fresh};
  use console_panel_user_interface::page::{ActionOutcome, Control, Handler, Nowhere};

  #[test]
  fn switching_the_desktop_preserves_the_saved_game_choice()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = LocalTemporaryDirectories::run(fresh("controller-haptics"))?;
    let result = check_saved_choice(&folder);
    LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
    result
  }

  fn check_saved_choice(folder: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(controls) = crate::preferences::rows_in(folder);

    for label in [GAME.schema.label, ROUTER.schema.label] {
      let Ok(found) = first_by_key(&controls, label, |row| row.says.as_str()).run(&mut ());

      match found.and_then(|row| row.does.as_ref()) {
        Some(Handler::Call(press)) => assert!(matches!(press(&Nowhere), ActionOutcome::Stay)),
        Some(Handler::Run(_) | Handler::AfterClose(_)) | None => {
          return Err(Box::new(std::io::Error::other("missing haptics control")));
        }
      }
    }

    let saved = LocalFiles::run(console_device_preferences::input::DESKTOP.snapshot(folder))?;
    assert_eq!(saved.value(ROUTER.key), Ok(Some("on")));
    assert_eq!(saved.value(GAME.key), Ok(Some("off")));
    Ok(())
  }

  #[test]
  fn desktop_and_game_show_their_own_persisted_state() {
    for (text, desktop, game) in [
      ("", Switch::Off, Switch::On),
      ("controller-router-haptics=on", Switch::On, Switch::On),
      ("controller-game-haptics=off", Switch::Off, Switch::Off),
    ] {
      let Ok(settings) = Profile::from_text(text);
      let Ok([heading, router, playing]) = rows(Path::new(""), &settings);
      assert_eq!(heading.says, TITLE);
      assert_eq!(router.says, ROUTER.schema.label);
      assert_eq!(playing.says, GAME.schema.label);
      assert_eq!(router.control, Some(Control::Switch(desktop)));
      assert_eq!(playing.control, Some(Control::Switch(game)));
    }
  }
}
