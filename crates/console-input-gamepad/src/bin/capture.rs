//! Write down what an input device is, so somewhere else can pretend to be it.
//!
//! Run on the Legion Go. Every device the controller daemon looks for is dumped
//! as JSON, and `console-input-gamepad` builds a device from that JSON through
//! uinput. What the daemon then finds is the same shape as the real thing: the
//! same name, the same axes, the same ranges, and no physical location, which
//! is the one difference between a real pad and the one InputPlumber
//! publishes.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::process::ExitCode;

use console_core_never::Never;
use console_input_event_devices::AbsoluteAxisCode;
use console_input_gamepad::capture::{Axis, Capabilities, Descriptor, ROLES, role_of};
use console_input_gamepad::finding;
use console_operating_system::input::Device;
use console_operating_system::input::{LocalInput, run_shared};

#[derive(Debug)]
struct Unread(std::io::Error);

impl std::fmt::Display for Unread {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(to, "its axes would not be read: {}", self.0)
  }
}

impl std::error::Error for Unread {}

fn sorted(mut every: Vec<u16>) -> Result<Vec<u16>, Never> {
  every.sort_unstable();

  Ok(every)
}

fn describe(device: &Device) -> Result<Descriptor, Unread> {
  let id = device.id;
  let axes = run_shared(Device::absolute(), device).map_err(Unread)?;
  let mut absolute: Vec<Axis> = axes
    .into_iter()
    .map(|(AbsoluteAxisCode(code), information)| Axis {
      code,
      flat: information.flat,
      fuzz: information.fuzz,
      maximum: information.maximum,
      minimum: information.minimum,
      resolution: information.resolution,
    })
    .collect();
  absolute.sort_unstable_by_key(|axis| axis.code);

  let Ok(force_feedback) = sorted(
    device
      .force_feedback
      .iter()
      .map(|effect| effect.0)
      .collect(),
  );
  let Ok(key) = sorted(device.keys.iter().map(|key| key.0).collect());
  let Ok(miscellaneous) = sorted(
    device
      .miscellaneous
      .iter()
      .map(|miscellaneous| miscellaneous.0)
      .collect(),
  );
  let Ok(relative) = sorted(device.relative_axes.iter().map(|axis| axis.0).collect());
  let Ok(properties) = sorted(
    device
      .properties
      .iter()
      .map(|property| property.0)
      .collect(),
  );

  Ok(Descriptor {
    bustype: id.bus.0,
    capabilities: Capabilities {
      absolute,
      force_feedback,
      key,
      miscellaneous,
      relative,
    },
    name: {
      let Ok(name) = finding::device_name(device);

      name
    },
    phys: {
      let Ok(phys) = finding::physical_path(device);

      phys
    },
    product: id.product,
    properties,
    uniq: String::new(),
    vendor: id.vendor,
    version: id.version,
  })
}

#[derive(Default)]
struct Capture {
  found: BTreeMap<&'static str, Descriptor>,
}

impl Capture {
  fn observe(
    &mut self,
    name: &str,
    read: impl FnOnce() -> Result<Descriptor, Unread>,
  ) -> Result<(), Unread> {
    let Ok(candidate) = role_of(name);
    let role = match candidate {
      Some(found) => found,
      None => return Ok(()),
    };

    match self.found.entry(role) {
      Entry::Occupied(_) => {}
      Entry::Vacant(slot) => {
        let device = read()?;
        slot.insert(device);
      }
    }

    Ok(())
  }

  fn finish(mut self) -> Result<(Vec<Descriptor>, Vec<&'static str>), Never> {
    let mut present = Vec::new();
    let mut missing = Vec::new();

    for (name, role) in ROLES {
      match self.found.remove(role) {
        Some(device) => present.push(device),
        None => missing.push(name),
      }
    }

    Ok((present, missing))
  }
}

fn main() -> ExitCode {
  let mut capture = Capture::default();
  let Ok(every) = LocalInput::run(Device::every());

  for device in every {
    let Ok(name) = finding::device_name(&device);

    match capture.observe(&name, || describe(&device)) {
      Ok(()) => {}
      Err(why) => {
        eprintln!("{name} would not be read: {why}");
        return ExitCode::FAILURE;
      }
    }
  }

  match print_capture(capture) {
    Ok(status) => status,
    Err(fault) => {
      eprintln!("the capture would not write: {fault}");
      ExitCode::FAILURE
    }
  }
}

fn print_capture(capture: Capture) -> Result<ExitCode, serde_json::Error> {
  let Ok((written, missing)) = capture.finish();

  let status = match missing.as_slice() {
    [] => ExitCode::SUCCESS,
    [_, ..] => {
      eprintln!("not present: {}", missing.join(", "));
      ExitCode::FAILURE
    }
  };
  let said = serde_json::to_string_pretty(&written)?;
  println!("{said}");
  Ok(status)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_input_gamepad::capture::load_capture;

  fn unavailable() -> Result<Descriptor, Unread> {
    Err(Unread(std::io::Error::other("disconnected")))
  }

  #[test]
  fn a_failed_read_leaves_the_role_open_and_only_the_first_success_claims_it()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut capture = Capture::default();
    let mut devices = load_capture()?;
    let pad = devices.remove("pad").ok_or("no pad in capture")?;
    let name = pad.name.clone();
    capture.observe("unrelated device", unavailable)?;
    assert!(matches!(
      capture.observe(&name, unavailable),
      Err(Unread(_))
    ));
    capture.observe(&name, || Ok(pad.clone()))?;
    capture.observe(&name, unavailable)?;
    let Ok((present, missing)) = capture.finish();
    assert_eq!(present, [pad]);
    assert_eq!(missing.len(), 3);
    Ok(())
  }
}
