//! The layer that talks to the machine: an input device, taken and handed back.
//! DeviceKind device is which is not decided here. `console_input_gamepad::finding`
//! is the one place that says the pad to read is the one InputPlumber made
//! rather than the one someone is holding, and the daemon applies exactly that
//! rule -- so a claim that went looking on its own could take a different
//! device than the daemon reads, which is the fault this crate exists to stop,
//! arrived at from inside.

use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::{AsFd, BorrowedFd};

use console_core_never::Never;
use console_core_words::Words;
use console_input_event_devices::{AbsoluteAxisCode, InputEvent};
use console_input_gamepad::finding::{self, DeviceInfo};
use console_operating_system::input::Device;
use console_operating_system::input::{LocalInput, run_shared};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Words)]
pub enum DeviceKind {
  #[words(said = "gamepad")]
  Pad,
  #[words(said = "keyboard")]
  Keys,
  #[words(said = "a keyboard someone plugged in")]
  Typing,
  #[words(said = "touchpad")]
  Touch,
}

impl DeviceKind {
  fn among(self, said: &[DeviceInfo]) -> Result<Vec<&DeviceInfo>, Never> {
    let one = match self {
      DeviceKind::Pad => {
        let Ok(found) = finding::gamepad(said);

        found
      }
      DeviceKind::Keys => {
        let Ok(found) = finding::keyboard(said);

        found
      }
      DeviceKind::Typing => return finding::keyboards(said),
      DeviceKind::Touch => {
        let Ok(found) = finding::touchpad(said);

        found
      }
    };

    Ok(one.into_iter().collect())
  }
}

pub type Spans = Vec<(AbsoluteAxisCode, (i32, i32))>;

pub const CONTROLLER: [DeviceKind; 2] = [DeviceKind::Pad, DeviceKind::Keys];

pub const EVERYTHING_PRESSED: [DeviceKind; 3] =
  [DeviceKind::Pad, DeviceKind::Keys, DeviceKind::Typing];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimError {
  NothingToTake,
  HeldElsewhere { path: String, why: String },
  Failed { path: String, why: String },
}

impl ClaimError {
  pub fn message(&self) -> Result<String, Never> {
    Ok(match self {
      ClaimError::NothingToTake => {
        "nothing to read: none of these devices is on this machine".to_string()
      }
      ClaimError::HeldElsewhere { path, why } => {
        format!("{path}: something else has the input ({why})")
      }
      ClaimError::Failed { path, why } => format!("{path}: {why}"),
    })
  }
}

struct Claimed {
  path: String,
  which: DeviceKind,
  device: Device,
}

pub struct Claim {
  held: Vec<Claimed>,
}

enum Selection {
  Found,
  Absent,
}

impl From<bool> for Selection {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Found,
      false => Self::Absent,
    }
  }
}

fn index_wanted(
  wanted: &[DeviceKind],
  said: &[DeviceInfo],
) -> Result<BTreeMap<String, DeviceKind>, Never> {
  let mut found: BTreeMap<String, DeviceKind> = BTreeMap::new();

  for which in wanted {
    let Ok(among) = which.among(said);

    for says in among {
      let _ = found.entry(says.path.clone()).or_insert(*which);
    }
  }

  Ok(found)
}

fn hold_found(
  seen: Vec<(String, Device)>,
  found: &BTreeMap<String, DeviceKind>,
) -> Result<Vec<Claimed>, ClaimError> {
  let mut held = Vec::new();

  for (path, device) in seen {
    let asked = found.get(&path).copied();

    let which = match asked {
      Some(which) => which,
      None => continue,
    };

    let taken = take(path, which, device)?;

    held.push(taken);
  }

  Ok(held)
}

impl Claim {
  pub fn of(wanted: &[DeviceKind]) -> Result<Claim, ClaimError> {
    let Ok(every) = LocalInput::run(Device::every());
    let seen: Vec<(String, Device)> = every
      .into_iter()
      .map(|device| (device.path.display().to_string(), device))
      .collect();
    let said: Vec<DeviceInfo> = seen
      .iter()
      .map(|(path, device)| {
        let Ok(says) = finding::describe(path, device);

        says
      })
      .collect();
    let Ok(found) = index_wanted(wanted, &said);

    match Selection::from(!found.is_empty()) {
      Selection::Absent => return Err(ClaimError::NothingToTake),
      Selection::Found => {}
    }

    let held = hold_found(seen, &found)?;

    Ok(Claim { held })
  }

  pub fn devices(&self) -> Result<Vec<(DeviceKind, &str)>, Never> {
    Ok(
      self
        .held
        .iter()
        .map(|taken| (taken.which, taken.path.as_str()))
        .collect(),
    )
  }

  pub fn descriptors(&self) -> Result<Vec<BorrowedFd<'_>>, Never> {
    Ok(self.held.iter().map(|taken| taken.device.as_fd()).collect())
  }

  pub fn spans(&self, which: DeviceKind) -> Result<Spans, ClaimError> {
    let mut spans = Spans::new();

    for taken in self.held.iter().reject(|taken| taken.which != which) {
      let told = match run_shared(Device::absolute(), &taken.device) {
        Ok(told) => told,
        Err(fault) => {
          return Err(ClaimError::Failed {
            path: taken.path.clone(),
            why: format!("it would not say what its sticks run between: {fault}"),
          });
        }
      };

      spans.extend(
        told
          .into_iter()
          .map(|(axis, information)| (axis, (information.minimum, information.maximum))),
      );
    }

    Ok(spans)
  }

  pub fn receive(&mut self) -> Result<Received, Never> {
    let mut heard = Received::default();

    let mut lost: Vec<String> = Vec::new();

    for taken in &mut self.held {
      match console_operating_system::Effect::run(Device::read_events(), &mut taken.device) {
        Ok(arrived) => heard
          .events
          .extend(arrived.into_iter().map(|event| (taken.which, event))),
        Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::WouldBlock) {
          ::core::cmp::Ordering::Equal => {}
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
            heard.unplugged.push(taken.which);
            lost.push(taken.path.clone());
          }
        },
      }
    }

    let gone: BTreeSet<&str> = lost.iter().map(String::as_str).collect();
    self
      .held
      .retain(|taken| !gone.contains(taken.path.as_str()));

    Ok(heard)
  }
}

impl Drop for Claim {
  fn drop(&mut self) {
    for taken in &mut self.held {
      #[cfg_attr(
        dylint_lib = "explicit060_no_reasonless_discard",
        expect(
          explicit060_no_reasonless_discard,
          reason = "drop cannot report a failed ungrab; the owned device descriptor is closed immediately afterward"
        )
      )]
      let _ = run_shared(Device::ungrab(), &taken.device);
    }
  }
}

#[derive(Debug, Default)]
pub struct Received {
  pub events: Vec<(DeviceKind, InputEvent)>,
  pub unplugged: Vec<DeviceKind>,
}

fn take(path: String, which: DeviceKind, device: Device) -> Result<Claimed, ClaimError> {
  match run_shared(Device::nonblocking(), &device) {
    Ok(()) => {}
    Err(fault) => {
      return Err(ClaimError::Failed {
        path,
        why: format!("it will not read without blocking: {fault}"),
      });
    }
  }

  match run_shared(Device::grab(), &device) {
    Ok(()) => Ok(Claimed {
      path,
      which,
      device,
    }),
    Err(fault) => Err(ClaimError::HeldElsewhere {
      path,
      why: fault.to_string(),
    }),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_controller_is_both_of_the_devices_a_button_arrives_on() {
    assert_eq!(CONTROLLER, [DeviceKind::Pad, DeviceKind::Keys]);
    assert!(
      !CONTROLLER.contains(&DeviceKind::Touch),
      "a finger is not a button"
    );
  }

  #[test]
  fn every_device_says_what_it_is_in_words() {
    for which in [
      DeviceKind::Pad,
      DeviceKind::Keys,
      DeviceKind::Typing,
      DeviceKind::Touch,
    ] {
      let Ok(said) = which.said();

      assert!(!said.is_empty(), "{which:?} has no name to complain in");
    }
  }

  #[test]
  fn a_refusal_says_which_it_was_in_words() {
    let elsewhere = ClaimError::HeldElsewhere {
      path: "/dev/input/event5".to_string(),
      why: "Device or resource busy".to_string(),
    };
    let Ok(said) = elsewhere.message();
    let Ok(nothing) = ClaimError::NothingToTake.message();

    assert!(said.contains("something else has the input"));
    assert!(said.contains("event5"), "and which device it was");
    assert!(nothing.contains("nothing to read"));
  }
}
