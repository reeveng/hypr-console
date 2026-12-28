//! Keep broker device grants tied to the session that opened them.

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_iteration::reject::*;
use console_operating_system_linux_input::{Device, device};
use std::cell::{Cell, RefCell};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const ACTIVATION_WAIT_MILLISECONDS: i32 = 3000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SessionEvent {
  Enabled,
  Disabled,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "libseat owns its callback while the session drains its mailbox, and each live lease retains the seat to return its device"
  )
)]
pub struct Session {
  seat: Rc<RefCell<libseat::Seat>>,
  events: Rc<Cell<Vec<SessionEvent>>>,
  socket: OwnedFd,
}

enum InputNode {
  EventDevice,
  OtherEntry,
}

impl From<bool> for InputNode {
  fn from(event_device: bool) -> Self {
    match event_device {
      true => Self::EventDevice,
      false => Self::OtherEntry,
    }
  }
}

impl Session {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "libseat stores a static callback and returns grants that must be released through this seat even if the session drops first"
    )
  )]
  pub fn open() -> io::Result<Self> {
    let events = Rc::new(Cell::new(Vec::new()));
    let notifications = Rc::clone(&events);
    let opened = libseat::Seat::open(move |_, event| {
      let change = match event {
        libseat::SeatEvent::Enable => SessionEvent::Enabled,
        libseat::SeatEvent::Disable => SessionEvent::Disabled,
      };
      let mut pending = notifications.take();
      pending.push(change);
      notifications.set(pending);
    });
    let mut seat = opened.map_err(|fault| io::Error::from_raw_os_error(fault.0))?;
    let connection = seat
      .get_fd()
      .map_err(|fault| io::Error::from_raw_os_error(fault.0))?;
    let socket = connection.try_clone_to_owned()?;

    Ok(Self {
      seat: Rc::new(RefCell::new(seat)),
      events,
      socket,
    })
  }

  pub fn activate(&self) -> io::Result<()> {
    let pending = self.dispatch()?;
    let events = match pending.as_slice() {
      [] => self.dispatch_for(ACTIVATION_WAIT_MILLISECONDS)?,
      [_, ..] => pending,
    };

    self.activate_with_events(&events)
  }

  fn activate_with_events(&self, events: &Vec<SessionEvent>) -> io::Result<()> {
    match events.as_slice() {
      [.., SessionEvent::Enabled] => Ok(()),
      [.., SessionEvent::Disabled] => {
        self.acknowledge_disable()?;

        Err(io::Error::other("the display session is inactive"))
      }
      [] => Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "the display session did not activate",
      )),
    }
  }

  pub fn dispatch(&self) -> io::Result<Vec<SessionEvent>> {
    self.dispatch_for(0)
  }

  fn dispatch_for(&self, milliseconds: i32) -> io::Result<Vec<SessionEvent>> {
    let mut seat = self.seat.try_borrow_mut().map_err(io::Error::other)?;
    let dispatched = seat.dispatch(milliseconds);
    let _messages = dispatched.map_err(|fault| io::Error::from_raw_os_error(fault.0))?;

    Ok(self.events.take())
  }

  pub fn acknowledge_disable(&self) -> io::Result<()> {
    let mut seat = self.seat.try_borrow_mut().map_err(io::Error::other)?;

    seat
      .disable()
      .map_err(|fault| io::Error::from_raw_os_error(fault.0))
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the grant must return its device id through the original libseat connection on drop"
    )
  )]
  pub(crate) fn lease(&self, path: &Path) -> io::Result<DeviceLease> {
    let valid_path = path.to_str().reject(|name| name.as_bytes().contains(&0));
    let path_text = valid_path.ok_or_else(|| {
      io::Error::new(
        io::ErrorKind::InvalidInput,
        "a session device path must be UTF-8 and contain no NUL",
      )
    })?;
    let mut seat = self.seat.try_borrow_mut().map_err(io::Error::other)?;
    let opened = seat.open_device(&path_text);
    let device = opened.map_err(|fault| io::Error::from_raw_os_error(fault.0))?;

    Ok(DeviceLease {
      seat: Rc::clone(&self.seat),
      device: Some(device),
    })
  }

  pub fn input_paths(&self) -> io::Result<Vec<PathBuf>> {
    let entries = LocalFiles::run(filesystem::read_directory(device::INPUT))?;
    let mut paths = Vec::new();

    for candidate in entries {
      let entry = candidate?;
      let name = entry.file_name();
      let number = name.as_encoded_bytes().strip_prefix(b"event");
      let Ok(node) = Self::input_paths_for_candidate(number);

      match node {
        InputNode::EventDevice => paths.push(entry.path()),
        InputNode::OtherEntry => {}
      }
    }

    paths.sort_unstable();
    Ok(paths)
  }

  fn input_paths_for_candidate(
    number: Option<&[u8]>,
  ) -> core::result::Result<InputNode, console_core_never::Never> {
    Ok(InputNode::from(
      number
        .reject(|suffix| suffix.is_empty())
        .is_some_and(|suffix| suffix.iter().all(u8::is_ascii_digit)),
    ))
  }

  pub fn open_input(&self, path: &Path) -> io::Result<(Device, DeviceLease)> {
    let lease = self.lease(path)?;
    let descriptor = lease.descriptor()?;
    let input = Device::from_session(path, descriptor)?;

    Ok((input, lease))
  }
}

impl AsFd for Session {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.socket.as_fd()
  }
}

pub struct DeviceLease {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the original libseat connection must remain live until this device id is returned"
    )
  )]
  seat: Rc<RefCell<libseat::Seat>>,
  device: Option<libseat::Device>,
}

impl DeviceLease {
  pub(crate) fn descriptor(&self) -> io::Result<OwnedFd> {
    let device = self
      .device
      .as_ref()
      .ok_or_else(|| io::Error::other("session device lease was released"))?;
    device.as_fd().try_clone_to_owned()
  }

  fn return_device(&self, device: libseat::Device) -> io::Result<()> {
    let mut seat = self.seat.try_borrow_mut().map_err(io::Error::other)?;

    seat
      .close_device(device)
      .map_err(|fault| io::Error::from_raw_os_error(fault.0))
  }
}

impl Drop for DeviceLease {
  fn drop(&mut self) {
    let device = match self.device.take() {
      Some(device) => device,
      None => return,
    };
    #[cfg_attr(
      dylint_lib = "explicit090_no_raw_descriptor",
      expect(
        explicit090_no_raw_descriptor,
        reason = "libseat consumes the device id without closing the descriptor and exposes no ownership conversion for that descriptor"
      )
    )]
    let descriptor = device.as_fd().as_raw_fd();
    let released = self.return_device(device);

    match released {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("could not return a device to the seat: {fault}")
      }
    }

    match nix::unistd::close(descriptor) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("could not close a seat device descriptor: {fault}")
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  #[ignore = "requires LIBSEAT_BACKEND=noop"]
  fn dropping_a_lease_closes_the_transferred_descriptor() -> io::Result<()> {
    let session = Session::open()?;
    let (lease, path) = activate_and_lease(&session)?;
    let duplicate = lease.descriptor()?;
    let device_path = LocalFiles::run(filesystem::read_link(&path))?;
    assert_eq!(device_path, Path::new("/dev/null"));

    drop(lease);
    let observed = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_link(&path),
    );
    assert!(matches!(observed, Err(fault) if fault.kind() == io::ErrorKind::NotFound));
    let duplicate_stat =
      console_operating_system_files_local::transactions::descriptor_metadata(&duplicate)?;
    assert_eq!(rustix::fs::major(duplicate_stat.st_rdev), 1);

    Ok(())
  }

  #[cfg(test)]
  fn activate_and_lease(session: &Session) -> io::Result<(DeviceLease, PathBuf)> {
    session.activate()?;
    let lease = session.lease(Path::new("/dev/null"))?;
    let device = lease
      .device
      .as_ref()
      .ok_or_else(|| io::Error::other("missing device"))?;
    let path =
      console_operating_system_files_local::transactions::descriptor_path(&device.as_fd())?;
    Ok((lease, path))
  }
}
