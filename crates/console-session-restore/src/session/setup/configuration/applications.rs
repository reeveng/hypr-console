//! Translate only the owned record and known desktop jobs. The shortcut
//! editor and login share buttons.lock across the read, merge and replace.

use super::{Configuration, VERSION, bounded, invalid};
use console_application_calculator_configuration::{
  APPLICATION, FORMAT, FormatRecord, LENGTH, RECORD,
};
use console_core_schema::{Codec, Effect};
use console_input_actions::portable::{Assignments, DesktopShortcuts, path_in};
use console_operating_system_atomic_writes::{
  LocalFiles, Reader, ScopedFile, Stored, filesystem, open_lock_file, read, read_bounded_bytes,
  run_shared, whole,
};
use std::io;
use std::path::{Path, PathBuf};

fn record(folder: &Path) -> PathBuf {
  folder.join(APPLICATION).join(RECORD)
}

fn capture_format(folder: &Path, files: &mut impl Reader) -> io::Result<Option<String>> {
  let limit = u32::try_from(LENGTH).map_err(|_| io::ErrorKind::FileTooLarge)?;
  let raw = match read_bounded_bytes(&record(folder), limit).run(files) {
    Ok(bytes) => bytes,
    Err(error) => match error.kind() {
      io::ErrorKind::NotFound => return Ok(None),
      _ => return Err(error),
    },
  };
  let bytes = raw
    .try_into()
    .map_err(|_| invalid("wrong calculator record size"))?;
  FormatRecord
    .translate(&bytes, &FORMAT)
    .map(Some)
    .map_err(|_| invalid("invalid calculator record"))
}

fn local_shortcuts(path: &Path, files: &mut impl Reader) -> io::Result<String> {
  let Ok(stored) = read(path).run(files);

  match stored {
    Stored::Absent => Ok(String::new()),
    Stored::Text(text) => Ok(text),
    Stored::Failed(error) => Err(io::Error::other(error)),
  }
}

fn capture_shortcuts(
  home: Option<&Path>,
  files: &mut impl Reader,
) -> io::Result<Option<Assignments>> {
  let directory = match home {
    Some(directory) => directory,
    None => return Ok(None),
  };
  let Ok(path) = path_in(directory);
  let text = local_shortcuts(&path, files)?;
  let jobs = DesktopShortcuts.capture(&text)?;

  match jobs.len() {
    0 => Ok(None),
    1.. => Ok(Some(jobs)),
  }
}

impl Configuration {
  pub(super) fn capture_applications(
    &mut self,
    folder: &Path,
    home: Option<&Path>,
    files: &mut impl Reader,
  ) -> io::Result<()> {
    let calculator = capture_format(folder, files)?;
    let shortcuts = capture_shortcuts(home, files)?;
    self.calculator = calculator;
    self.shortcuts = shortcuts;
    Ok(())
  }

  fn number_format(&self) -> io::Result<Option<[u8; LENGTH]>> {
    self
      .calculator
      .as_deref()
      .map(|word| {
        FORMAT
          .translate(word, &FormatRecord)
          .map_err(|_| invalid("invalid calculator format"))
      })
      .transpose()
  }

  pub(super) fn check_applications(&self) -> io::Result<Option<[u8; LENGTH]>> {
    match (self.version, &self.calculator, &self.shortcuts) {
      (_, None, None) => return Ok(None),
      (VERSION, _, _) => {}
      _ => {
        return Err(invalid(
          "unexpected application settings in an older backup",
        ));
      }
    }

    match &self.shortcuts {
      Some(entries) => check_shortcuts(entries)?,
      None => {}
    }

    self.number_format()
  }

  pub fn application_update(
    &self,
    folder: &Path,
    home: Option<&Path>,
  ) -> io::Result<ApplicationUpdate> {
    let checked = self.check_applications()?;
    let calculator = checked.map(|bytes| (record(folder), bytes));
    let shortcuts = match &self.shortcuts {
      Some(entries) if !entries.is_empty() => {
        let directory = home.ok_or_else(|| invalid("missing home for shortcuts"))?;
        let update = ShortcutUpdate::prepare(directory, entries)?;
        Some(update)
      }
      Some(_) | None => None,
    };
    Ok(ApplicationUpdate {
      calculator,
      shortcuts,
    })
  }
}

fn check_shortcuts(entries: &Assignments) -> io::Result<()> {
  let jobs = DesktopShortcuts.decode(entries)?;
  let canonical = DesktopShortcuts.encode(&jobs)?;

  match canonical.cmp(entries) {
    std::cmp::Ordering::Equal => Ok(()),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      Err(invalid("noncanonical shortcut assignments"))
    }
  }
}

pub struct ApplicationUpdate {
  calculator: Option<(PathBuf, [u8; LENGTH])>,
  shortcuts: Option<ShortcutUpdate>,
}

struct ShortcutUpdate {
  _lock: std::fs::File,
  path: PathBuf,
  text: String,
}

impl ShortcutUpdate {
  fn prepare(home: &Path, entries: &Assignments) -> io::Result<Self> {
    let Ok(path) = path_in(home);
    let folder = path
      .parent()
      .ok_or_else(|| invalid("missing shortcut directory"))?;
    LocalFiles::run(filesystem::create_folders(folder))?;
    let lock = LocalFiles::run(open_lock_file(&path.with_extension("lock")))?;
    run_shared(filesystem::try_lock(), &lock)?;
    let local = local_shortcuts(&path, &mut LocalFiles)?;
    let text = DesktopShortcuts.merge(&local, entries)?;
    bounded(&text)?;
    Ok(Self {
      _lock: lock,
      path,
      text,
    })
  }
}

impl ApplicationUpdate {
  pub fn apply(self) -> io::Result<()> {
    match self.calculator {
      Some((path, bytes)) => {
        let mut file = LocalFiles::run(ScopedFile::open(&path))?;
        ScopedFile::replace(&bytes)
          .run(&mut file)
          .map_err(io::Error::other)?;
      }
      None => {}
    }

    match self.shortcuts {
      Some(edit) => {
        LocalFiles::run(whole(&edit.path, edit.text.as_bytes())).map_err(io::Error::other)
      }
      None => Ok(()),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::session::configuration::{Backend, SCHEMA};
  use console_device_preferences::Profile;
  use console_operating_system_atomic_writes::{read_bytes, whole_with_folders};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  #[test]
  fn checkpoint_and_restore_use_the_same_files_as_the_apps()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = LocalTemporaryDirectories::run(private("application-import"))?;
    let Ok(home) = filesystem::TemporaryPath::directory(root, |_, fault| {
      console_core_logging::warn!("removing settings test directory: {fault}")
    });
    let folder = home.join("settings");
    let path = record(&folder);
    let Ok(buttons) = path_in(&home);
    let theme = folder.join("color-theme");
    let mut document = Configuration::from_defaults(Backend::Console, &Profile::default())?;
    document.capture_applications(&folder, Some(&home), &mut LocalFiles)?;
    document.capture_appearance(&folder, Some(&home), &mut LocalFiles)?;
    assert_eq!(document.theme.as_deref(), Some("desktop"));
    assert_eq!(document.calculator, None);
    assert_eq!(document.shortcuts, None);
    LocalFiles::run(whole_with_folders(&path, b"CALC\x01D"))?;
    LocalFiles::run(whole(&theme, b"Ocean\ntext=123456\n"))?;
    document.application_update(&folder, Some(&home))?.apply()?;
    document.appearance_update(&folder, Some(&home))?.apply()?;
    assert_eq!(LocalFiles::run(read_bytes(&path))?, b"CALC\x01D");
    assert!(matches!(LocalFiles::run(read(&theme)), Ok(Stored::Absent)));

    LocalFiles::run(whole_with_folders(
      &buttons,
      b"[jobs]\nmenu=''\nsettings=['keyboard: ctrl + p', 'r2 + x']\n'app.private.action'='y'",
    ))?;
    LocalFiles::run(whole(&theme, b"#112233\npink=ab12cd\n"))?;
    for (bytes, word) in [(b"CALC\x01D", "decimal"), (b"CALC\x01S", "scientific")] {
      LocalFiles::run(whole(&path, bytes))?;
      document.capture_appearance(&folder, Some(&home), &mut LocalFiles)?;
      document.capture_applications(&folder, Some(&home), &mut LocalFiles)?;
      let saved = document.encoded()?;
      assert!(!saved.contains("private"));
      let restored = SCHEMA.decode(&saved)?;
      assert_eq!(restored.calculator.as_deref(), Some(word));
      LocalFiles::run(whole(&path, b"broken"))?;
      LocalFiles::run(whole(&theme, b"Ocean\ntext=123456\n"))?;
      restored.application_update(&folder, Some(&home))?.apply()?;
      restored.appearance_update(&folder, Some(&home))?.apply()?;
      assert_eq!(LocalFiles::run(read_bytes(&path))?, bytes);
      assert_eq!(
        LocalFiles::run(read_bytes(&theme))?,
        b"#112233\npink=ab12cd\n"
      );
      document.capture_appearance(&folder, Some(&home), &mut LocalFiles)?;
      document.capture_applications(&folder, Some(&home), &mut LocalFiles)?;
      assert_eq!(document.encoded()?, saved);
    }
    for bad in [b"CALC".as_slice(), b"CALC\x02D", b"CALC\x01S!"] {
      LocalFiles::run(whole(&path, bad))?;
      assert!(
        document
          .capture_applications(&folder, Some(&home), &mut LocalFiles)
          .is_err()
      );
    }
    Ok(())
  }

  #[test]
  fn reject_bad_values_and_new_fields_in_older_backups() -> io::Result<()> {
    let document = Configuration::from_defaults(Backend::Console, &Profile::default())?;
    let text = document.encoded()?;
    for entry in [
      r#""calculator":"binary""#,
      r#""shortcuts":{"run":["keyboard: i"]}"#,
      r#""shortcuts":{"menu":["pad: unknown"]}"#,
      r#""shortcuts":{"menu":["pad: x"],"settings":["pad: x"]}"#,
      r#""theme":"Ocean\ntext=123456\ntext=654321\n""#,
    ] {
      assert!(
        SCHEMA
          .decode(&text.replacen('{', &format!("{{{entry},"), 1))
          .is_err()
      );
    }
    let old = text.replace(r#""version":4"#, r#""version":3"#);
    let older = SCHEMA.decode(&old)?;
    assert_eq!(older.inherited_timers(), Ok(Vec::new()));
    for entry in [
      r#""calculator":"decimal""#,
      r#""shortcuts":{"menu":[""]}"#,
      r#""theme":"desktop""#,
    ] {
      assert!(
        SCHEMA
          .decode(&old.replacen('{', &format!("{{{entry},"), 1))
          .is_err()
      );
    }
    Ok(())
  }
}
