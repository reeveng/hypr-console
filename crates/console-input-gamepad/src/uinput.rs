//! The captured devices, made again through uinput.
//!
//! The other half of `world`. Where that one exists inside a test, these are
//! real input devices for as long as the program runs: the desktop in front of
//! you is reading them, and `press a` clicks whatever the pointer is on.

use console_core_never::Never;
use console_input_event_devices::{
  AbsoluteAxisCode, BusType, EventType, InputEvent, KeyCode, MiscCode, PropType, RelativeAxisCode,
};
use console_operating_system::input::{AbsInfo, InputId, Setup, VirtualDevice};
use console_operating_system::input::{LocalInput, run_shared};
use std::collections::BTreeMap;

use crate::GamepadError;
use crate::capture::Descriptor;
use crate::devices::{Has, Sink};

struct Made {
  device: VirtualDevice,
  path: Option<String>,
  frame: Vec<InputEvent>,
}

pub struct Uinput {
  made: BTreeMap<String, Made>,
}

impl Uinput {
  pub fn of(descriptors: &BTreeMap<String, Descriptor>) -> Result<Self, GamepadError> {
    descriptors
      .iter()
      .map(|(role, descriptor)| built(descriptor).map(|made| (role.clone(), made)))
      .collect::<Result<BTreeMap<String, Made>, GamepadError>>()
      .map(|made| Uinput { made })
  }
}

fn built(descriptor: &Descriptor) -> Result<Made, GamepadError> {
  let setup = Setup {
    name: descriptor.name.clone(),
    id: InputId {
      bus: BusType(descriptor.bustype),
      vendor: descriptor.vendor,
      product: descriptor.product,
      version: descriptor.version,
    },
    physical_path: match descriptor.phys.len() {
      0 => None,
      1.. => Some(descriptor.phys.clone()),
    },
    keys: descriptor
      .capabilities
      .key
      .iter()
      .map(|code| KeyCode(*code))
      .collect(),
    relative_axes: descriptor
      .capabilities
      .relative
      .iter()
      .map(|code| RelativeAxisCode(*code))
      .collect(),
    absolute_axes: descriptor
      .capabilities
      .absolute
      .iter()
      .map(|axis| {
        let information = AbsInfo {
          value: 0,
          minimum: axis.minimum,
          maximum: axis.maximum,
          fuzz: axis.fuzz,
          flat: axis.flat,
          resolution: axis.resolution,
        };

        (AbsoluteAxisCode(axis.code), information)
      })
      .collect(),
    miscellaneous: descriptor
      .capabilities
      .miscellaneous
      .iter()
      .map(|code| MiscCode(*code))
      .collect(),
    properties: descriptor
      .properties
      .iter()
      .map(|code| PropType(*code))
      .collect(),
  };
  let device = LocalInput::run(VirtualDevice::create(&setup)).map_err(GamepadError::Device)?;
  let nodes = run_shared(VirtualDevice::nodes(), &device).map_err(GamepadError::ListNodes)?;
  let path = nodes.first().map(|node| node.display().to_string());

  Ok(Made {
    device,
    path,
    frame: Vec::new(),
  })
}

impl Sink for Uinput {
  fn path(&self, role: &str) -> Option<String> {
    self.made.get(role).and_then(|made| made.path.clone())
  }

  fn has(&self, role: &str) -> Has {
    Has::from(self.made.get(role))
  }

  fn write(&mut self, role: &str, kind: EventType, code: u16, value: i32) {
    match self.made.get_mut(role) {
      Some(made) => made.frame.push(InputEvent { kind, code, value }),
      None => {}
    }
  }

  fn syn(&mut self, role: &str) {
    match self.made.get_mut(role) {
      Some(made) => {
        let Ok(()) = made.flush(role);
      }
      None => {}
    }
  }

  fn close(&mut self) {
    self.made.clear();
  }
}

impl Made {
  fn flush(&mut self, role: &str) -> Result<(), Never> {
    let frame = std::mem::take(&mut self.frame);

    match frame.as_slice() {
      [] => return Ok(()),
      [_, ..] => {}
    }

    match console_operating_system::Effect::run(VirtualDevice::emit(&frame), &mut self.device) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("could not emit a frame for {role}: {fault}"),
    }

    Ok(())
  }
}
