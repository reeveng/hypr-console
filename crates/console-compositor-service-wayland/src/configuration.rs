//! Versioned desktop configuration and its application at startup and reload.

use crate::binding_spec::{RequestedBinding, parsed_bindings};
use crate::desktop::output::{OutputPreference, OutputSettings};
use crate::desktop::touch::TouchscreenRoute;
use crate::desktop::{Bindings, Desktop, TilingAppearance, default_bindings};
use console_compositor_core::input::FocusPolicy;
use console_compositor_core::output::{DisplayScale, InvalidScale, ModePreference};
use console_core_atomic_writes::{Effect, Reader, filesystem, read_bounded_bytes, run_shared};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_places::{Base, LocalPlaces};
use console_core_screen_orientation::Transform;
use console_operating_system_file_watching::{
  DirectoryWatches, FileInvalidation, changed, open, refresh,
};
use console_operating_system_file_watching_local::Directories;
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
      let invalid = name.trim().is_empty()
        || name.contains('\0')
        || program.trim().is_empty()
        || program.contains('\0')
        || args.iter().any(|arg| arg.contains('\0'));

      (!invalid).then_some(()).ok_or_else(|| {
        io::Error::new(
          io::ErrorKind::InvalidData,
          format!("invalid name, program, or arguments for script {name:?}"),
        )
      })?;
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
        match Equality::from(
          device.trim().is_empty()
            || output.as_deref().is_some_and(|name| name.trim().is_empty()),
        ) {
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
  let hardware = hardware::compile(additional_cards, &requested)?;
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

pub struct Configuration {
  source: Source,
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
    let watch = match location {
      Some(path) => match open().run(watches) {
        Ok(directories) => {
          let Ok(watch) = Watch::new(directories, path, files);

          Some(watch)
        }
        Err(fault) => {
          console_core_logging::warn!(
            "compositor: could not watch configuration for edits: {fault}"
          );

          None
        }
      },
      None => None,
    };
    let observed = source.read(files)?;
    let settings = source.decode(&observed)?;
    virtual_displays.validate(&settings.virtual_outputs)?;
    let configuration = Self {
      source,
      observed,
      scripts: settings.scripts,
      virtual_outputs: settings.virtual_outputs,
      virtual_displays,
      watch,
    };

    Ok(Loaded {
      configuration,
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

    self.install(desktop, observed)
  }

  pub fn reload_if_changed(
    &mut self,
    desktop: &mut Desktop,
    files: &mut (impl Reader + filesystem::FileSystem),
  ) -> io::Result<()> {
    let Ok(location) = self.source.path();
    let change = match (&mut self.watch, location) {
      (Some(watch), Some(path)) => watch.changed(path, files),
      (Some(_), None) | (None, _) => Ok(Change::None),
    }?;

    match change {
      Change::None => return Ok(()),
      Change::Pending => {}
    }

    let latest = self.source.read(files)?;

    match (latest != self.observed).then_some(latest) {
      Some(updated) => self.install(desktop, updated),
      None => Ok(()),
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

struct Watch {
  directories: Directories,
  folders: Vec<PathBuf>,
  resolved_file: Option<PathBuf>,
}

impl Watch {
  fn new(
    directories: Directories,
    path: &Path,
    files: &mut impl filesystem::FileSystem,
  ) -> Result<Self, Never> {
    let mut watch = Self {
      directories,
      folders: Vec::new(),
      resolved_file: None,
    };
    let Ok(()) = watch.refresh(path, files);

    Ok(watch)
  }

  fn refresh(
    &mut self,
    path: &Path,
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
        .filter(|target| Some(*target) != parent)
        .map(Path::to_path_buf),
    );

    run_shared(refresh(&self.folders), &self.directories)
  }

  fn changed(
    &mut self,
    path: &Path,
    files: &mut impl filesystem::FileSystem,
  ) -> io::Result<Change> {
    let notice = run_shared(changed(&self.folders), &self.directories)?;
    let change = match notice {
      Some(FileInvalidation::Modified(entry)) => {
        let changed = Path::new(OsStr::from_bytes(entry.as_ref()));
        let relevant = path.starts_with(changed)
          || self
            .resolved_file
            .as_ref()
            .is_some_and(|resolved| resolved.starts_with(changed));

        match relevant.then_some(Change::Pending) {
          Some(pending) => pending,
          None => Change::None,
        }
      }
      Some(FileInvalidation::Rescan) => Change::Pending,
      None => Change::None,
    };

    match change {
      Change::Pending => {
        let Ok(()) = self.refresh(path, files);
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
