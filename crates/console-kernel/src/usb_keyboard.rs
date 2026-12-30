//! USB HID boot-keyboard descriptors and report changes.
//!
//! The descriptor selection and fixed report decoding follow the nos USB
//! driver. The events use Console's key edges. See `docs/third-party/nos.txt`.

#![forbid(unsafe_code)]

use console_core_application_programming_interface_compatibility::NativeSize;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use core::cmp::Ordering;

use console_core_computer_concepts::{BitMask, Membership};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};

use crate::events::KeyEdge;

mod reports;
pub use reports::{KeyChange, KeyQueue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
  pub configuration: u8,
  pub interface: u8,
  pub dci: u8,
  pub max_packet: u16,
  pub interval: u8,
}

impl Endpoint {
  pub fn from_configuration(bytes: &[u8]) -> Result<Option<Self>, Never> {
    let (total, configuration, tail) = match bytes {
      &[9, 2, low, high, _, configuration, _, _, _, ref tail @ ..] => {
        (u16::from_le_bytes([low, high]), configuration, tail)
      }
      _ => return Ok(None),
    };

    let Ok(actual) = fixed_index(bytes.len());

    match (u64::from(total).cmp(&actual), configuration) {
      (Ordering::Equal, 1..) => {}
      (Ordering::Equal, 0) | (Ordering::Less | Ordering::Greater, _) => return Ok(None),
    }

    Self::scan(tail, configuration, total)
  }

  fn scan(bytes: &[u8], configuration: u8, total: u16) -> Result<Option<Self>, Never> {
    let mut remaining = bytes;
    let mut boot_interface = None;

    for _descriptor in 0..total.div_euclid(2) {
      let Ok(parsed) = descriptor(remaining);
      let Descriptor {
        bytes: part,
        remaining: next,
      } = match parsed {
        Some(parts) => parts,
        None => return Ok(None),
      };
      remaining = next;
      let Ok(found) = Self::inspect(part, configuration, &mut boot_interface);

      match found {
        Some(endpoint) => return Ok(Some(endpoint)),
        None => {}
      }
    }

    Ok(None)
  }

  fn inspect(
    part: &[u8],
    configuration: u8,
    boot: &mut Option<u8>,
  ) -> Result<Option<Self>, Never> {
    match part {
      &[_, 4, interface, 0, _, 3, 1, 1, ..] => *boot = Some(interface),
      [_, 4, ..] => *boot = None,
      &[_, 5, address, attributes, low, high, interval, ..] => {
        return Self::interrupt_endpoint(
          configuration,
          *boot,
          [address, attributes, low, high, interval],
        );
      }
      _ => {}
    }

    Ok(None)
  }

  fn interrupt_endpoint(
    configuration: u8,
    boot: Option<u8>,
    [address, attributes, low, high, interval]: [u8; 5],
  ) -> Result<Option<Self>, Never> {
    let max_packet = u16::from_le_bytes([low, high]);
    let number = address & 0xf;
    Ok(
      match (boot, address, attributes & 3, max_packet, interval) {
        (Some(interface), 0x81..=0x8f, 3, 8..=64, 1..) => Some(Self {
          configuration,
          interface,
          dci: number.wrapping_shl(1) | 1,
          max_packet,
          interval,
        }),
        _ => None,
      },
    )
  }
}

struct Descriptor<'a> {
  bytes: &'a [u8],
  remaining: &'a [u8],
}

fn descriptor(remaining: &[u8]) -> Result<Option<Descriptor<'_>>, Never> {
  match remaining {
    &[length @ 2..=255, ..] => {
      let Ok(end) = index(length);
      Ok(
        remaining
          .split_at_checked(end)
          .map(|(bytes, tail)| Descriptor {
            bytes,
            remaining: tail,
          }),
      )
    }
    _ => Ok(None),
  }
}

#[derive(Clone, Copy)]
pub enum Shift {
  Pressed,
  Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootReport {
  modifiers: u8,
  keys: [u8; 6],
}

impl BootReport {
  pub const LENGTH: NativeSize = 8;
  pub const BYTES: u32 = 8;
  pub const EMPTY: Self = Self {
    modifiers: 0,
    keys: [0; 6],
  };

  pub fn read(
    [modifiers, _, one, two, three, four, five, six]: [u8; Self::LENGTH],
  ) -> Result<Option<Self>, Never> {
    let keys = [one, two, three, four, five, six];

    for usage in keys {
      match usage {
        1..=3 => return Ok(None),
        _ => {}
      }
    }

    Ok(Some(Self { modifiers, keys }))
  }

  pub fn shifted(self) -> Result<Shift, Never> {
    Ok(match self.modifiers & 0x22 {
      0 => Shift::Clear,
      _ => Shift::Pressed,
    })
  }

  fn presence(self, usage: u8) -> Result<Membership, Never> {
    match usage {
      0 => Ok(Membership::Excluded),
      0xe0..=0xe7 => {
        let shift = u32::from(usage.within_limits_subtract(0xe0));
        BitMask(self.modifiers).contains(BitMask(1_u8.wrapping_shl(shift)))
      }
      _ => Ok(Membership::from(self.keys.contains(&usage))),
    }
  }

  pub fn edges(self, next: Self) -> Result<impl Iterator<Item = (u8, KeyEdge)>, Never> {
    let mut earlier = [Membership::Excluded; 256];
    Ok(
      self
        .keys
        .into_iter()
        .chain(next.keys)
        .chain(0xe0..=0xe7)
        .flat_map(move |usage| {
          let Ok(position) = index(usage);
          let seen = earlier.get_mut(position)?;

          match core::mem::replace(seen, Membership::Included) {
            Membership::Included => return None,
            Membership::Excluded => {}
          }

          let Ok(edge) = self.change(next, usage);
          edge
        }),
    )
  }

  fn change(self, next: Self, usage: u8) -> Result<Option<(u8, KeyEdge)>, Never> {
    let Ok(before) = self.presence(usage);
    let Ok(after) = next.presence(usage);

    Ok(match (before, after) {
      (Membership::Excluded, Membership::Included) => Some((usage, KeyEdge::Press)),
      (Membership::Included, Membership::Excluded) => Some((usage, KeyEdge::Release)),
      (Membership::Excluded, Membership::Excluded)
      | (Membership::Included, Membership::Included) => None,
    })
  }
}

pub fn character(usage: u16, shift: Shift) -> Result<Option<char>, Never> {
  Ok(match usage {
    0x04..=0x1d => return letter(usage, shift),
    0x1e..=0x27 => return digit(usage, shift),
    0x2c => Some(' '),
    _ => None,
  })
}

fn letter(usage: u16, shift: Shift) -> Result<Option<char>, Never> {
  let base = match shift {
    Shift::Pressed => b'A',
    Shift::Clear => b'a',
  };
  let code = u16::from(base).within_limits_add(usage.within_limits_subtract(0x04));
  Ok(char::from_u32(u32::from(code)))
}

fn digit(usage: u16, shift: Shift) -> Result<Option<char>, Never> {
  let digits = match shift {
    Shift::Pressed => b"!@#$%^&*()",
    Shift::Clear => b"1234567890",
  };
  let Ok(position) = index(usage.within_limits_subtract(0x1e));
  Ok(digits.get(position).copied().map(char::from))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Debug)]
  struct MissingReport;

  #[test]
  fn a_held_key_and_a_reordered_report_emit_no_duplicate_edges() -> Result<(), MissingReport> {
    let Ok(first) = BootReport::read([0, 0, 4, 4, 5, 0, 0, 0]);
    let Ok(reordered) = BootReport::read([0, 0, 5, 4, 0, 0, 0, 0]);
    let first_report = first.ok_or(MissingReport)?;
    let reordered_report = reordered.ok_or(MissingReport)?;
    let Ok(pressed) = BootReport::EMPTY.edges(first_report);
    let Ok(mut held) = first_report.edges(reordered_report);
    let Ok(released) = reordered_report.edges(BootReport::EMPTY);

    assert!(pressed.eq([(4, KeyEdge::Press), (5, KeyEdge::Press)]));
    assert!(held.next().is_none());
    assert!(released.eq([(5, KeyEdge::Release), (4, KeyEdge::Release)]));
    let Ok(rollover) = BootReport::read([0, 0, 1, 1, 1, 1, 1, 1]);
    assert!(rollover.is_none());

    Ok(())
  }

  #[test]
  fn an_endpoint_from_another_interface_cannot_supply_the_keyboard() -> Result<(), Never> {
    let configuration = [
      9, 2, 34, 0, 2, 1, 0, 0, 0, 9, 4, 0, 0, 0, 3, 1, 1, 0, 9, 4, 1, 0, 1, 8, 6, 80, 0, 7, 5,
      0x81, 3, 8, 0, 10,
    ];
    let Ok(other_interface) = Endpoint::from_configuration(&configuration);
    assert!(other_interface.is_none());
    let mut keyboard = configuration;
    let [
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      _,
      class,
      subclass,
      protocol,
      ..,
    ] = &mut keyboard;
    *class = 3;
    *subclass = 1;
    *protocol = 1;
    let Ok(endpoint) = Endpoint::from_configuration(&keyboard);
    assert_eq!(
      endpoint,
      Some(Endpoint {
        configuration: 1,
        interface: 1,
        dci: 3,
        max_packet: 8,
        interval: 10
      }),
    );

    Ok(())
  }
}
