#![cfg(unix)]

use std::error::Error;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::filesystem::{
  copy, create_folders, read_text, remove_folder_tree,
};
use console_device_locations::Base;
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, fresh};
use console_operating_system_palette::wear;

fn root() -> Result<PathBuf, std::io::Error> {
  let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
  let Ok(repository) = console_repository::LocalFiles::run(console_repository::above(manifest));

  repository.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
}

fn copy_into(from: &Path, to: &Path) -> Result<(), Box<dyn Error>> {
  match to.parent() {
    Some(holding) => {
      let _made = LocalFiles::run(create_folders(holding))?;
    }
    None => {}
  }

  let _copied = LocalFiles::run(copy(from, to))?;

  Ok(())
}

fn staged(named: &str) -> Result<(PathBuf, PathBuf, PathBuf), Box<dyn Error>> {
  let tree = root()?;
  let stage = LocalTemporaryDirectories::run(fresh(&format!("console-wearing-{named}")))?;
  let home = stage.join("home");
  let system = stage.join("system");
  let files = tree.join("files");

  place_home(&files, &home)?;
  place_system(&files, &system)?;
  write_theme(&home)?;

  Ok((stage, home, system))
}

fn place_home(files: &Path, home: &Path) -> Result<(), Box<dyn Error>> {
  copy_console(files, home)?;
  copy_browser(files, home)?;

  Ok(())
}

fn copy_console(files: &Path, home: &Path) -> Result<(), Box<dyn Error>> {
  let Ok(ours) = Base::Configuration.application_under(home);
  let Ok(configuration) = Base::Configuration.under(home);

  copy_into(
    &files.join("home/@user@/.config/console/palette.css"),
    &ours.join("palette.css"),
  )?;
  copy_into(
    &files.join("home/@user@/.config/console/palette.toml"),
    &ours.join("palette.toml"),
  )?;
  copy_into(
    &files.join("home/@user@/.config/console/kdeglobals"),
    &ours.join("kdeglobals"),
  )?;
  copy_into(
    &files.join("home/@user@/.config/kdeglobals"),
    &configuration.join("kdeglobals"),
  )?;

  Ok(())
}

fn copy_browser(files: &Path, home: &Path) -> Result<(), Box<dyn Error>> {
  let Ok(ours) = Base::Configuration.application_under(home);

  copy_into(
    &files.join("home/@user@/.librewolf/console/chrome/palette.css"),
    &home.join(".librewolf/console/chrome/palette.css"),
  )?;
  copy_into(
    &files.join("home/@user@/.librewolf/console/user.ts"),
    &home.join(".librewolf/console/user.js"),
  )?;
  copy_into(
    &files.join("home/@user@/.config/console/hypr/hyprland.lua"),
    &ours.join("hypr/hyprland.lua"),
  )?;

  Ok(())
}

fn place_system(files: &Path, system: &Path) -> Result<(), Box<dyn Error>> {
  copy_into(
    &files.join("usr/local/lib/console/palette.sh"),
    &system.join("usr/local/lib/console/palette.sh"),
  )?;
  copy_into(
    &files.join("etc/systemd/user/console-paper.service"),
    &system.join("etc/systemd/user/console-paper.service"),
  )?;
  copy_into(
    &files.join("usr/share/icons/console-placeholder.svg"),
    &system.join("usr/share/icons/console-placeholder.svg"),
  )?;

  Ok(())
}

fn write_theme(home: &Path) -> Result<(), Box<dyn Error>> {
  let Ok(ours) = Base::Configuration.application_under(home);
  let at = ours.join("color-theme");

  LocalFiles::run(console_operating_system_atomic_writes::whole(&at, b"Forest\n"))?;

  Ok(())
}

fn text(at: &Path) -> Result<String, Box<dyn Error>> {
  let read = LocalFiles::run(read_text(at))?;

  Ok(read)
}

fn remove_stage(stage: &Path) -> Result<(), Box<dyn Error>> {
  LocalFiles::run(remove_folder_tree(stage))?;

  Ok(())
}

#[test]
fn alacritty_wears_the_configured_theme() -> Result<(), Box<dyn Error>> {
  let (stage, home, system) = staged("alacritty")?;
  wear::onto(&home, &system)?;
  let Ok(ours) = Base::Configuration.application_under(&home);
  let toml = text(&ours.join("palette.toml"))?;

  assert!(
    !toml.contains("0xae8baa"),
    "ANSI black still uses Blossom ash"
  );
  assert!(
    !toml.contains("0xc4a0c0"),
    "bright black still uses Blossom ash"
  );
  assert!(
    !toml.contains("0x110b12"),
    "Alacritty still wears Blossom night:\n{toml}"
  );
  assert!(
    toml.contains("[colors.primary]"),
    "Alacritty's palette is no longer a colors table:\n{toml}"
  );

  remove_stage(&stage)?;

  Ok(())
}

#[test]
fn gtk_wears_the_configured_theme() -> Result<(), Box<dyn Error>> {
  let (stage, home, system) = staged("gtk")?;
  wear::onto(&home, &system)?;
  let Ok(ours) = Base::Configuration.application_under(&home);
  let css = text(&ours.join("palette.css"))?;

  assert!(
    !css.contains("#110b12"),
    "GTK still wears Blossom night:\n{css}"
  );

  remove_stage(&stage)?;

  Ok(())
}

fn worn_rest(home: &Path, system: &Path) -> Result<(String, String, String), Box<dyn Error>> {
  let Ok(ours) = Base::Configuration.application_under(home);
  let browser = text(&home.join(".librewolf/console/chrome/palette.css"))?;
  let lua = text(&ours.join("hypr/hyprland.lua"))?;
  let paper = text(&system.join("etc/systemd/user/console-paper.service"))?;

  Ok((browser, lua, paper))
}

#[test]
fn the_browser_and_the_compositor_wear_the_configured_theme() -> Result<(), Box<dyn Error>> {
  let (stage, home, system) = staged("rest")?;
  wear::onto(&home, &system)?;
  let (browser, lua, paper) = worn_rest(&home, &system)?;

  assert!(
    !browser.contains("#110b12"),
    "the browser still wears Blossom night:\n{browser}"
  );
  assert!(
    !lua.contains("behind   = \"rgba(110b12ff)\""),
    "the compositor still wears Blossom night:\n{lua}"
  );
  assert!(
    !paper.contains("110b12"),
    "the ground still wears Blossom night:\n{paper}"
  );

  remove_stage(&stage)?;

  Ok(())
}

#[test]
fn the_shell_palette_stays_the_blossom_base() -> Result<(), Box<dyn Error>> {
  let (stage, home, system) = staged("shell")?;
  let before = text(&system.join("usr/local/lib/console/palette.sh"))?;
  wear::onto(&home, &system)?;
  let after = text(&system.join("usr/local/lib/console/palette.sh"))?;

  assert_eq!(before, after);
  assert!(after.contains("night=110b12"));

  remove_stage(&stage)?;

  Ok(())
}

#[test]
fn changing_an_existing_theme_updates_all_imports_together() -> Result<(), Box<dyn Error>> {
  let (stage, home, system) = staged("switch")?;
  wear::onto(&home, &system)?;
  switch_to_ocean(&home, &system)?;
  let (toml, gtk, qt) = application_colors(&home)?;
  let (browser, lua, _) = worn_rest(&home, &system)?;
  assert!(toml.contains("0x102030"));
  assert!(gtk.contains("#102030"));
  assert!(qt.contains("BackgroundNormal=16,32,48"));
  assert!(browser.contains("#102030"));
  assert!(lua.contains("rgba(102030ff)"));
  remove_stage(&stage)
}

fn switch_to_ocean(home: &Path, system: &Path) -> Result<(), Box<dyn Error>> {
  let Ok(ours) = Base::Configuration.application_under(home);
  let at = ours.join("color-theme");
  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &at,
    b"Ocean\nnight=102030\n",
  ))?;
  wear::onto(home, system)?;
  Ok(())
}

fn application_colors(home: &Path) -> Result<(String, String, String), Box<dyn Error>> {
  let Ok(ours) = Base::Configuration.application_under(home);
  let Ok(configuration) = Base::Configuration.under(home);
  let toml = text(&ours.join("palette.toml"))?;
  let gtk = text(&ours.join("palette.css"))?;
  let qt = text(&configuration.join("kdeglobals"))?;
  Ok((toml, gtk, qt))
}

#[test]
fn an_unwritable_gtk_destination_does_not_block_alacritty() -> Result<(), Box<dyn Error>> {
  let (stage, home, system) = staged("broken-import")?;
  let Ok(ours) = Base::Configuration.application_under(&home);
  let css = ours.join("palette.css");
  LocalFiles::run(console_operating_system_atomic_writes::gone(&css))?;
  LocalFiles::run(create_folders(&css))?;
  let result = wear::onto(&home, &system);
  assert!(matches!(result, Err(wear::WearError::Writing(_))));
  let toml = text(&ours.join("palette.toml"))?;
  assert!(!toml.contains("0x110b12"));
  remove_stage(&stage)?;
  Ok(())
}
