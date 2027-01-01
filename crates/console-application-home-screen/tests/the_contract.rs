//! The places outside this crate that have to agree with it.
//!
//! The home screen is a name to the compositor, two programs in the manifest,
//! and a handful of applications it puts on a machine that has never drawn
//! one. Each of those is written down somewhere else as well, and a name
//! changed on one side and not the other fails in the quietest way there is:
//! the daemon never sees a home screen, so A stays a click; or the first pane
//! fills with a hole where an application used to be.

use std::error::Error;
use std::path::{Path, PathBuf};

use console_operating_system_relative_paths::RelativePath;

fn root() -> Result<PathBuf, std::io::Error> {
  let Ok(workspace) = console_repository::LocalFiles::run(console_repository::above(Path::new(
    env!("CARGO_MANIFEST_DIR"),
  )));

  workspace.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
}

fn read(what: &str) -> Result<String, Box<dyn Error>> {
  let root = root()?;
  let name = RelativePath::new(Path::new(what))?;
  let at = root.join(name);

  let said = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(&at),
  ) {
    Ok(said) => said,
    Err(fault) => return Err(Box::from(format!("{}: {fault}", at.display()))),
  };

  Ok(said)
}

#[test]
fn the_daemon_looks_for_the_name_this_surface_publishes() -> Result<(), Box<dyn Error>> {
  let surface = read("crates/console-application-home-screen/src/bin/console-home.rs")?;
  let onscreen = read("crates/console-device-visibility/src/lib.rs")?;

  assert!(
    surface.contains(r#"const NAMESPACE: &str = "console-home";"#),
    "the surface names itself somewhere else now"
  );
  assert!(
    onscreen.contains(r#"pub const HOME: &str = "console-home";"#),
    "the desktop looks for another name now"
  );

  Ok(())
}

#[test]
fn the_home_screen_is_a_system_surface_and_not_something_you_are_in() -> Result<(), Box<dyn Error>>
{
  let said = read("crates/console-device-visibility/src/lib.rs")?;
  let list = said
    .split("pub const SYSTEM_SURFACES")
    .nth(1)
    .ok_or("the system surfaces")?;
  let declaration = list.split("];").next().ok_or("the end of it")?;

  assert!(
    declaration.contains("HOME"),
    "the home screen is not in SYSTEM_SURFACES"
  );

  Ok(())
}

#[test]
fn the_wallpaper_asks_the_same_question_rather_than_keeping_its_own_list()
-> Result<(), Box<dyn Error>> {
  let said = read("crates/console-wallpaper/src/covered.rs")?;

  assert!(
    said.contains("pub use console_device_visibility::SYSTEM_SURFACES;"),
    "the wallpaper keeps its own list of what is allowed to be behind again"
  );

  Ok(())
}

#[test]
fn the_desktops_own_applications_are_on_this_machine() -> Result<(), Box<dyn Error>> {
  let root = root()?;
  let entries = root.join("files/usr/share/applications");
  let mut said = String::new();

  let files = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(&entries),
  )?;

  for file in files.flatten() {
    let entry = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(file.path()),
    )?;

    said.push_str(&entry);
  }

  for name in console_application_home_screen::APPLICATION {
    assert!(
      said.contains(&format!("Name={name}\n")),
      "nothing here is called {name}"
    );
  }

  Ok(())
}

#[test]
fn the_room_left_for_the_bar_is_what_the_bar_reserves() -> Result<(), Box<dyn Error>> {
  let surface = read("crates/console-application-home-screen/src/bin/console-home.rs")?;
  let bar = read("crates/console-application-status-bar/src/bin/console-bar.rs")?;

  assert!(surface.contains("room: Room::Around"));
  assert!(bar.contains("room: Room::Reserves"));
  assert!(
    !surface.contains("surface.resize("),
    "a surface held by all four edges was given a size, and the compositor centres a size \
         rather than hanging it under the bar"
  );

  Ok(())
}

#[test]
fn the_manifest_carries_both_programs_and_starts_the_surface() -> Result<(), Box<dyn Error>> {
  let said = read("desktop.conf")?;

  for word in ["console-home\n", "home-square\n", "console-home.service\n"] {
    assert!(said.contains(word), "the manifest does not carry {word:?}");
  }

  Ok(())
}
