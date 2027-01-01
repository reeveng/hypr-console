//! The browser this desktop means, opened on whatever it opens on.
//!
//! Bound to View on the front of the machine. Nothing here writes down which
//! browser that is: `xdg-settings` is asked, so the button follows the browser
//! chosen on the settings panel's Defaults tab. A name kept here would be a
//! second answer, and the two would part company the day either of them moved.

use std::ffi::OsStr;
use std::process::ExitCode;

use console_device_default_applications::{LocalDesktopPreferences, browsers, opening};
use console_operating_system::gio;

const ANYWHERE: &str = "https://duckduckgo.com";

fn launch_command() -> Result<std::process::Command, console_core_never::Never> {
  let found = match LocalDesktopPreferences::run(browsers::current_entry()) {
    Ok(entry) => entry,
    Err(fault) => {
      eprintln!("console-browser: could not query the default browser: {fault}");

      None
    }
  };

  match found {
    Some(at) => gio::launch_command(&at),
    None => opening::command(OsStr::new(ANYWHERE)),
  }
}

fn main() -> ExitCode {
  let Ok(mut command) = launch_command();
  let launched = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    &mut command,
  );

  match launched {
    Ok(status) => match status.code() {
      Some(0) => ExitCode::SUCCESS,
      Some(_) | None => {
        eprintln!("console-browser: launch failed ({status})");

        ExitCode::FAILURE
      }
    },
    Err(fault) => {
      eprintln!("console-browser: could not launch the browser: {fault}");

      ExitCode::FAILURE
    }
  }
}

#[cfg(test)]
mod tests {
  use console_device_applications::launch::find_desktop_file;
  use console_operating_system_atomic_writes::LocalFiles;
  use console_operating_system_atomic_writes::whole;
  use std::error::Error;
  use std::path::PathBuf;

  fn somewhere(named: &str) -> Result<PathBuf, console_operating_system_temporary_directories::Unmade> {
    console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh(&format!("browser-{named}")),
    )
  }

  #[test]
  fn the_browser_the_machine_names_is_the_one_that_is_opened() -> Result<(), Box<dyn Error>> {
    let here = somewhere("named")?;

    LocalFiles::run(whole(&here.join("librewolf.desktop"), b"[Desktop Entry]\n"))?;

    assert_eq!(
      console_operating_system_atomic_writes::LocalFiles::run(find_desktop_file(
        "librewolf.desktop",
        std::slice::from_ref(&here)
      )),
      Ok(Some(here.join("librewolf.desktop")))
    );

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      &here,
    ))?;

    Ok(())
  }

  #[test]
  fn a_browser_the_machine_names_and_does_not_have_is_not_opened() -> Result<(), Box<dyn Error>> {
    let here = somewhere("gone")?;

    assert_eq!(
      console_operating_system_atomic_writes::LocalFiles::run(find_desktop_file(
        "librewolf.desktop",
        std::slice::from_ref(&here)
      )),
      Ok(None)
    );

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      &here,
    ))?;

    Ok(())
  }

  #[test]
  fn a_machine_that_names_no_browser_at_all_opens_the_fallback() {
    assert_eq!(
      console_operating_system_atomic_writes::LocalFiles::run(find_desktop_file(
        "",
        &[PathBuf::from("/usr/share/applications")]
      )),
      Ok(None)
    );
  }

  fn with_browser(name: &str) -> Result<PathBuf, Box<dyn Error>> {
    let directory = somewhere(name)?;
    LocalFiles::run(whole(
      &directory.join("firefox.desktop"),
      b"[Desktop Entry]\n",
    ))?;
    Ok(directory)
  }

  #[test]
  fn the_persons_own_copy_is_found_before_the_machines() -> Result<(), Box<dyn Error>> {
    let mine = with_browser("mine")?;
    let everyones = with_browser("everyones")?;

    assert_eq!(
      console_operating_system_atomic_writes::LocalFiles::run(find_desktop_file(
        "firefox.desktop",
        &[mine.clone(), everyones.clone()]
      )),
      Ok(Some(mine.join("firefox.desktop")))
    );

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      &mine,
    ))?;
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      &everyones,
    ))?;

    Ok(())
  }
}
