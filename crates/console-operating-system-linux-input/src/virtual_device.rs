//! A device made through uinput, for as long as it is held.
//!
//! What it is is said in one `Setup` and made in one call, so a device is
//! either wholly what was asked for or not there at all: every step is a
//! request to the kernel and any of them can be refused, and the one that was
//! is named in what comes back. Letting go of it takes it off the machine,
//! because closing the file is what uinput hears as the device going.
//!
//! Every batch that is sent ends in a report, which is where the kernel
//! decides the events before it happened at once.

use console_core_iteration::reject::*;
use std::ffi::{OsStr, c_char};
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use console_core_number_conversion::index;
use console_operating_system_files_local::read_directory;
use console_operating_system_files_local::transactions::open_nonblocking_read_write;

use crate::device::{INPUT, NODE};
use crate::kernel::{self, AbsInfo, AbsoluteSetup, InputId, UinputCode};
use console_input_event_devices::codes::{
  AbsoluteAxisCode, EventType, MiscCode, PropType, RelativeAxisCode,
};
use console_input_event_devices::event::InputEvent;
use console_input_event_devices::keys::KeyCode;

const UINPUT: &str = "/dev/uinput";

const VIRTUAL: &str = "/sys/devices/virtual/input";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setup {
  pub name: String,
  pub id: InputId,
  pub physical_path: Option<String>,
  pub keys: Vec<KeyCode>,
  pub relative_axes: Vec<RelativeAxisCode>,
  pub absolute_axes: Vec<(AbsoluteAxisCode, AbsInfo)>,
  pub miscellaneous: Vec<MiscCode>,
  pub properties: Vec<PropType>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  Kinds,
  Keys,
  RelativeAxes,
  AbsoluteAxes,
  Miscellaneous,
  Properties,
  PhysicalPath,
  Describing,
  Creating,
}

#[derive(Debug)]
pub enum Unmade {
  NoUinput(io::Error),
  NameTooLong,
  NulInPhysicalPath,
  Rejected { step: Step, why: io::Error },
}

impl fmt::Display for Step {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    to.write_str(match self {
      Step::Kinds => "which kinds of event it sends",
      Step::Keys => "its keys",
      Step::RelativeAxes => "its relative axes",
      Step::AbsoluteAxes => "its absolute axes",
      Step::Miscellaneous => "its miscellaneous codes",
      Step::Properties => "its properties",
      Step::PhysicalPath => "where it is plugged in",
      Step::Describing => "its name and who made it",
      Step::Creating => "the device itself",
    })
  }
}

impl fmt::Display for Unmade {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Unmade::NoUinput(why) => write!(to, "{UINPUT} would not open: {why}"),
      Unmade::NameTooLong => write!(to, "a uinput name is at most {} bytes", kernel::NAME),
      Unmade::NulInPhysicalPath => write!(to, "a physical path cannot hold a NUL"),
      Unmade::Rejected { step, why } => write!(to, "uinput refused {step}: {why}"),
    }
  }
}

impl std::error::Error for Unmade {}

pub struct VirtualDevice {
  file: File,
}

impl VirtualDevice {
  #[must_use = "this effect does nothing until it is run"]
  pub fn create<ServiceProvider: crate::Service>(
    setup: &Setup,
  ) -> impl crate::Effect<VirtualDevice, Unmade, ServiceProvider> {
    move |service: &mut ServiceProvider| service.create(setup)
  }

  pub(super) fn create_native(setup: &Setup) -> Result<VirtualDevice, Unmade> {
    let file = uinput()?;
    let device = VirtualDevice { file };

    device.kinds(setup)?;
    device.codes(setup)?;
    device.axes(&setup.absolute_axes)?;
    device.plugged(setup.physical_path.as_deref())?;
    Self::create_device(setup, device)
  }

  fn create_device(setup: &Setup, device: VirtualDevice) -> Result<VirtualDevice, Unmade> {
    device.set_name(setup)?;
    check_step(Step::Creating, kernel::create(device.file.as_fd()))?;

    Ok(device)
  }

  fn kinds(&self, setup: &Setup) -> Result<(), Unmade> {
    let sent = [
      (EventType::KEY, setup.keys.is_empty()),
      (EventType::RELATIVE, setup.relative_axes.is_empty()),
      (EventType::ABSOLUTE, setup.absolute_axes.is_empty()),
      (EventType::MISC, setup.miscellaneous.is_empty()),
    ];

    for (kind, _) in sent.into_iter().reject(|(_, empty)| *empty) {
      self.set_code(Step::Kinds, UinputCode::EventType, kind.0)?;
    }

    Ok(())
  }

  fn codes(&self, setup: &Setup) -> Result<(), Unmade> {
    let every = [
      (
        Step::Keys,
        UinputCode::Key,
        setup.keys.iter().map(|key| key.0).collect::<Vec<u16>>(),
      ),
      (
        Step::RelativeAxes,
        UinputCode::RelativeAxis,
        setup.relative_axes.iter().map(|axis| axis.0).collect(),
      ),
      (
        Step::Miscellaneous,
        UinputCode::Miscellaneous,
        setup
          .miscellaneous
          .iter()
          .map(|miscellaneous| miscellaneous.0)
          .collect(),
      ),
      (
        Step::Properties,
        UinputCode::Property,
        setup.properties.iter().map(|property| property.0).collect(),
      ),
    ];

    for (step, request, codes) in every {
      for code in codes {
        self.set_code(step, request, code)?;
      }
    }

    Ok(())
  }

  fn axes(&self, axes: &[(AbsoluteAxisCode, AbsInfo)]) -> Result<(), Unmade> {
    for (axis, information) in axes {
      let setup = AbsoluteSetup {
        code: axis.0,
        information: *information,
      };

      self.set_code(Step::AbsoluteAxes, UinputCode::AbsoluteAxis, axis.0)?;
      let told = kernel::absolute_setup(self.file.as_fd(), &setup);
      check_step(Step::AbsoluteAxes, told)?;
    }

    Ok(())
  }

  fn plugged(&self, physical_path: Option<&str>) -> Result<(), Unmade> {
    let path = match physical_path {
      Some(path) => path,
      None => return Ok(()),
    };
    let terminated = match std::ffi::CString::new(path) {
      Ok(terminated) => terminated,
      Err(_embedded_nul) => return Err(Unmade::NulInPhysicalPath),
    };
    let told = kernel::physical_path(self.file.as_fd(), &terminated);

    check_step(Step::PhysicalPath, told)
  }

  fn set_name(&self, setup: &Setup) -> Result<(), Unmade> {
    let mut name: [c_char; 80] = [0; 80];
    let written = setup.name.as_bytes();
    let Ok(room) = index(kernel::NAME);

    match ::core::cmp::PartialOrd::partial_cmp(&(written.len()), &(room)) {
      Some(::core::cmp::Ordering::Less) => {}
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
        return Err(Unmade::NameTooLong);
      }
    }

    for (into, byte) in name.iter_mut().zip(written) {
      *into = c_char::from_le_bytes([*byte]);
    }

    let described = kernel::UinputSetup {
      id: setup.id,
      name,
      effects: 0,
    };

    let told = kernel::setup(self.file.as_fd(), &described);

    check_step(Step::Describing, told)
  }

  fn set_code(&self, step: Step, request: UinputCode, argument: u16) -> Result<(), Unmade> {
    let told = kernel::code(self.file.as_fd(), request, argument);

    check_step(step, told)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn emit(events: &[InputEvent]) -> impl crate::Effect<(), io::Error, Self> {
    move |device: &mut Self| device.write_events(events)
  }

  fn write_events(&mut self, events: &[InputEvent]) -> io::Result<()> {
    let mut bytes = Vec::new();

    for event in events.iter().chain([&InputEvent::REPORT]) {
      let Ok(written) = event.bytes();

      bytes.extend(written);
    }

    self.file.write_all(&bytes)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn nodes<'dependency>() -> impl crate::Effect<Vec<PathBuf>, io::Error, &'dependency Self> {
    |device: &mut &'dependency Self| device.list_nodes()
  }

  fn list_nodes(&self) -> io::Result<Vec<PathBuf>> {
    let buffer = kernel::system_name(self.file.as_fd())?;
    let named = match buffer.split(|byte| *byte == 0).next() {
      Some(named) => ChildName::new(OsStr::from_bytes(named))?,
      None => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          "uinput returned no system name",
        ));
      }
    };
    let directory = Path::new(VIRTUAL).join(named);
    Self::list_nodes_with_directory(&directory)
  }

  fn list_nodes_with_directory(directory: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = read_directory(directory)?;
    let mut nodes = Vec::new();

    for entry in entries.flatten() {
      let name = entry.file_name();

      match PrefixMatch::from(name.as_encoded_bytes().starts_with(NODE)) {
        PrefixMatch::Found => {
          let child = ChildName::new(&name)?;
          nodes.push(Path::new(INPUT).join(child));
        }
        PrefixMatch::NotFound => {}
      }
    }

    nodes.sort();

    Ok(nodes)
  }
}

struct ChildName<'a>(&'a OsStr);

impl<'a> ChildName<'a> {
  fn new(name: &'a OsStr) -> io::Result<Self> {
    match Path::new(name)
      .file_name()
      .reject(|component| *component != name)
    {
      Some(component) => Ok(Self(component)),
      None => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "uinput device name must be one path component",
      )),
    }
  }
}

impl AsRef<Path> for ChildName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

#[cfg_attr(
  dylint_lib = "explicit040_no_torn_write",
  allow(
    explicit040_no_torn_write,
    reason = "uinput is a character device rather than a file: what is written is a device being described and then events, nothing is kept, and there is no file beside it to rename over it"
  )
)]
fn uinput() -> Result<File, Unmade> {
  open_nonblocking_read_write(Path::new(UINPUT))
    .map_err(|why| Unmade::NoUinput(io::Error::from(why)))
}

fn check_step(step: Step, told: io::Result<()>) -> Result<(), Unmade> {
  told.map_err(|why| Unmade::Rejected { step, why })
}

enum PrefixMatch {
  Found,
  NotFound,
}

impl ::core::convert::From<bool> for PrefixMatch {
  fn from(prefix_matches: bool) -> Self {
    match prefix_matches {
      true => Self::Found,
      false => Self::NotFound,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn uinput_nodes_stay_under_their_parent_and_keep_native_names() -> io::Result<()> {
    for bad in [
      "",
      ".",
      "..",
      "/event1",
      "../event1",
      "event1/",
      "input1/event1",
    ] {
      match ChildName::new(OsStr::new(bad)) {
        Ok(_accepted) => return Err(io::Error::other(format!("accepted child name {bad:?}"))),
        Err(rejected) => assert_eq!(rejected.kind(), io::ErrorKind::InvalidData),
      }
    }

    let name = OsStr::from_bytes(b"event\xff");
    let valid = ChildName::new(name)?;
    assert_eq!(valid.as_ref().as_os_str(), name);

    Ok(())
  }
}
