//! An import waits beside the automatic checkpoint until the login lock
//! is held. A failed merge leaves it available for an idempotent retry.

use console_core_never::Never;
use console_core_schema::Codec;
use console_device_locations::{Base, LocalPlaces};
use console_device_preferences::LocalDefaults;
use console_operating_system_atomic_writes::{
  LocalFiles, MAX_TEXT_BYTES, filesystem, read_bounded_text, whole_in_new_file_with_folders,
};
use console_session_restore::session::configuration::installation::{MonitorIdentity, Transfer};
use console_session_restore::session::configuration::{self, Backend};
use std::ffi::OsString;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

type Failure = Box<dyn std::error::Error>;
mod inventory;
const PENDING: &str = "pending-os.json";

fn session() -> Result<PathBuf, Failure> {
  let Ok(root) = LocalPlaces::run(configuration::directory());
  let base = root.ok_or("no session directory")?;

  Ok(base.join(configuration::DEFAULT))
}

fn copy_checked(source: &Path, destination: &Path) -> Result<(), Failure> {
  let saved = LocalFiles::run(configuration::load(source))?;
  let document = saved.ok_or("missing OS configuration")?;
  let text = document.encoded()?;
  LocalFiles::run(whole_in_new_file_with_folders(destination, text.as_bytes()))?;
  Ok(())
}

pub(super) fn stage(source: &Path) -> Result<(), Failure> {
  let at = session()?;
  copy_checked(source, &at.join(PENDING))
}

pub(super) fn export(destination: &Path) -> Result<(), Failure> {
  let at = session()?;
  copy_checked(&at.join(configuration::FILE), destination)
}

pub(super) enum Setup {
  Export,
  Check,
  Import,
}

impl Setup {
  pub(super) fn run(self, options: &[OsString]) -> Result<(), Failure> {
    let (identity, file) = match options {
      [file] if file != "--monitor-ids" => (MonitorIdentity::Anonymous, Path::new(file)),
      [flag, file] if flag == "--monitor-ids" => (MonitorIdentity::Include, Path::new(file)),
      _ => return Err("expected [--monitor-ids] FILE".into()),
    };

    match self {
      Self::Export => export_setup(identity, file),
      Self::Check => load_setup(identity, file).map(drop),
      Self::Import => {
        let document = load_setup(identity, file)?;
        let text = Transfer(identity).encode(&document)?;
        let at = session()?;
        LocalFiles::run(whole_in_new_file_with_folders(
          &at.join(PENDING),
          text.as_bytes(),
        ))?;
        Ok(())
      }
    }
  }
}

fn load_setup(
  identity: MonitorIdentity,
  file: &Path,
) -> Result<configuration::Configuration, Failure> {
  let text = LocalFiles::run(read_bounded_text(file, MAX_TEXT_BYTES))?;
  Transfer(identity).decode(&text).map_err(Into::into)
}

fn export_setup(identity: MonitorIdentity, file: &Path) -> Result<(), Failure> {
  let at = session()?;
  let saved = LocalFiles::run(configuration::load(&at.join(configuration::FILE)))?;
  let document = saved.ok_or("take an OS checkpoint first")?;
  let packages = inventory::installed()?;
  let text = document.export_setup(identity, packages)?;
  LocalFiles::run(whole_in_new_file_with_folders(file, text.as_bytes()))?;
  Ok(())
}

fn apply_pending(at: &Path, folder: &Path, home: Option<&Path>) -> Result<(), Failure> {
  let pending = at.join(PENDING);
  let staged = LocalFiles::run(configuration::load(&pending))?;

  match staged {
    None => Ok(()),
    Some(document) => {
      let merged = LocalFiles::run(document.with_local_displays(at))?;
      let text = merged.encoded()?;
      let settings = merged.assignments()?;
      let setup = LocalFiles::run(merged.setup_update(home))?;
      let appearance = merged.appearance_update(folder, home)?;
      let applications = merged.application_update(folder, home)?;
      let Ok(inherited) = merged.inherited_timers();
      LocalDefaults::run(console_device_preferences::merge_with_removals(
        folder, &settings, &inherited,
      ))?;
      applications.apply()?;
      appearance.apply()?;
      match setup {
        Some((path, body)) => {
          LocalFiles::run(
            console_operating_system_atomic_writes::whole_with_folders_and_permissions(
              &path,
              body.as_bytes(),
              Permissions::from_mode(0o600),
            ),
          )?;
        }
        None => {}
      }
      LocalFiles::run(console_operating_system_atomic_writes::whole(
        &at.join(configuration::FILE),
        text.as_bytes(),
      ))?;
      LocalFiles::run(filesystem::remove_file(pending))?;
      Ok(())
    }
  }
}

fn restore() -> Result<Option<Backend>, Failure> {
  let at = session()?;
  let Ok(directory) = LocalPlaces::run(Base::Configuration.ours());

  let Ok(home) = LocalPlaces::run(console_device_locations::home());
  match directory {
    Some(folder) => match apply_pending(&at, &folder, home.as_deref()) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("session-start: OS import remains pending: {fault}")
      }
    },
    None => console_core_logging::warn!("session-start: missing preferences directory"),
  }
  let saved = LocalFiles::run(configuration::load(&at.join(configuration::FILE)))?;
  Ok(saved.map(|document| document.compositor))
}

pub(super) fn remembered() -> Result<Option<Backend>, Never> {
  Ok(match restore() {
    Ok(saved) => saved,
    Err(fault) => {
      console_core_logging::warn!("session-start: reading OS configuration: {fault}");
      None
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::{run_shared, whole};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  const PERSONAL: &str = "\
clock=12
picture-editor=paint.desktop
web-page-editor=web.desktop
text-editor=writer.desktop
measuring=off
books-background=0.1 0.02 240
books-text=0.9 0.03 150
books-typeface=monospaced
books-text-size=32
sound-effects=on
dictation=nl
screen-dim-idle-delay=60
screen-dim-idle-delay-on-battery=never
screen-blank-idle-delay=never
lock-screen-idle-delay=240
system-suspend-idle-delay=1200
lock-screen-on-suspend=off
lock-screen-method=password
controller-router-haptics=on
controller-game-haptics=off
brightness-minimum=100
brightness-maximum=900
brightness-step=40
follow-light=no
night-light-schedule=6000 3200 120 30 3 19:30 07:00
";

  #[test]
  fn setup_example_restores_appearance_and_keeps_the_declarative_plan() -> Result<(), Failure> {
    let root = LocalTemporaryDirectories::run(private("setup-example"))?;
    let Ok(at) = filesystem::TemporaryPath::directory(root, |_, fault| {
      console_core_logging::warn!("removing setup test directory: {fault}")
    });
    let folder = at.join("settings");
    let source = at.join("setup.json");
    let pending = at.join(PENDING);
    let example = include_bytes!("../../../../console-session-restore/examples/setup.json");
    LocalFiles::run(whole(&source, example))?;
    Setup::Check.run(&[source.as_os_str().to_owned()])?;
    let document = load_setup(MonitorIdentity::Anonymous, &source)?;
    let text = Transfer(MonitorIdentity::Anonymous).encode(&document)?;
    LocalFiles::run(whole(&pending, text.as_bytes()))?;
    LocalFiles::run(filesystem::remove_file(&pending))?;
    apply_pending(&at, &folder, Some(&at))?;
    assert!(LocalFiles::run(filesystem::metadata(&folder)).is_err());
    LocalFiles::run(whole(&pending, text.as_bytes()))?;

    for _ in 0..2 {
      apply_pending(&at, &folder, Some(&at))?;
      assert_eq!(
        LocalFiles::run(filesystem::read_text(folder.join("color-theme")))?,
        "Forest\n"
      );
      assert_eq!(
        LocalFiles::run(filesystem::read_text(folder.join("sky.toml")))?,
        "follow = false\npicture = \"lazy-river\"\n"
      );
      let active = LocalFiles::run(configuration::load(&at.join(configuration::FILE)))?;
      assert_eq!(active.as_ref(), Some(&document));
    }

    Ok(())
  }

  #[test]
  fn staging_refuses_overwrites_and_retries_a_busy_destination() -> Result<(), Failure> {
    let root = LocalTemporaryDirectories::run(private("os-import"))?;
    let Ok(at) = filesystem::TemporaryPath::directory(root, |_, fault| {
      console_core_logging::warn!("removing test directory: {fault}")
    });
    let folder = at.join("settings");
    let source = at.join("transfer.json");
    let pending = at.join(PENDING);
    let active = at.join(configuration::FILE);
    let defaults = folder.join(console_device_preferences::NAMED);
    let Ok(profile) = console_device_preferences::Profile::from_text(PERSONAL);
    let imported = configuration::Configuration::from_defaults(Backend::Console, &profile)?;
    let text = imported.encoded()?;
    LocalFiles::run(whole(&source, b"{}"))?;
    assert!(matches!(copy_checked(&source, &pending), Err(_refused)));
    LocalFiles::run(whole(&source, text.as_bytes()))?;
    copy_checked(&source, &pending)?;
    assert!(matches!(copy_checked(&source, &pending), Err(_refused)));
    let original =
      "# local\nclock=24\nprivate=keep\nbooks-text-size=16\nlock-screen-method=automatic\n";
    LocalFiles::run(whole_in_new_file_with_folders(
      &defaults,
      original.as_bytes(),
    ))?;
    let directory = LocalFiles::run(filesystem::open_read_only(&folder))?;
    run_shared(filesystem::try_lock(), &directory)?;
    assert!(matches!(apply_pending(&at, &folder, Some(&at)), Err(_busy)));
    assert_eq!(LocalFiles::run(filesystem::read_text(&defaults))?, original);
    assert_eq!(LocalFiles::run(filesystem::read_text(&pending))?, text);
    assert!(LocalFiles::run(configuration::load(&active))?.is_none());
    drop(directory);
    apply_pending(&at, &folder, Some(&at))?;
    assert_eq!(
      LocalFiles::run(configuration::load(&active))?,
      Some(imported)
    );
    assert!(LocalFiles::run(configuration::load(&pending))?.is_none());
    let merged = LocalFiles::run(filesystem::read_text(&defaults))?;
    assert!(merged.starts_with("# local\nclock=12\nprivate=keep\n"));
    let Ok(restored) = console_device_preferences::Profile::from_text(&merged);
    let Ok(expected) = console_device_preferences::read(PERSONAL);

    for (key, value) in expected {
      assert_eq!(restored.value(&key), Ok(Some(value.as_str())), "{key}");
    }

    Ok(())
  }

  #[test]
  fn setup_import_merges_only_answers_and_retries_after_a_damaged_file() -> Result<(), Failure> {
    let root = LocalTemporaryDirectories::run(private("os-import-setup"))?;
    let Ok(at) = filesystem::TemporaryPath::directory(root, |_, fault| {
      console_core_logging::warn!("removing test directory: {fault}")
    });
    let folder = at.join("settings");
    let Ok(state) = console_device_preferences::setup::state(&at);
    let choices = state.join(console_device_preferences::setup::FILE);
    let pending = at.join(PENDING);
    let profile = console_device_preferences::Profile::default();
    let document = configuration::Configuration::from_defaults(Backend::Console, &profile)?;
    let text = document.encoded()?;
    let incoming = text.replacen(
      '{',
      r#"{"setup":{"gtk":false,"login":true,"servo":true},"#,
      1,
    );
    LocalFiles::run(whole(&pending, incoming.as_bytes()))?;
    LocalFiles::run(whole_in_new_file_with_folders(&choices, b"broken"))?;
    assert!(apply_pending(&at, &folder, Some(&at)).is_err());
    assert_eq!(LocalFiles::run(filesystem::read_text(&pending))?, incoming);
    assert_eq!(LocalFiles::run(filesystem::read_text(&choices))?, "broken");
    assert!(LocalFiles::run(filesystem::metadata(&folder)).is_err());
    LocalFiles::run(whole(&choices, br#"{"gtk":true,"qt":false}"#))?;
    apply_pending(&at, &folder, Some(&at))?;
    let merged = LocalFiles::run(filesystem::read_text(&choices))?;
    assert_eq!(
      merged,
      "{\n  \"gtk\": false,\n  \"login\": true,\n  \"qt\": false,\n  \"servo\": true\n}"
    );
    let metadata = LocalFiles::run(filesystem::metadata(&choices))?;
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    assert!(LocalFiles::run(configuration::load(&pending))?.is_none());
    Ok(())
  }

  #[test]
  fn an_old_backup_leaves_newer_destination_choices_alone() -> Result<(), Failure> {
    let root = LocalTemporaryDirectories::run(private("os-import-legacy"))?;
    let Ok(at) = filesystem::TemporaryPath::directory(root, |_, fault| {
      console_core_logging::warn!("removing test directory: {fault}")
    });
    let folder = at.join("settings");
    let defaults = folder.join(console_device_preferences::NAMED);
    LocalFiles::run(whole_in_new_file_with_folders(
      &defaults,
      PERSONAL.as_bytes(),
    ))?;
    let legacy = br#"{
      "version":1,"compositor":"console","displays":[],
      "preferences":{
        "desktop":{"caps-lock":"default","pointer-speed":"0","pointer-acceleration":"",
          "consoleos-input-delay-ms":"0","new-window-workspace":"current"},
        "keyboard":{"keyboard-layout":"","alphabets":"latin,thai",
          "automatic-on-screen-keyboard":"on","automatic-close-on-screen-keyboard":"on"},
        "applications":{"clock":"24","search":"duckduckgo"},
        "battery":{"battery-low":"25","battery-lower":"10","battery-protect":"5"}
      }
    }"#;
    LocalFiles::run(whole(&at.join(PENDING), legacy))?;
    apply_pending(&at, &folder, Some(&at))?;
    let merged = LocalFiles::run(filesystem::read_text(&defaults))?;
    assert!(merged.starts_with(&PERSONAL.replace("clock=12", "clock=24")));
    Ok(())
  }
}

#[cfg(test)]
mod preference_tests {
  use super::*;
  use console_operating_system_atomic_writes::{read_bytes, whole, whole_with_folders};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  #[test]
  fn cancellation_conflict_and_failed_replacement_leave_a_retryable_import() -> Result<(), Failure>
  {
    let root = LocalTemporaryDirectories::run(private("portable-settings"))?;
    let Ok(at) = filesystem::TemporaryPath::directory(root, |_, fault| {
      console_core_logging::warn!("removing settings test directory: {fault}")
    });
    let folder = at.join(".config/console");
    let buttons = folder.join("buttons.toml");
    let calculator = folder.join("calculator/number-format");
    let defaults = folder.join(console_device_preferences::NAMED);
    let pending = at.join(PENDING);
    let old = "# local\nclock=24\nscreen-dim-idle-delay-plugged-in=60\nscreen-dim-idle-delay-plugged-in=90\n";
    LocalFiles::run(whole_with_folders(&defaults, old.as_bytes()))?;
    let Ok(profile) = console_device_preferences::Profile::from_text(
      "clock=12\nscreen-dim-idle-delay=120\nscreen-dim-idle-delay-on-battery=120\nlock-screen-idle-delay-plugged-in=never\n",
    );
    let snapshot = configuration::Configuration::from_defaults(Backend::Console, &profile)?;
    let incoming = snapshot.encoded()?.replacen(
      '{', r#"{"calculator":"scientific","theme":"Forest\n","shortcuts":{"menu":["keyboard: ctrl + p"]},"#, 1,
    );
    let source = at.join("source");
    LocalFiles::run(whole(&source, incoming.as_bytes()))?;
    copy_checked(&source, &pending)?;
    LocalFiles::run(filesystem::remove_file(&pending))?;
    apply_pending(&at, &folder, Some(&at))?;
    assert_eq!(LocalFiles::run(filesystem::read_text(&defaults))?, old);

    copy_checked(&source, &pending)?;
    let conflict = "[jobs]\nsettings = 'keyboard: ctrl + p'\n";
    LocalFiles::run(whole(&buttons, conflict.as_bytes()))?;
    assert!(apply_pending(&at, &folder, Some(&at)).is_err());
    assert_eq!(LocalFiles::run(filesystem::read_text(&defaults))?, old);
    assert_eq!(LocalFiles::run(filesystem::read_text(&buttons))?, conflict);
    let local = "[jobs]\nsettings = '' # local\n[other]\nkey = 42\n";
    LocalFiles::run(whole(&buttons, local.as_bytes()))?;
    LocalFiles::run(filesystem::create_folders(&calculator))?;
    assert!(apply_pending(&at, &folder, Some(&at)).is_err());
    assert!(LocalFiles::run(configuration::load(&pending))?.is_some());
    LocalFiles::run(filesystem::remove_directory(&calculator))?;
    apply_pending(&at, &folder, Some(&at))?;
    assert!(LocalFiles::run(configuration::load(&pending))?.is_none());
    let saved = LocalFiles::run(filesystem::read_text(&defaults))?;
    assert!(!saved.contains("screen-dim-idle-delay-plugged-in"));
    assert!(saved.contains("screen-dim-idle-delay-on-battery=120\n"));
    assert!(saved.contains("lock-screen-idle-delay-plugged-in=never\n"));
    assert_eq!(LocalFiles::run(read_bytes(&calculator))?, b"CALC\x01S");
    assert_eq!(
      LocalFiles::run(filesystem::read_text(folder.join("color-theme")))?,
      "Forest\n"
    );
    let text = LocalFiles::run(filesystem::read_text(&buttons))?;
    assert!(text.contains("settings = '' # local\n[other]\nkey = 42\n"));
    assert!(text.contains("menu = \"keyboard: ctrl + p\""));
    Ok(())
  }
}
