//! One event node, opened, and what it says about itself.
//!
//! What a device is -- its name, where it is plugged in, who made it and what
//! it can send -- is asked once, when it is opened, because none of it changes
//! while the node is held and every caller wants it before anything else. What
//! does change is where each axis is, so that is asked when it is wanted.
//!
//! A name or a physical path the kernel holds as an empty string is no name
//! or path at all, which is what a device made through uinput without one
//! answers, and is the same answer as one it never set.
//! An undecodable name or path is also unavailable to the textual API.
//!
//! A node that will not open is not in the list of every node, whatever the
//! reason: most of `/dev/input` belongs to root, and a program that can only
//! read the pad is not told about the lid switch. A reader follows the
//! descriptor’s mode. Polling callers set `nonblocking` before reading.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_iteration::reject::*;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};

use console_core_never::Never;

use crate::directory::{InputDirectory, ReadMode};
use crate::kernel::{self, AbsInfo, Capability, Description, Grab, InputId};
use crate::{EMPTY_BATCH, Effect, Service};
use console_input_event_devices::codes::{
  AbsoluteAxisCode, ForceFeedbackCode, MiscCode, PropType, RelativeAxisCode,
};
use console_input_event_devices::event::{InputEvent, TimedEvent, events, timed_events};
use console_input_event_devices::keys::KeyCode;
use console_input_event_devices::touches::TouchSlotValues;

pub const INPUT: &str = "/dev/input";

pub(crate) const NODE: &[u8] = b"event";

const BYTE: u16 = 8;

#[derive(Debug)]
pub struct Device {
  pub path: PathBuf,
  pub name: Option<String>,
  pub physical_path: Option<String>,
  pub id: InputId,
  pub keys: Vec<KeyCode>,
  pub relative_axes: Vec<RelativeAxisCode>,
  pub absolute_axes: Vec<AbsoluteAxisCode>,
  pub miscellaneous: Vec<MiscCode>,
  pub force_feedback: Vec<ForceFeedbackCode>,
  pub properties: Vec<PropType>,
  file: File,
}

impl Device {
  #[doc = "Read capabilities from an event node opened by the session broker."]
  pub fn from_session(path: &Path, descriptor: OwnedFd) -> io::Result<Self> {
    Self::describe(path, File::from(descriptor))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn open<ServiceProvider: Service>(
    path: &Path,
  ) -> impl Effect<Device, io::Error, ServiceProvider> {
    move |service: &mut ServiceProvider| service.open(path)
  }

  pub(super) fn open_native(path: &Path) -> io::Result<Device> {
    let name = path
      .parent()
      .zip(path.file_name())
      .reject(|(parent, name)| {
        !matches!(
          (
            *parent == Path::new(INPUT),
            name.as_encoded_bytes().starts_with(NODE)
          ),
          (true, true)
        )
      })
      .map(|(_, name)| name)
      .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let directory = InputDirectory::grant()?;
    let file = directory.read_node(name, ReadMode::Blocking)?;

    Self::describe(path, file)
  }

  pub(crate) fn describe(path: &Path, file: File) -> io::Result<Device> {
    let id = kernel::identity(file.as_fd())?;
    let keys = bits(&file, Capability::Keys)?;
    let relative_axes = bits(&file, Capability::RelativeAxes)?;
    let absolute_axes = bits(&file, Capability::AbsoluteAxes)?;
    let miscellaneous = bits(&file, Capability::Miscellaneous)?;
    let force_feedback = bits(&file, Capability::ForceFeedback)?;
    let properties = bits(&file, Capability::Properties)?;
    let Ok(name) = text(&file, Description::Name);
    let Ok(physical_path) = text(&file, Description::PhysicalPath);

    Ok(Device {
      path: path.to_path_buf(),
      name,
      physical_path,
      id,
      keys: keys.into_iter().map(KeyCode).collect(),
      relative_axes: relative_axes.into_iter().map(RelativeAxisCode).collect(),
      absolute_axes: absolute_axes.into_iter().map(AbsoluteAxisCode).collect(),
      miscellaneous: miscellaneous.into_iter().map(MiscCode).collect(),
      force_feedback: force_feedback.into_iter().map(ForceFeedbackCode).collect(),
      properties: properties.into_iter().map(PropType).collect(),
      file,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn every<ServiceProvider: Service>() -> impl Effect<Vec<Device>, Never, ServiceProvider> {
    ServiceProvider::devices
  }

  pub(super) fn enumerate() -> Result<Vec<Device>, Never> {
    let directory = match InputDirectory::grant() {
      Ok(granted) => granted,
      Err(_no_input_devices) => return Ok(Vec::new()),
    };
    Self::enumerate_with_directory(&directory)
  }

  fn enumerate_with_directory(directory: &InputDirectory) -> Result<Vec<Device>, Never> {
    let mut names = match directory.nodes() {
      Ok(names) => names,
      Err(_cannot_list_devices) => return Ok(Vec::new()),
    };
    names.sort();

    Ok(
      names
        .iter()
        .flat_map(|name| {
          let opened = directory
            .read_node(name.as_ref(), ReadMode::Blocking)
            .and_then(|file| Self::describe(&Path::new(INPUT).join(name), file));

          match opened {
            Ok(device) => Some(device),
            Err(_would_not_open) => None,
          }
        })
        .collect(),
    )
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn absolute<'dependency>()
  -> impl Effect<Vec<(AbsoluteAxisCode, AbsInfo)>, io::Error, &'dependency Self> {
    |device: &mut &'dependency Self| device.read_axes()
  }

  fn read_axes(&self) -> io::Result<Vec<(AbsoluteAxisCode, AbsInfo)>> {
    let mut every = Vec::new();

    for axis in &self.absolute_axes {
      let information = kernel::absolute(self.file.as_fd(), *axis)?;
      every.push((*axis, information));
    }

    Ok(every)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn touch_slots<'dependency>(
    axis: AbsoluteAxisCode,
  ) -> impl Effect<TouchSlotValues, io::Error, &'dependency Self> {
    move |device: &mut &'dependency Self| kernel::touch_slots(device.as_fd(), axis)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn grab<'dependency>() -> impl Effect<(), io::Error, &'dependency Self> {
    |device: &mut &'dependency Self| kernel::grab(device.file.as_fd(), Grab::Take)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn ungrab<'dependency>() -> impl Effect<(), io::Error, &'dependency Self> {
    |device: &mut &'dependency Self| kernel::grab(device.file.as_fd(), Grab::Release)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn nonblocking<'dependency>() -> impl Effect<(), io::Error, &'dependency Self> {
    |device: &mut &'dependency Self| device.enable_nonblocking()
  }

  fn enable_nonblocking(&self) -> io::Result<()> {
    let flags = rustix::fs::fcntl_getfl(&self.file)?;
    rustix::fs::fcntl_setfl(&self.file, flags | rustix::fs::OFlags::NONBLOCK)?;

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn read_events() -> impl Effect<Vec<InputEvent>, io::Error, Self> {
    |device: &mut Self| device.read_batch(events)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn read_timed_events() -> impl Effect<Vec<TimedEvent>, io::Error, Self> {
    |device: &mut Self| {
      device.read_batch(|bytes| {
        let Ok(samples) = timed_events(bytes);
        Ok(samples.collect())
      })
    }
  }

  fn read_batch<Event>(
    &mut self,
    decode: fn(&[u8]) -> Result<Vec<Event>, Never>,
  ) -> io::Result<Vec<Event>> {
    let mut buffer = EMPTY_BATCH;
    let reading = self
      .file
      .read(&mut buffer)
      .map(|long| buffer.get(..long).map(decode));
    let read = reading?;

    match read {
      Some(Ok(read_2)) => Ok(read_2),
      None => Ok(Vec::new()),
    }
  }
}

impl AsRawFd for Device {
  #[cfg_attr(
    dylint_lib = "explicit090_no_raw_descriptor",
    expect(
      explicit090_no_raw_descriptor,
      reason = "the public AsRawFd implementation lends the number required by legacy callers while Device keeps ownership"
    )
  )]
  fn as_raw_fd(&self) -> RawFd {
    self.file.as_raw_fd()
  }
}

impl AsFd for Device {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.file.as_fd()
  }
}

fn text(file: &File, field: Description) -> Result<Option<String>, Never> {
  let bytes = match kernel::text(file.as_fd(), field) {
    Ok(bytes) => bytes,
    Err(_description_unavailable) => return Ok(None),
  };
  let said = match bytes.split(|byte| *byte == 0).next() {
    Some([]) | None => return Ok(None),
    Some(said) => said,
  };

  text_from_utf(said)
}

fn text_from_utf(said: &[u8]) -> Result<Option<String>, Never> {
  Ok(match std::str::from_utf8(said) {
    Ok(text) => Some(text.to_owned()),
    Err(_description_is_not_utf8) => None,
  })
}

fn bits(file: &File, what: Capability) -> io::Result<Vec<u16>> {
  let buffer = kernel::bits(file.as_fd(), what)?;

  let Ok(set) = set_in(&buffer);

  Ok(set)
}

fn set_in(bytes: &[u8]) -> Result<Vec<u16>, Never> {
  Ok(
    (0_u16..)
      .zip(bytes)
      .flat_map(|(at, byte)| {
        (0..BYTE).flat_map(move |bit| match byte & 1_u8.wrapping_shl(u32::from(bit)) {
          0 => None,
          _ => Some(at.within_limits_multiply(BYTE).within_limits_add(bit)),
        })
      })
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  #[test]
  fn a_bit_is_the_code_it_stands_at() {
    let Ok(set) = set_in(&[0b0000_0101, 0, 0b1000_0000]);

    assert_eq!(set, vec![0, 2, 23]);
  }

  #[test]
  fn the_pad_s_first_button_is_found_where_the_kernel_puts_it() -> Result<(), Box<dyn Error>> {
    let mut bytes = vec![0_u8; 96];

    let Ok(at) = console_core_number_conversion::index(KeyCode::BTN_SOUTH.0.div_euclid(8));

    match bytes.get_mut(at) {
      Some(byte) => *byte = 1,
      None => {
        return Err(Box::from(
          "the pad's first button is past the last of the bits",
        ));
      }
    }

    let Ok(set) = set_in(&bytes);

    assert_eq!(set, vec![KeyCode::BTN_SOUTH.0]);

    Ok(())
  }
}
