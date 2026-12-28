//! Receive kernel notifications for the DRM card managed by the seat.

use rustix::io::Errno;
use rustix::net::{
  AddressFamily, RecvFlags, SocketAddrAny, SocketFlags, SocketType, bind, netlink, recvfrom,
  socket_with,
};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;

use console_core_effect::portable::Effect;
use console_core_never::Never;

const DATAGRAMS_PER_OBSERVATION: u32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayChange {
  Current,
  Modified,
}

pub struct Hotplug {
  socket: OwnedFd,
  cards: Vec<Vec<u8>>,
}

impl Hotplug {
  pub fn watch(card: &Path) -> io::Result<Self> {
    Self::watch_cards(card, &[])
  }

  pub fn watch_cards(card: &Path, additional: &[u8]) -> io::Result<Self> {
    let name = card
      .file_name()
      .ok_or_else(|| io::Error::other("the DRM card has no device name"))?;
    let socket = socket_with(
      AddressFamily::NETLINK,
      SocketType::DGRAM,
      SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
      Some(netlink::KOBJECT_UEVENT),
    )?;
    bind(&socket, &netlink::SocketAddrNetlink::new(0, 1))?;

    let cards = std::iter::once(name.as_encoded_bytes().to_vec())
      .chain(
        additional
          .iter()
          .map(|index| format!("card{index}").into_bytes()),
      )
      .collect();
    Ok(Self { socket, cards })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn observe<'watch>() -> impl Effect<DisplayChange, io::Error, &'watch Self> {
    |watch: &mut &'watch Self| watch.read_events()
  }

  fn read_events(&self) -> io::Result<DisplayChange> {
    let mut buffer = [0; 8192];
    let mut change = DisplayChange::Current;

    for _ in 0..DATAGRAMS_PER_OBSERVATION {
      match recvfrom(&self.socket, buffer.as_mut_slice(), RecvFlags::TRUNC) {
        Ok((_, length, address)) => match change {
          DisplayChange::Modified => {}
          DisplayChange::Current => {
            let Ok(observed) = datagram_change(address, buffer.get(..length), &self.cards);
            change = observed;
          }
        },
        Err(Errno::AGAIN) => return Ok(change),
        Err(Errno::NOBUFS) => change = DisplayChange::Modified,
        Err(Errno::INTR) => continue,
        Err(fault) => return Err(io::Error::from(fault)),
      }
    }

    Ok(change)
  }
}

impl AsFd for Hotplug {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.socket.as_fd()
  }
}

fn datagram_change(
  address: Option<SocketAddrAny>,
  data: Option<&[u8]>,
  cards: &[Vec<u8>],
) -> Result<DisplayChange, Never> {
  let sender = address.and_then(
    |source| match netlink::SocketAddrNetlink::try_from(source) {
      Ok(endpoint) => Some(endpoint.pid()),
      Err(_not_netlink) => None,
    },
  );

  match (sender, data) {
    (Some(0), Some(received)) => datagram_change_card(cards, received),
    (Some(0), None) => Ok(DisplayChange::Modified),
    (Some(_) | None, _) => Ok(DisplayChange::Current),
  }
}

fn datagram_change_card(cards: &[Vec<u8>], received: &[u8]) -> Result<DisplayChange, Never> {
  for card in cards {
    match display_change(received, card) {
      Ok(DisplayChange::Modified) => return Ok(DisplayChange::Modified),
      Ok(DisplayChange::Current) => {}
    }
  }

  Ok(DisplayChange::Current)
}

enum Subsystem {
  Drm,
  Other,
}

enum Event {
  Hotplug,
  Other,
}

fn display_change(data: &[u8], card: &[u8]) -> Result<DisplayChange, Never> {
  let mut subsystem = Subsystem::Other;
  let mut event = Event::Other;
  let mut device = None;

  for field in data.split(|byte| *byte == 0) {
    match field {
      b"SUBSYSTEM=drm" => subsystem = Subsystem::Drm,
      b"HOTPLUG=1" | b"ACTION=add" | b"ACTION=remove" => event = Event::Hotplug,
      _ => {
        device = field.strip_prefix(b"DEVPATH=").or(device);
      }
    }
  }

  display_change_with_device(card, subsystem, event, device)
}

fn display_change_with_device(
  card: &[u8],
  subsystem: Subsystem,
  event: Event,
  device: Option<&[u8]>,
) -> Result<DisplayChange, Never> {
  Ok(match (subsystem, event, device) {
    (Subsystem::Drm, Event::Hotplug, Some(path)) => path
      .split(|byte| *byte == b'/')
      .find(|component| *component == card)
      .map_or(DisplayChange::Current, |_| DisplayChange::Modified),
    (Subsystem::Other, _, _) | (_, Event::Other, _) | (_, _, None) => DisplayChange::Current,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn routes_card_and_connector_events_to_their_own_card() {
    let connector = b"change@/devices/pci/drm/card1/card1-DP-1\0ACTION=change\0DEVPATH=/devices/pci/drm/card1/card1-DP-1\0SUBSYSTEM=drm\0HOTPLUG=1\0";
    let card = b"ACTION=remove\0DEVPATH=/devices/pci/drm/card1\0SUBSYSTEM=drm\0";
    let property = b"ACTION=change\0DEVPATH=/devices/pci/drm/card1\0SUBSYSTEM=drm\0";
    assert_eq!(
      display_change(connector, b"card1"),
      Ok(DisplayChange::Modified)
    );
    assert_eq!(display_change(card, b"card1"), Ok(DisplayChange::Modified));
    assert_eq!(
      display_change(connector, b"card10"),
      Ok(DisplayChange::Current)
    );
    assert_eq!(
      display_change(property, b"card1"),
      Ok(DisplayChange::Current)
    );
  }
}
