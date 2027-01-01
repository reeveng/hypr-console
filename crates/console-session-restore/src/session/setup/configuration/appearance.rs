//! A checkpoint transfers the selected mode and built-in widgets. Applet
//! authorizations and ambient-light samples belong to the destination.

use super::personalization::{Selection, WALLPAPER, theme};
use super::{Configuration, VERSION, bar, brightness, invalid};
use console_core_color::palette::ThemeSettings;
use console_core_schema::{Codec, Effect, Schema};
use console_night_light_client::NightShift;
use console_operating_system_atomic_writes::{
  LocalFiles, Reader, filesystem, read_bounded_text, run_shared, whole,
};
use std::io;
use std::path::Path;

fn mode(word: &str) -> io::Result<NightShift> {
  NightShift::SCHEMA
    .decode_trimmed(word)
    .map_err(|_| invalid("invalid night light mode"))
}

fn optional(at: &Path, limit: u32, files: &mut impl Reader) -> io::Result<Option<String>> {
  match read_bounded_text(at, limit).run(files) {
    Ok(text) => Ok(Some(text)),
    Err(error) => match error.kind() {
      io::ErrorKind::NotFound => Ok(None),
      _ => Err(error),
    },
  }
}

impl Configuration {
  pub(super) fn check_appearance(&self) -> io::Result<()> {
    if self.version != VERSION && (self.theme.is_some() || self.wallpaper.is_some()) {
      return Err(invalid("unexpected personalization in an older backup"));
    }
    if let Some(text) = &self.theme {
      theme(text)?;
    }
    if let Some(name) = &self.wallpaper {
      WALLPAPER.check(name)?;
    }
    match (self.version, &self.status_bar, &self.night_light) {
      (_, None, None) => return Ok(()),
      (3 | VERSION, _, _) => {}
      _ => return Err(invalid("unexpected appearance settings in an older backup")),
    }
    match &self.status_bar {
      Some(layout) => {
        let _checked = bar::Preferences::PORTABLE.encode(layout)?;
      }
      None => {}
    }
    let Some(word) = &self.night_light else {
      return Ok(());
    };
    let choice = mode(word)?;
    let Ok(canonical) = choice.written();
    match word == canonical.trim() {
      true => Ok(()),
      false => Err(invalid("noncanonical night light mode")),
    }
  }

  pub(super) fn capture_appearance(
    &mut self,
    folder: &Path,
    home: Option<&Path>,
    files: &mut impl Reader,
  ) -> io::Result<()> {
    let limit = console_operating_system_atomic_writes::MAX_TEXT_BYTES;
    let local = optional(&folder.join("color-theme"), limit, files)?;
    let choice = local
      .as_deref()
      .map(|text| ThemeSettings::SCHEMA.decode(text))
      .transpose()
      .map_err(|_| invalid("invalid color-theme"))?;
    self.theme = Some(
      ThemeSettings::PORTABLE
        .encode(&choice)
        .map_err(|_| invalid("unrepresentable theme"))?,
    );
    self.wallpaper = optional(&folder.join("sky.toml"), limit, files)?
      .and_then(|text| Selection.decode(&text).ok());
    let path = folder.join(bar::FILE_NAME);
    self.status_bar = match optional(&path, bar::MAX_PREFERENCE_BYTES, files)? {
      Some(text) => {
        let local = bar::Preferences::SCHEMA.decode(&text)?;
        let Ok(layout) = local.portable();
        Some(layout)
      }
      None => None,
    };
    let Some(home) = home else {
      return Ok(());
    };
    let Ok(at) = console_night_light_client::at(home);
    self.night_light = match optional(
      &at,
      console_operating_system_atomic_writes::MAX_TEXT_BYTES,
      files,
    )? {
      Some(text) => {
        let choice = mode(&text)?;
        let Ok(word) = choice.written();
        Some(word.trim().to_owned())
      }
      None => None,
    };
    // Old installations stored follow-light separately from defaults.
    let following = brightness::snapshot(home, folder, files).map_err(io::Error::other)?;
    let Ok(word) = following.as_str();
    self
      .preferences
      .device
      .insert(brightness::FOLLOW.key.to_owned(), word.to_owned());
    Ok(())
  }

  pub fn appearance_update<'a>(
    &'a self,
    folder: &'a Path,
    home: Option<&'a Path>,
  ) -> io::Result<AppearanceUpdate<'a>> {
    self.check_appearance()?;
    let light = match &self.night_light {
      None => None,
      Some(word) => Some((
        home.ok_or_else(|| invalid("missing home for night light"))?,
        mode(word)?,
      )),
    };
    Ok(AppearanceUpdate {
      folder,
      layout: self.status_bar.as_ref(),
      theme: self.theme.as_deref(),
      wallpaper: self
        .wallpaper
        .as_ref()
        .map(|name| Selection.encode(name))
        .transpose()?,
      light,
    })
  }
}

pub struct AppearanceUpdate<'a> {
  folder: &'a Path,
  layout: Option<&'a bar::Preferences>,
  theme: Option<&'a str>,
  wallpaper: Option<String>,
  light: Option<(&'a Path, NightShift)>,
}

impl AppearanceUpdate<'_> {
  /// Login already created the settings directory. Refuse a busy editor and
  /// leave the staged import for retry. Read local applets under the same
  /// directory lock the bar uses for edits.
  pub fn apply(self) -> io::Result<()> {
    match self.layout {
      Some(layout) => restore_layout(self.folder, layout)?,
      None => {}
    }
    let path = self.folder.join("color-theme");
    match self.theme {
      None => {}
      Some(text) if text == ThemeSettings::PORTABLE.none => {
        LocalFiles::run(filesystem::remove_file_if_present(path))?;
      }
      Some(text) => LocalFiles::run(whole(&path, text.as_bytes())).map_err(io::Error::other)?,
    }
    if let Some(body) = self.wallpaper {
      LocalFiles::run(whole(&self.folder.join("sky.toml"), body.as_bytes()))
        .map_err(io::Error::other)?;
    }
    match self.light {
      Some((home, choice)) => {
        LocalFiles::run(console_night_light_client::save(home, choice)).map_err(io::Error::other)
      }
      None => Ok(()),
    }
  }
}

fn restore_layout(folder: &Path, layout: &bar::Preferences) -> io::Result<()> {
  let at = folder.join(bar::FILE_NAME);
  let directory = LocalFiles::run(filesystem::open_read_only(folder))?;
  run_shared(filesystem::try_lock(), &directory)?;
  let local = bar::Preferences::load(&at)?;
  let merged = local.merge_portable(layout)?;
  let text = bar::Preferences::SCHEMA.encode(&merged)?;
  LocalFiles::run(whole(&at, text.as_bytes())).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::session::configuration::{Backend, SCHEMA};
  use console_device_preferences::Profile;
  use console_operating_system_atomic_writes::whole_with_folders;
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  #[test]
  fn an_import_cannot_enable_applets_or_inject_mode_text() -> io::Result<()> {
    let mut document = Configuration::from_defaults(Backend::Console, &Profile::default())?;
    let text = document.encoded()?;
    for bad in [
      r#""status_bar":{"enabled_applets":["example"]}"#,
      r#""night_light":"clock\n""#,
      r#""night_light":"unsupported""#,
    ] {
      let changed = text.replacen('{', &format!("{{{bad},"), 1);
      assert!(SCHEMA.decode(&changed).is_err());
    }
    document.preferences.device.clear();
    document.version = 2;
    document.status_bar = Some(bar::Preferences::default());
    assert!(document.encoded().is_err());
    Ok(())
  }

  #[test]
  fn checkpoint_preserves_legacy_choices_and_only_local_applets()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = LocalTemporaryDirectories::run(private("appearance-import"))?;
    let Ok(home) = filesystem::TemporaryPath::directory(root, |_, fault| {
      console_core_logging::warn!("removing appearance test directory: {fault}")
    });
    let folder = home.join("settings");
    let at = folder.join(bar::FILE_NAME);
    let Ok(warm) = console_night_light_client::at(&home);
    LocalFiles::run(whole_with_folders(&warm, b"always\n"))?;
    LocalFiles::run(whole(&warm.with_file_name(brightness::FOLLOW.key), b"no\n"))?;
    let source = br#"{"placement":"bottom","enabled_applets":["source"]}"#;
    LocalFiles::run(whole_with_folders(&at, source))?;
    let mut document = Configuration::from_defaults(Backend::Console, &Profile::default())?;
    document.capture_appearance(&folder, Some(&home), &mut LocalFiles)?;
    let text = document.encoded()?;
    assert!(!text.contains(r#""source""#));
    let restored = SCHEMA.decode(&text)?;
    let assignments = restored.assignments()?;
    assert_eq!(
      assignments.get(brightness::FOLLOW.key).map(String::as_str),
      Some("no")
    );
    LocalFiles::run(whole(&warm, b"clock\n"))?;
    LocalFiles::run(whole(&at, br#"{"enabled_applets":["local"]}"#))?;
    let lock = LocalFiles::run(filesystem::open_read_only(&folder))?;
    run_shared(filesystem::try_lock(), &lock)?;
    assert!(
      restored
        .appearance_update(&folder, Some(&home))?
        .apply()
        .is_err()
    );
    assert_eq!(LocalFiles::run(filesystem::read_text(&warm))?, "clock\n");
    drop(lock);
    for _ in 0..2 {
      restored.appearance_update(&folder, Some(&home))?.apply()?;
      assert_eq!(LocalFiles::run(filesystem::read_text(&warm))?, "always\n");
      let saved = bar::Preferences::load(&at)?;
      assert_eq!(saved.placement, bar::Placement::Bottom);
      assert_eq!(saved.applet_visibility("local"), Ok(bar::Visibility::Shown));
      assert_eq!(
        saved.applet_visibility("source"),
        Ok(bar::Visibility::Hidden)
      );
    }
    Ok(())
  }
}
