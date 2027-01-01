//! Decode and validate the versioned compositor configuration before installation.
#![forbid(unsafe_code)]

mod appearance;
mod binding_spec;
mod hardware;
mod keybindings;
mod preferences;
mod signal;

pub use preferences::{HARDWARE, Hardware, HardwareSchema};
pub use signal::{ADAPTIVE_SYNC, HDR};
pub use appearance::{BorderColor, TilingAppearance};
use binding_spec::RequestedBinding;
pub use binding_spec::{InvalidBinding, parsed_bindings};
use console_compositor_core::input::FocusPolicy;
use console_compositor_core::output::{DisplayScale, InvalidScale, ModePreference};
use console_core_computer_concepts::Equality;
use console_core_display_modes::{OutputPreference, OutputSettings};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_screen_orientation::Transform;
pub use keybindings::{
  Binding, Bindings, DesktopAction, Navigation, Target, default_bindings, modifier_for,
};
use serde::Deserialize;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io;

const VERSION: u16 = 1;
pub const MAX_FILE_BYTES: u32 = 128 * 1024;
pub const MAX_PENDING_SCRIPTS: u64 = 64;

#[derive(PartialEq, Eq)]
pub enum TouchscreenRoute {
  Output(String),
  Disabled,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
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

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct VirtualOutput {
  pub width: u32,
  pub height: u32,
}

#[derive(Clone, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct OutputDocument {
  #[serde(skip_serializing_if = "Option::is_none")]
  mirror: Option<String>,
  #[serde(default, skip_serializing_if = "signal::unchanged")]
  #[serde(with = "signal::Settings")]
  signal: console_core_display_modes::SignalSettings,
  #[serde(skip_serializing_if = "Option::is_none")]
  scale_percent: Option<u16>,
  #[serde(skip_serializing_if = "Option::is_none")]
  transform: Option<i64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  position: Option<OutputPosition>,
  #[serde(skip_serializing_if = "Option::is_none")]
  mode: Option<OutputModeDocument>,
}

#[derive(Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct OutputPosition {
  x: i32,
  y: i32,
}

#[derive(Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct OutputModeDocument {
  width: u32,
  height: u32,
  #[serde(skip_serializing_if = "Option::is_none")]
  refresh_millihertz: Option<u32>,
}

impl OutputModeDocument {
  fn compile(self, name: &str) -> io::Result<ModePreference> {
    use console_compositor_buffers::MAX_SIDE;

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
    use console_compositor_buffers::MAX_SIDE;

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
      match (name.trim(), program.trim()) {
        ("", _) | (_, "") => return Err(invalid()),
        _ => {}
      }

      for field in [&name, &program].into_iter().chain(&args) {
        match field.find('\0') {
          Some(_) => return Err(invalid()),
          None => {}
        }
      }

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
pub struct Settings {
  pub focus_policy: FocusPolicy,
  pub tiling: TilingAppearance,
  pub window_rules: Vec<console_compositor_commands::window::Rule>,
  pub outputs: OutputSettings,
  pub touchscreens: BTreeMap<String, TouchscreenRoute>,
  pub virtual_outputs: Vec<Size<u32>>,
  pub bindings: Option<Bindings>,
  pub scripts: Scripts,
  pub on_start: Vec<ScriptId>,
  pub on_reload: Vec<ScriptId>,
}

impl Settings {
  pub fn decode(bytes: &[u8]) -> io::Result<Self> {
    let Ok(length) = fixed_index(bytes.len());
    match length.cmp(&u64::from(MAX_FILE_BYTES)) {
      Ordering::Greater => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          "compositor configuration too large",
        ));
      }
      Ordering::Equal | Ordering::Less => {}
    }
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
        match (device.trim(), output.as_deref().map(str::trim)) {
          ("", _) | (_, Some("")) => {
            return Err(io::Error::new(
              io::ErrorKind::InvalidData,
              "touchscreen and output names must be nonempty",
            ));
          }
          _ => {}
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
) -> io::Result<(console_core_display_modes::HardwareSettings, DisplayScale)> {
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_decoder_accepts_exactly_the_file_budget_and_refuses_one_byte_more() -> io::Result<()> {
    let Ok(limit) = index(MAX_FILE_BYTES);
    let mut document = br#"{"version":1}"#.to_vec();
    document.resize(limit, b' ');
    let _settings = Settings::decode(&document)?;
    document.push(b' ');
    assert!(
      matches!(Settings::decode(&document), Err(fault) if fault.kind() == io::ErrorKind::InvalidData)
    );
    Ok(())
  }
}
