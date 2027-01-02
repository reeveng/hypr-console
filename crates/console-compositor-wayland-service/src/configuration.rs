//! Versioned desktop configuration and its application at startup and reload.

use console_compositor_configuration::{
  Bindings, MAX_FILE_BYTES, ScriptId, Scripts, Settings, TilingAppearance, TouchscreenRoute,
  default_bindings,
};
use console_compositor_core::input::FocusPolicy;
use console_compositor_wayland_desktop::desktop::{Desktop, InputPreferences};
use console_compositor_wayland_desktop::theme::DesktopColors;
use console_core_computer_concepts::Equality;
use console_core_display_modes::OutputSettings;
use console_core_geometry::Size;
use console_core_never::Never;
use console_device_locations::{Base, LocalPlaces};
use console_device_preferences::input::{
  ACCELERATION, CAPS_LOCK, CapsLock, DESKTOP, Field, SPEED, Value,
};
use console_operating_system::file_changes::Directories;
use console_operating_system_atomic_writes::{
  Effect, Reader, filesystem, read_bounded_bytes, run_shared,
};
use console_operating_system_file_watching::{
  DirectoryWatches, FileInvalidation, changed, open, refresh,
};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "compositor.json";

pub enum Source {
  User(Option<PathBuf>),
  Explicit(PathBuf),
}

impl Source {
  pub fn select(explicit: Option<PathBuf>) -> io::Result<Self> {
    match explicit {
      Some(path) => std::path::absolute(path).map(Self::Explicit),
      None => {
        let Ok(directory) = LocalPlaces::run(Base::Configuration.ours());

        Ok(Self::User(directory.map(|path| path.join(FILE_NAME))))
      }
    }
  }

  pub fn path(&self) -> Result<Option<&Path>, Never> {
    Ok(match self {
      Self::User(path) => path.as_deref(),
      Self::Explicit(path) => Some(path.as_path()),
    })
  }

  fn read(
    &self,
    files: &mut (impl Reader + filesystem::FileSystem),
  ) -> io::Result<DocumentBytes> {
    let path = match self {
      Self::User(Some(path)) | Self::Explicit(path) => path,
      Self::User(None) => return Ok(DocumentBytes::Absent),
    };
    let loaded = read_document(path, files);

    match loaded {
      Ok(bytes) => Ok(DocumentBytes::Read(bytes)),
      Err(fault) => match (self, fault.kind().cmp(&io::ErrorKind::NotFound)) {
        (Self::User(_), Ordering::Equal) => Ok(DocumentBytes::Absent),
        (Self::User(_), Ordering::Less | Ordering::Greater) | (Self::Explicit(_), _) => Err(
          io::Error::new(fault.kind(), format!("{}: {fault}", path.display())),
        ),
      },
    }
  }

  fn read_settings(&self, bytes: &DocumentBytes) -> io::Result<Settings> {
    let Ok(location) = self.path();

    match (location, bytes) {
      (Some(path), DocumentBytes::Read(contents)) => Settings::decode(contents)
        .map_err(|fault| io::Error::new(fault.kind(), format!("{}: {fault}", path.display()))),
      (Some(_) | None, DocumentBytes::Absent) | (None, DocumentBytes::Read(_)) => {
        Ok(Settings::default())
      }
    }
  }

  #[doc = "Native and nested logins share the user file with headless sessions."]
  fn decode(&self, bytes: &DocumentBytes, mode: VirtualDisplays) -> io::Result<Settings> {
    let mut settings = self.read_settings(bytes)?;

    match (mode, self, settings.virtual_outputs.as_slice()) {
      (VirtualDisplays::Allowed, _, _) | (VirtualDisplays::Unavailable, _, []) => {}
      (VirtualDisplays::Unavailable, Self::User(_), [_, ..]) => settings.virtual_outputs.clear(),
      (VirtualDisplays::Unavailable, Self::Explicit(_), [_, ..]) => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidInput,
          "virtual_outputs requires --headless",
        ));
      }
    }

    Ok(settings)
  }
}

fn read_document(
  path: &Path,
  files: &mut (impl Reader + filesystem::FileSystem),
) -> io::Result<Vec<u8>> {
  let resolved = filesystem::canonicalize(path).run(files)?;

  read_bounded_bytes(&resolved, MAX_FILE_BYTES).run(files)
}

#[derive(PartialEq, Eq)]
enum DocumentBytes {
  Absent,
  Read(Vec<u8>),
}

fn input_preferences(
  directory: Option<&Path>,
  files: &mut impl Reader,
) -> Result<InputPreferences, Never> {
  let folder = match directory {
    Some(folder) => folder,
    None => return Ok(InputPreferences::default()),
  };

  let fields = [Field::CapsLock, Field::Speed, Field::Acceleration];
  let Ok(profile) = DESKTOP.selected(folder, &fields).run(files);
  let Ok(pointer) = profile.pointer();
  let Ok(value) = Field::CapsLock.current(&profile);
  let caps_lock = match value {
    Value::CapsLock(key) => key,
    Value::Speed(_) | Value::Acceleration(_) | Value::Placement(_) | Value::Delay(_) => {
      CapsLock::Default
    }
  };
  Ok(InputPreferences { caps_lock, pointer })
}

pub struct Configuration {
  source: Source,
  preferences: Option<PathBuf>,
  observed: DocumentBytes,
  scripts: Scripts,
  virtual_outputs: Vec<Size<u32>>,
  virtual_displays: VirtualDisplays,
  watch: Option<Watch>,
}

#[derive(Clone, Copy)]
pub enum VirtualDisplays {
  Allowed,
  Unavailable,
}

impl Configuration {
  pub fn load(
    source: Source,
    virtual_displays: VirtualDisplays,
    watches: &mut impl DirectoryWatches<Watch = Directories>,
    files: &mut (impl Reader + filesystem::FileSystem),
  ) -> io::Result<Loaded> {
    let Ok(location) = source.path();
    let Ok(directory) = LocalPlaces::run(Base::Configuration.ours());
    let theme = directory.as_ref().map(|path| path.join("color-theme"));
    let Ok(watch) = Watch::open(location, directory.as_deref(), watches, files);
    let observed = source.read(files)?;
    let settings = source.decode(&observed, virtual_displays)?;
    let colors = match DesktopColors::load(theme.as_deref(), files) {
      Ok(colors) => colors,
      Err(fault) => {
        console_core_logging::warn!("compositor: loading theme: {fault}");
        DesktopColors::default()
      }
    };
    let Ok(input) = input_preferences(directory.as_deref(), files);
    let configuration = Self {
      source,
      preferences: directory,
      observed,
      scripts: settings.scripts,
      virtual_outputs: settings.virtual_outputs,
      virtual_displays,
      watch,
    };

    Ok(Loaded {
      input,
      configuration,
      colors,
      focus_policy: settings.focus_policy,
      tiling: settings.tiling,
      window_rules: settings.window_rules,
      outputs: settings.outputs,
      touchscreens: settings.touchscreens,
      bindings: settings.bindings,
      on_start: settings.on_start,
    })
  }

  pub fn reload(
    &mut self,
    desktop: &mut Desktop,
    files: &mut (impl Reader + filesystem::FileSystem),
  ) -> io::Result<()> {
    let observed = self.source.read(files)?;

    let Ok(()) = self.refresh_preferences(desktop, files);
    self.install(desktop, observed)
  }

  fn refresh_preferences(
    &self,
    desktop: &mut Desktop,
    files: &mut impl Reader,
  ) -> Result<(), Never> {
    let Ok(input) = input_preferences(self.preferences.as_deref(), files);
    let Ok(()) = desktop.set_input_preferences(input);
    let theme = self
      .preferences
      .as_ref()
      .map(|directory| directory.join("color-theme"));

    match DesktopColors::load(theme.as_deref(), files) {
      Ok(colors) => desktop.configure_colors(colors),
      Err(fault) => {
        console_core_logging::warn!("compositor: keeping previous theme: {fault}");
        Ok(())
      }
    }
  }

  fn change(&mut self, files: &mut impl filesystem::FileSystem) -> io::Result<Change> {
    let Ok(location) = self.source.path();

    match (&mut self.watch, location) {
      (Some(watch), Some(path)) => watch.changed(path, self.preferences.as_deref(), files),
      (Some(_), None) | (None, _) => Ok(Change::None),
    }
  }

  pub fn reload_if_changed(
    &mut self,
    desktop: &mut Desktop,
    files: &mut (impl Reader + filesystem::FileSystem),
  ) -> io::Result<()> {
    let change = self.change(files)?;

    match change {
      Change::None => return Ok(()),
      Change::Pending => {}
    }

    let Ok(()) = self.refresh_preferences(desktop, files);
    let latest = self.source.read(files)?;

    self.install_if_changed(desktop, latest)
  }

  fn install_if_changed(
    &mut self,
    desktop: &mut Desktop,
    latest: DocumentBytes,
  ) -> io::Result<()> {
    match Equality::from(latest == self.observed) {
      Equality::Equal => Ok(()),
      Equality::Unequal => self.install(desktop, latest),
    }
  }

  fn install(&mut self, desktop: &mut Desktop, observed: DocumentBytes) -> io::Result<()> {
    self.observed = observed;
    let settings = self.source.decode(&self.observed, self.virtual_displays)?;
    let Ok(()) = desktop.configure_focus(settings.focus_policy);
    let Ok(()) = desktop.configure_tiling(settings.tiling);
    let Ok(()) = desktop.configure_rules(settings.window_rules);
    let Ok(()) = desktop.request_output_settings(settings.outputs);
    let Ok(()) = desktop.configure_touchscreens(settings.touchscreens);
    let Ok(()) = apply(desktop, settings.bindings, settings.on_reload);
    self.scripts = settings.scripts;
    self.virtual_outputs = settings.virtual_outputs;

    Ok(())
  }

  pub fn scripts(&self) -> Result<&Scripts, Never> {
    Ok(&self.scripts)
  }

  pub fn virtual_outputs(&self) -> Result<&[Size<u32>], Never> {
    Ok(&self.virtual_outputs)
  }

  pub fn watch_fd(&self) -> Result<Option<BorrowedFd<'_>>, Never> {
    Ok(self.watch.as_ref().map(|watch| watch.directories.as_fd()))
  }
}

pub struct Loaded {
  input: InputPreferences,
  colors: DesktopColors,
  configuration: Configuration,
  focus_policy: FocusPolicy,
  tiling: TilingAppearance,
  window_rules: Vec<console_compositor_commands::window::Rule>,
  outputs: OutputSettings,
  touchscreens: BTreeMap<String, TouchscreenRoute>,
  bindings: Option<Bindings>,
  on_start: Vec<ScriptId>,
}

impl Loaded {
  #[cfg(feature = "kms")]
  pub fn output_settings(&self) -> Result<&OutputSettings, Never> {
    Ok(&self.outputs)
  }

  pub fn start(self, desktop: &mut Desktop) -> Result<Configuration, Never> {
    let Ok(()) = desktop.set_input_preferences(self.input);
    let Ok(()) = desktop.configure_colors(self.colors);
    let Ok(()) = desktop.configure_focus(self.focus_policy);
    let Ok(()) = desktop.configure_tiling(self.tiling);
    let Ok(()) = desktop.configure_rules(self.window_rules);
    let Ok(()) = desktop.request_output_settings(self.outputs);
    let Ok(()) = desktop.configure_touchscreens(self.touchscreens);
    let Ok(()) = apply(desktop, self.bindings, self.on_start);

    Ok(self.configuration)
  }
}

enum Change {
  None,
  Pending,
}

impl Change {
  fn for_path(changed: &Path, watched: [Option<&Path>; 3]) -> Result<Self, Never> {
    let [config, preferences, resolved] = watched;

    match (
      preferences.zip(changed.parent()),
      changed.file_name().and_then(OsStr::to_str),
    ) {
      (
        Some((directory, parent)),
        Some(
          "color-theme"
          | console_device_preferences::NAMED
          | console_device_preferences::FACTORY
          | CAPS_LOCK
          | SPEED
          | ACCELERATION,
        ),
      ) => match directory.cmp(parent) {
        Ordering::Equal => return Ok(Self::Pending),
        Ordering::Less | Ordering::Greater => {}
      },
      (None, _) | (Some(_), Some(_) | None) => {}
    }

    for file in [config, resolved].into_iter().flatten() {
      match Equality::from(file.starts_with(changed)) {
        Equality::Equal => return Ok(Self::Pending),
        Equality::Unequal => {}
      }
    }

    Ok(Self::None)
  }

  fn from_notice(
    notice: Option<FileInvalidation>,
    watched: [Option<&Path>; 3],
  ) -> Result<Self, Never> {
    match notice {
      Some(FileInvalidation::Modified(entry)) => {
        let changed = Path::new(OsStr::from_bytes(entry.as_ref()));
        Self::for_path(changed, watched)
      }
      Some(FileInvalidation::Rescan) => Ok(Self::Pending),
      None => Ok(Self::None),
    }
  }
}

struct Watch {
  directories: Directories,
  folders: Vec<PathBuf>,
  resolved_file: Option<PathBuf>,
}

impl Watch {
  fn open(
    location: Option<&Path>,
    preferences: Option<&Path>,
    watches: &mut impl DirectoryWatches<Watch = Directories>,
    files: &mut impl filesystem::FileSystem,
  ) -> Result<Option<Self>, Never> {
    let path = match location {
      Some(path) => path,
      None => return Ok(None),
    };

    match open().run(watches) {
      Ok(directories) => Self::new(directories, path, preferences, files).map(Some),
      Err(fault) => {
        console_core_logging::warn!(
          "compositor: could not watch configuration for edits: {fault}"
        );
        Ok(None)
      }
    }
  }

  fn new(
    directories: Directories,
    path: &Path,
    preferences: Option<&Path>,
    files: &mut impl filesystem::FileSystem,
  ) -> Result<Self, Never> {
    let mut watch = Self {
      directories,
      folders: Vec::new(),
      resolved_file: None,
    };
    let Ok(()) = watch.refresh(path, preferences, files);

    Ok(watch)
  }

  fn refresh(
    &mut self,
    path: &Path,
    preferences: Option<&Path>,
    files: &mut impl filesystem::FileSystem,
  ) -> Result<(), Never> {
    match filesystem::canonicalize(path).run(files) {
      Ok(resolved) => self.resolved_file = Some(resolved),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        Ordering::Equal => {
          console_core_logging::debug!(
            "compositor: retaining config watches until {path:?} exists"
          );
        }
        Ordering::Less | Ordering::Greater => {
          console_core_logging::debug!("compositor: could not resolve watched config: {fault}");
        }
      },
    }

    let parent = path.parent();
    let resolved_parent = self.resolved_file.as_deref().and_then(Path::parent);
    self.folders.clear();
    let mut watched = std::collections::BTreeSet::new();

    for folder in [parent, resolved_parent, preferences].into_iter().flatten() {
      match watched.replace(folder) {
        None => self.folders.push(folder.to_path_buf()),
        Some(_) => {}
      }
    }

    run_shared(refresh(&self.folders), &self.directories)
  }

  fn changed(
    &mut self,
    path: &Path,
    preferences: Option<&Path>,
    files: &mut impl filesystem::FileSystem,
  ) -> io::Result<Change> {
    let notice = run_shared(changed(&self.folders), &self.directories)?;
    let watched = [Some(path), preferences, self.resolved_file.as_deref()];
    let Ok(change) = Change::from_notice(notice, watched);

    match change {
      Change::Pending => {
        let Ok(()) = self.refresh(path, preferences, files);
      }
      Change::None => {}
    }

    Ok(change)
  }
}

fn apply(
  desktop: &mut Desktop,
  bindings: Option<Bindings>,
  hook: Vec<ScriptId>,
) -> Result<(), Never> {
  let active = match bindings {
    Some(specified) => specified,
    None => {
      let Ok(default) = default_bindings();

      default
    }
  };
  let Ok(()) = desktop.replace_bindings(active);

  for script in hook {
    let Ok(()) = desktop.queue_script(script);
  }

  Ok(())
}

#[cfg(test)]
mod preference_tests {
  use super::*;

  #[test]
  fn shared_headless_preferences_do_not_prevent_native_login() -> io::Result<()> {
    let path = PathBuf::from(FILE_NAME);
    let source = Source::User(Some(path.clone()));
    let bytes = DocumentBytes::Read(
      br#"{"version":1,"focus_policy":"click_to_focus","virtual_outputs":[{"width":1280,"height":720}]}"#
        .to_vec(),
    );
    let native = source.decode(&bytes, VirtualDisplays::Unavailable)?;
    assert!(matches!(native.virtual_outputs.as_slice(), []));
    assert!(matches!(native.focus_policy, FocusPolicy::ClickToFocus));
    let headless = source.decode(&bytes, VirtualDisplays::Allowed)?;
    assert_eq!(headless.virtual_outputs.len(), 1);
    let explicit = Source::Explicit(path).decode(&bytes, VirtualDisplays::Unavailable);
    assert_eq!(
      explicit.map(drop).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::InvalidInput)
    );
    Ok(())
  }

  #[test]
  fn native_login_still_validates_virtual_output_dimensions() {
    let source = Source::User(Some(PathBuf::from(FILE_NAME)));
    let invalid = DocumentBytes::Read(
      br#"{"version":1,"virtual_outputs":[{"width":0,"height":720}]}"#.to_vec(),
    );
    let rejected = source.decode(&invalid, VirtualDisplays::Unavailable);
    assert_eq!(
      rejected.map(drop).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::InvalidData)
    );
  }

  #[test]
  fn native_input_uses_shared_defaults_before_legacy_files() {
    use console_device_preferences::input::Acceleration;

    struct Files;

    impl Reader for Files {
      fn bytes_up_to(&mut self, at: &Path, _: u64) -> io::Result<Vec<u8>> {
        match at.file_name().and_then(OsStr::to_str) {
          Some(console_device_preferences::NAMED) => {
            Ok(b"caps-lock=super\npointer-speed=100\n".to_vec())
          }
          Some(SPEED) => Ok(b"80".to_vec()),
          Some(ACCELERATION) => Ok(b"adaptive".to_vec()),
          Some(CAPS_LOCK) => Ok(b"default\n".to_vec()),
          Some(_) | None => Err(io::Error::from(io::ErrorKind::NotFound)),
        }
      }
    }

    let Ok(input) = input_preferences(Some(Path::new("/user/console")), &mut Files);
    assert_eq!(input.caps_lock, CapsLock::Super);
    assert_eq!(input.pointer.speed.percent(), Ok(100));
    assert_eq!(input.pointer.acceleration, Acceleration::Adaptive);
    assert_eq!(
      input_preferences(None, &mut Files),
      Ok(InputPreferences::default())
    );
  }

  #[test]
  fn changes_to_the_theme_are_relevant_even_with_an_explicit_configuration() {
    let config = Path::new("/settings/compositor.json");
    let theme = Path::new("/user/console/color-theme");
    let unrelated = Path::new("/user/console/keyboard");
    let watched = [Some(config), theme.parent(), None];

    for name in [
      console_device_preferences::NAMED,
      console_device_preferences::FACTORY,
      CAPS_LOCK,
      SPEED,
      ACCELERATION,
    ] {
      assert!(matches!(
        Change::for_path(&theme.with_file_name(name), watched),
        Ok(Change::Pending)
      ));
    }
    assert!(matches!(
      Change::for_path(theme, watched),
      Ok(Change::Pending)
    ));
    assert!(matches!(
      Change::for_path(config, watched),
      Ok(Change::Pending)
    ));
    assert!(matches!(
      Change::for_path(unrelated, watched),
      Ok(Change::None)
    ));
  }
}
