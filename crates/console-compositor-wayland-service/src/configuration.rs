//! Versioned desktop configuration and its application at startup and reload.

use crate::binding_spec::{RequestedBinding, parsed_bindings};
use crate::desktop::output::{OutputPreference, OutputSettings};
use crate::desktop::touch::TouchscreenRoute;
use crate::desktop::{Bindings, Desktop, TilingAppearance, default_bindings};
use console_compositor_core::input::FocusPolicy;
use console_compositor_core::output::{DisplayScale, InvalidScale, ModePreference};
use console_core_atomic_writes::{Effect, Reader, filesystem, read_bounded_bytes, run_shared};
use console_core_color::{Rgba, palette::ThemeSettings};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_places::{Base, LocalPlaces};
use console_core_screen_orientation::Transform;
use console_operating_system::file_changes::Directories;
use console_operating_system_file_watching::{
  DirectoryWatches, FileInvalidation, changed, open, refresh,
};
use serde::Deserialize;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

mod hardware;

const FILE_NAME: &str = "compositor.json";
const VERSION: u16 = 1;
const MAX_FILE_BYTES: u32 = 128 * 1024;
pub const MAX_PENDING_SCRIPTS: u64 = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DesktopColors {
  pub active: [u8; 3],
  pub inactive: [u8; 3],
  pub background: [u8; 3],
}

impl Default for DesktopColors {
  fn default() -> Self {
    let Ok(colors) = console_palette::bundled_colors();
    let Ok(defaults) = Self::from_palette(&colors);
    defaults
  }
}

impl DesktopColors {
  fn from_palette(colors: &BTreeMap<String, String>) -> Result<Self, Never> {
    let rgb = |role: &str| match colors.get(role).map(|hex| Rgba::of(hex)) {
      Some(Ok(color)) => [color.red, color.green, color.blue],
      Some(Err(fault)) => {
        console_core_logging::warn!("compositor: invalid palette color {role}: {fault}");
        [0; 3]
      }
      None => {
        console_core_logging::warn!("compositor: missing palette color {role}");
        [0; 3]
      }
    };

    Ok(Self {
      active: rgb("pink"),
      inactive: rgb("edge"),
      background: rgb("night"),
    })
  }

  fn load(path: Option<&Path>, files: &mut impl Reader) -> io::Result<Self> {
    let at = match path {
      Some(at) => at,
      None => return Ok(Self::default()),
    };
    let Ok(stored) = console_core_atomic_writes::read(at).run(files);

    match stored {
      console_core_atomic_writes::Stored::Text(written) => Self::from_settings(&written),
      console_core_atomic_writes::Stored::Absent => Ok(Self::default()),
      console_core_atomic_writes::Stored::Failed(fault) => Err(io::Error::other(fault)),
    }
  }

  fn from_settings(written: &str) -> io::Result<Self> {
    let Ok(settings) = ThemeSettings::read(written);
    let colors = console_palette::bundled_with(&settings).map_err(io::Error::other)?;
    let Ok(resolved) = Self::from_palette(&colors);
    Ok(resolved)
  }
}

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

  fn decode(&self, bytes: &DocumentBytes) -> io::Result<Settings> {
    let Ok(location) = self.path();

    match (location, bytes) {
      (Some(path), DocumentBytes::Read(contents)) => Settings::decode(contents)
        .map_err(|fault| io::Error::new(fault.kind(), format!("{}: {fault}", path.display()))),
      (_, DocumentBytes::Absent) | (None, DocumentBytes::Read(_)) => Ok(Settings::default()),
    }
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "the decoder lint checks this type before cfg_attr expands"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "the decoder receives at most MAX_FILE_BYTES and checks script references and hook size before installation"
)]
struct Document {
  #[serde(rename = "$schema")]
  _editor_schema: Option<String>,
  #[serde(default)]
  additional_drm_cards: Vec<u8>,
  version: u16,
  focus_policy: Option<FocusDocument>,
  #[serde(default)]
  tiling: TilingAppearance,
  #[serde(default)]
  window_rules: Vec<console_compositor_commands::window::Rule>,
  output_scale_percent: Option<u16>,
  #[serde(default)]
  outputs: BTreeMap<String, OutputDocument>,
  #[serde(default)]
  touchscreens: BTreeMap<String, Option<String>>,
  #[serde(default)]
  virtual_outputs: Vec<VirtualOutput>,
  bindings: Option<Vec<RequestedBinding>>,
  #[serde(default)]
  scripts: Vec<NamedScript>,
  #[serde(default)]
  on_start: Vec<String>,
  #[serde(default)]
  on_reload: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum FocusDocument {
  FollowPointer,
  ClickToFocus,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VirtualOutput {
  width: u32,
  height: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputDocument {
  mirror: Option<String>,
  #[serde(default)]
  signal: crate::desktop::output::SignalSettings,
  scale_percent: Option<u16>,
  transform: Option<i64>,
  position: Option<OutputPosition>,
  mode: Option<OutputModeDocument>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputPosition {
  x: i32,
  y: i32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputModeDocument {
  width: u32,
  height: u32,
  refresh_millihertz: Option<u32>,
}

impl OutputModeDocument {
  fn compile(self, name: &str) -> io::Result<ModePreference> {
    use crate::buffers::MAX_SIDE;

    match (self.width, self.height, self.refresh_millihertz) {
      (width @ 1..=MAX_SIDE, height @ 1..=MAX_SIDE, refresh @ (None | Some(1..))) => {
        Ok(ModePreference {
          size: Size { width, height },
          refresh_millihertz: refresh,
        })
      }
      _ => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
          "output {name:?}: mode dimensions must be in 1..={MAX_SIDE} and refresh_millihertz must be positive"
        ),
      )),
    }
  }
}

impl OutputDocument {
  fn compile(self, name: &str) -> io::Result<OutputPreference> {
    let scale = self
      .scale_percent
      .map(DisplayScale::from_percent)
      .transpose()
      .map_err(|_| {
        io::Error::new(
          io::ErrorKind::InvalidData,
          format!("output {name:?}: scale_percent must be positive"),
        )
      })?;
    let transform = Transform::of(match self.transform {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => 0,
    })
    .map_err(|fault| {
      io::Error::new(
        io::ErrorKind::InvalidData,
        format!("output {name:?}: {fault}"),
      )
    })?;

    let position = self.position.map(|point| Point {
      x: point.x,
      y: point.y,
    });
    let mode = self.mode.map(|mode| mode.compile(name)).transpose()?;

    Ok(OutputPreference {
      scale,
      transform,
      position,
      mode,
    })
  }
}

impl VirtualOutput {
  fn size(self) -> io::Result<Size<u32>> {
    use crate::buffers::MAX_SIDE;

    match (self.width, self.height) {
      (width @ 1..=MAX_SIDE, height @ 1..=MAX_SIDE) => Ok(Size { width, height }),
      _ => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("virtual output dimensions must be in 1..={MAX_SIDE}"),
      )),
    }
  }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "the decoder lint checks this type before cfg_attr expands"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "the decoder receives at most MAX_FILE_BYTES and checks names, executables, and argument characters before installation"
)]
struct NamedScript {
  name: String,
  program: String,
  #[serde(default)]
  args: Vec<String>,
}

pub struct Script {
  pub program: String,
  pub args: Vec<String>,
}

#[derive(Clone, Copy)]
pub struct ScriptId(u64);

#[derive(Default)]
pub struct Scripts {
  names: BTreeMap<String, ScriptId>,
  commands: Vec<Script>,
}

impl Scripts {
  fn compile(requested: Vec<NamedScript>) -> io::Result<Self> {
    let mut scripts = Self::default();

    for NamedScript {
      name,
      program,
      args,
    } in requested
    {
      let invalid = || {
        io::Error::new(
          io::ErrorKind::InvalidData,
          format!("invalid name, program, or arguments for script {name:?}"),
        )
      };
      let fields = [&name, &program];
      fields
        .iter()
        .all(|field| !field.trim().is_empty())
        .then_some(())
        .ok_or_else(invalid)?;
      fields
        .into_iter()
        .chain(&args)
        .all(|field| !field.contains('\0'))
        .then_some(())
        .ok_or_else(invalid)?;

      let Ok(number) = fixed_index(scripts.commands.len());

      match scripts.names.entry(name) {
        std::collections::btree_map::Entry::Vacant(slot) => {
          let _stored = slot.insert(ScriptId(number));
          scripts.commands.push(Script { program, args });
        }
        std::collections::btree_map::Entry::Occupied(slot) => {
          return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("duplicate script {:?}", slot.key()),
          ));
        }
      }
    }

    Ok(scripts)
  }

  pub fn named(&self, name: &str) -> Result<Option<ScriptId>, Never> {
    Ok(self.names.get(name).copied())
  }

  pub fn command(&self, script: ScriptId) -> Result<Option<&Script>, Never> {
    let Ok(position) = index(script.0);

    Ok(self.commands.get(position))
  }

  fn hook(&self, names: Vec<String>, event: &str) -> io::Result<Vec<ScriptId>> {
    let Ok(count) = fixed_index(names.len());

    match count.cmp(&MAX_PENDING_SCRIPTS) {
      Ordering::Greater => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          format!("{event} accepts at most {MAX_PENDING_SCRIPTS} scripts"),
        ));
      }
      Ordering::Less | Ordering::Equal => {}
    }

    names
      .into_iter()
      .map(|name| {
        let Ok(script) = self.named(&name);

        script.ok_or_else(|| {
          io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unknown {event} script {name:?}"),
          )
        })
      })
      .collect()
  }
}

#[derive(Default)]
struct Settings {
  focus_policy: FocusPolicy,
  tiling: TilingAppearance,
  window_rules: Vec<console_compositor_commands::window::Rule>,
  outputs: OutputSettings,
  touchscreens: BTreeMap<String, TouchscreenRoute>,
  virtual_outputs: Vec<Size<u32>>,
  bindings: Option<Bindings>,
  scripts: Scripts,
  on_start: Vec<ScriptId>,
  on_reload: Vec<ScriptId>,
}

impl Settings {
  fn decode(bytes: &[u8]) -> io::Result<Self> {
    let document: Document = serde_json::from_slice(bytes)
      .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))?;

    match document.version {
      VERSION => Self::compile(document),
      version => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("unsupported compositor configuration version {version}"),
      )),
    }
  }

  fn compile(document: Document) -> io::Result<Self> {
    for rule in &document.window_rules {
      rule
        .validate()
        .map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?;
    }

    let virtual_outputs = document
      .virtual_outputs
      .into_iter()
      .map(VirtualOutput::size)
      .collect::<io::Result<_>>()?;
    let outputs = compile_outputs(
      document.output_scale_percent,
      document.outputs,
      document.additional_drm_cards,
    )?;
    let scripts = Scripts::compile(document.scripts)?;
    let touchscreens = document
      .touchscreens
      .into_iter()
      .map(|(device, output)| {
        let is_empty_equality = match Equality::from(device.trim().is_empty()) {
          Equality::Equal => Equality::Equal,
          Equality::Unequal => {
            Equality::from(output.as_deref().is_some_and(|name| name.trim().is_empty()))
          }
        };

        match is_empty_equality {
          Equality::Equal => {
            return Err(io::Error::new(
              io::ErrorKind::InvalidData,
              "touchscreen and output names must be nonempty",
            ));
          }
          Equality::Unequal => {}
        }

        let route = match output {
          Some(output_2) => TouchscreenRoute::Output(output_2),
          None => TouchscreenRoute::Disabled,
        };
        Ok((device, route))
      })
      .collect::<io::Result<_>>()?;
    let bindings = document
      .bindings
      .map(|specified| parsed_bindings(specified, &scripts))
      .transpose()
      .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))?;
    let on_start = scripts.hook(document.on_start, "on_start")?;
    let on_reload = scripts.hook(document.on_reload, "on_reload")?;
    let focus_policy = match document.focus_policy {
      Some(FocusDocument::FollowPointer) => FocusPolicy::FollowPointer,
      Some(FocusDocument::ClickToFocus) => FocusPolicy::ClickToFocus,
      None => FocusPolicy::default(),
    };

    Ok(Self {
      focus_policy,
      tiling: document.tiling,
      window_rules: document.window_rules,
      outputs,
      touchscreens,
      virtual_outputs,
      bindings,
      scripts,
      on_start,
      on_reload,
    })
  }
}

fn compile_outputs(
  percent: Option<u16>,
  requested: BTreeMap<String, OutputDocument>,
  additional_cards: Vec<u8>,
) -> io::Result<OutputSettings> {
  let (hardware, default_scale) =
    compile_outputs_hardware(percent, &requested, additional_cards)?;
  let per_output = requested
    .into_iter()
    .map(|(name, output)| {
      match Equality::from(name.trim().is_empty()) {
        Equality::Equal => {
          return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "output name must be nonempty",
          ));
        }
        Equality::Unequal => {}
      }

      let preference = output.compile(&name)?;

      Ok((name, preference))
    })
    .collect::<io::Result<_>>()?;

  Ok(OutputSettings {
    hardware,
    default_scale,
    per_output,
  })
}

fn compile_outputs_hardware(
  percent: Option<u16>,
  requested: &BTreeMap<String, OutputDocument>,
  additional_cards: Vec<u8>,
) -> io::Result<(console_monitor::HardwareSettings, DisplayScale)> {
  let hardware = hardware::compile(additional_cards, requested)?;
  let default_scale = match percent {
    Some(value) => match DisplayScale::from_percent(value) {
      Ok(scale) => scale,
      Err(InvalidScale::Zero) => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          "output_scale_percent must be positive",
        ));
      }
    },
    None => DisplayScale::default(),
  };
  Ok((hardware, default_scale))
}

pub struct Configuration {
  source: Source,
  theme: Option<PathBuf>,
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

impl VirtualDisplays {
  fn validate(self, outputs: &[Size<u32>]) -> io::Result<()> {
    match (self, outputs) {
      (Self::Allowed, _) | (Self::Unavailable, []) => Ok(()),
      (Self::Unavailable, [_, ..]) => Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "virtual_outputs requires --headless",
      )),
    }
  }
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
    let theme = directory.map(|path| path.join("color-theme"));
    let Ok(watch) = Watch::open(location, theme.as_deref(), watches, files);
    let observed = source.read(files)?;
    let settings = source.decode(&observed)?;
    virtual_displays.validate(&settings.virtual_outputs)?;
    let colors = match DesktopColors::load(theme.as_deref(), files) {
      Ok(colors) => colors,
      Err(fault) => {
        console_core_logging::warn!("compositor: loading theme: {fault}");
        DesktopColors::default()
      }
    };
    let configuration = Self {
      source,
      theme,
      observed,
      scripts: settings.scripts,
      virtual_outputs: settings.virtual_outputs,
      virtual_displays,
      watch,
    };

    Ok(Loaded {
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

    let Ok(()) = self.refresh_colors(desktop, files);
    self.install(desktop, observed)
  }

  fn refresh_colors(&self, desktop: &mut Desktop, files: &mut impl Reader) -> Result<(), Never> {
    match DesktopColors::load(self.theme.as_deref(), files) {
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
      (Some(watch), Some(path)) => watch.changed(path, self.theme.as_deref(), files),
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

    let Ok(()) = self.refresh_colors(desktop, files);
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
    let settings = self.source.decode(&self.observed)?;
    self.virtual_displays.validate(&settings.virtual_outputs)?;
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
    let relevant = watched
      .into_iter()
      .flatten()
      .any(|file| file.starts_with(changed));
    Ok(match Equality::from(relevant) {
      Equality::Equal => Self::Pending,
      Equality::Unequal => Self::None,
    })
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
    theme: Option<&Path>,
    watches: &mut impl DirectoryWatches<Watch = Directories>,
    files: &mut impl filesystem::FileSystem,
  ) -> Result<Option<Self>, Never> {
    let path = match location {
      Some(path) => path,
      None => return Ok(None),
    };

    match open().run(watches) {
      Ok(directories) => Self::new(directories, path, theme, files).map(Some),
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
    theme: Option<&Path>,
    files: &mut impl filesystem::FileSystem,
  ) -> Result<Self, Never> {
    let mut watch = Self {
      directories,
      folders: Vec::new(),
      resolved_file: None,
    };
    let Ok(()) = watch.refresh(path, theme, files);

    Ok(watch)
  }

  fn refresh(
    &mut self,
    path: &Path,
    theme: Option<&Path>,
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
    self.folders.extend(parent.map(Path::to_path_buf));
    self.folders.extend(
      resolved_parent
        .reject(|target| Some(*target) == parent)
        .map(Path::to_path_buf),
    );

    let extra = theme
      .and_then(Path::parent)
      .reject(|directory| self.folders.iter().any(|folder| folder == *directory));
    self.folders.extend(extra.map(Path::to_path_buf));

    run_shared(refresh(&self.folders), &self.directories)
  }

  fn changed(
    &mut self,
    path: &Path,
    theme: Option<&Path>,
    files: &mut impl filesystem::FileSystem,
  ) -> io::Result<Change> {
    let notice = run_shared(changed(&self.folders), &self.directories)?;
    let watched = [Some(path), theme, self.resolved_file.as_deref()];
    let Ok(change) = Change::from_notice(notice, watched);

    match change {
      Change::Pending => {
        let Ok(()) = self.refresh(path, theme, files);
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
mod theme_tests {
  use super::*;

  #[test]
  fn changes_to_the_theme_are_relevant_even_with_an_explicit_configuration() {
    let config = Path::new("/settings/compositor.json");
    let theme = Path::new("/user/console/color-theme");
    let unrelated = Path::new("/user/console/keyboard");
    let watched = [Some(config), Some(theme), None];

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
