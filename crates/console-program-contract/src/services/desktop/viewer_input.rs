//! One trusted VM runner and one guest. Each end owns its own cursor.
//! The viewer only receives the separate, read-only pixel snapshot.
//! No shared value selects a memory address. Slots occupy bytes 64..576
//! of the IVSHMEM control page. Pixel data starts at 4096.
//! A zero stamp means empty. On wrap the cursor skips ticket zero and
//! continues at the next physical slot.

use console_core_state_machine::{Never, portable::Effect};
use core::sync::atomic::{Ordering, fence};

pub const REQUEST: u64 = 24;
pub const ACCEPT: u64 = 28;
pub const VERSION: u32 = u32::from_le_bytes(*b"IN01");
const SLOTS: u32 = 64;
const SEQUENTIALLY_CONSISTENT: Ordering = Ordering::SeqCst;
const POINTER: u32 = 1_u32.wrapping_shl(31);
const DOWN: u32 = 1_u32.wrapping_shl(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyShift {
  Held,
  Clear,
}

impl From<KeyShift> for u8 {
  fn from(shift: KeyShift) -> Self {
    match shift {
      KeyShift::Held => 1,
      KeyShift::Clear => 0,
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ContactState {
  Down,
  Up,
}

impl From<ContactState> for u8 {
  fn from(state: ContactState) -> Self {
    match state {
      ContactState::Down => 1,
      ContactState::Up => 0,
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
  Key { usage: u8, shift: KeyShift },
  Contact { x: u16, y: u16, state: ContactState },
}

impl Event {
  fn encode(self) -> Result<Option<u32>, Never> {
    Ok(match self {
      Self::Key {
        usage: usage @ 4..=82,
        shift,
      } => Some(u32::from_le_bytes([usage, u8::from(shift), 0, 0])),
      Self::Contact {
        x: x @ ..=32767,
        y: y @ ..=32767,
        state,
      } => Some(
        POINTER
          | u32::from(u8::from(state)).wrapping_shl(30)
          | u32::from(y).wrapping_shl(15)
          | u32::from(x),
      ),
      Self::Key { .. } | Self::Contact { .. } => None,
    })
  }

  fn decode(value: u32) -> Result<Option<Self>, Never> {
    Ok(match (value & POINTER, value.to_le_bytes()) {
      (POINTER, [low, high, ..]) => {
        let [bottom, top, ..] = value.wrapping_shr(15).to_le_bytes();
        Some(Self::Contact {
          x: u16::from_le_bytes([low, high & 0x7f]),
          y: u16::from_le_bytes([bottom, top & 0x7f]),
          state: match value & DOWN {
            0 => ContactState::Up,
            _ => ContactState::Down,
          },
        })
      }
      (0, [usage @ 4..=82, shift @ 0..=1, 0, 0]) => Some(Self::Key {
        usage,
        shift: match shift {
          0 => KeyShift::Clear,
          _ => KeyShift::Held,
        },
      }),
      _invalid => None,
    })
  }
}

pub trait Page {
  type Error;

  fn load(&mut self, at: Word) -> Result<u32, Self::Error>;

  fn store(&mut self, at: Word, value: u32) -> Result<(), Self::Error>;
}

#[derive(Clone, Copy)]
pub struct Word(u64);

impl Word {
  pub fn offset(self) -> Result<u64, Never> {
    Ok(self.0)
  }
}

#[derive(Default)]
pub struct Cursor(u32);

#[derive(PartialEq, Eq, Debug)]
pub enum Admission {
  Accepted,
  Full,
  Invalid,
}

struct Slot {
  payload: Word,
  stamp: Word,
  ticket: u32,
}

enum SlotChange {
  Publish(u32),
  Clear,
}

impl Slot {
  fn store<P: Page>(&self, page: &mut P, change: SlotChange) -> Result<(), P::Error> {
    let (value, stamp) = match change {
      SlotChange::Publish(value) => (value, self.ticket),
      SlotChange::Clear => (0, 0),
    };
    page.store(self.payload, value)?;
    fence(SEQUENTIALLY_CONSISTENT);
    page.store(self.stamp, stamp)
  }

  fn read<P: Page>(&self, page: &mut P) -> Result<Option<u32>, P::Error> {
    let before = page.load(self.stamp)?;

    match before.cmp(&self.ticket) {
      core::cmp::Ordering::Equal => fence(SEQUENTIALLY_CONSISTENT),
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => return Ok(None),
    }

    let value = page.load(self.payload)?;
    let after = page.load(self.stamp)?;
    Ok((after == self.ticket).then_some(value))
  }
}

impl Cursor {
  fn slot(&self) -> Result<Slot, Never> {
    let index = u64::from(self.0.wrapping_rem(SLOTS));
    let offset = 64_u64.wrapping_add(index.wrapping_mul(8));
    Ok(Slot {
      payload: Word(offset),
      stamp: Word(offset.wrapping_add(4)),
      ticket: self.0.wrapping_add(1),
    })
  }

  fn advance(&mut self) -> Result<(), Never> {
    self.0 = match self.0.wrapping_add(1) {
      u32::MAX => SLOTS.wrapping_sub(1),
      next => next,
    };
    Ok(())
  }

  #[must_use = "publish the payload before transferring slot ownership"]
  pub fn post<P: Page>(&mut self, event: Event) -> impl Effect<Admission, P::Error, P> {
    move |page: &mut P| {
      let Ok(encoded) = event.encode();
      let value = match encoded {
        Some(payload) => payload,
        None => return Ok(Admission::Invalid),
      };
      self.publish(page, value)
    }
  }

  fn publish<P: Page>(&mut self, page: &mut P, value: u32) -> Result<Admission, P::Error> {
    let Ok(slot) = self.slot();
    let current = page.load(slot.stamp)?;

    match current {
      0 => {}
      _occupied => return Ok(Admission::Full),
    }

    slot.store(page, SlotChange::Publish(value))?;
    let Ok(()) = self.advance();
    Ok(Admission::Accepted)
  }

  #[must_use = "consume at most one committed input and scrub it before reuse"]
  pub fn take<P: Page>(&mut self) -> impl Effect<Option<Event>, P::Error, P> {
    move |page: &mut P| {
      let Ok(slot) = self.slot();
      let read = slot.read(page)?;
      let value = match read {
        Some(value) => value,
        None => return Ok(None),
      };

      slot.store(page, SlotChange::Clear)?;
      let Ok(()) = self.advance();
      let Ok(event) = Event::decode(value);
      Ok(event)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::collections::BTreeMap;

  #[derive(Default)]
  struct Memory(BTreeMap<u64, u32>);

  impl Memory {
    fn assert_scrubbed(&self) -> Result<(), Never> {
      for (offset, word) in &self.0 {
        assert_eq!(*word, 0, "uncleared queue word at {offset}");
      }

      Ok(())
    }
  }

  impl Page for Memory {
    type Error = Never;

    fn load(&mut self, at: Word) -> Result<u32, Never> {
      assert!((64..576).contains(&at.0));
      Ok(*self.0.entry(at.0).or_default())
    }

    fn store(&mut self, at: Word, value: u32) -> Result<(), Never> {
      assert!((64..576).contains(&at.0));
      self.0.insert(at.0, value);
      Ok(())
    }
  }

  const KEY: Event = Event::Key {
    usage: 4,
    shift: KeyShift::Held,
  };
  const TAP: Event = Event::Contact {
    x: 32767,
    y: 32767,
    state: ContactState::Down,
  };

  #[test]
  fn shift_uses_only_the_second_byte_of_a_key() {
    for (shift, word) in [(KeyShift::Clear, 4), (KeyShift::Held, 0x104)] {
      let event = Event::Key { usage: 4, shift };
      assert_eq!(event.encode(), Ok(Some(word)));
      assert_eq!(Event::decode(word), Ok(Some(event)));
    }

    assert_eq!(Event::decode(0x204), Ok(None));
  }

  #[test]
  fn contacts_keep_the_coordinate_boundaries_separate_from_the_button() {
    for (x, y, state, word) in [
      (32767, 0, ContactState::Up, 0x8000_7fff),
      (0, 32767, ContactState::Down, 0xffff_8000),
      (1, 1, ContactState::Up, 0x8000_8001),
    ] {
      let event = Event::Contact { x, y, state };
      assert_eq!(event.encode(), Ok(Some(word)));
      assert_eq!(Event::decode(word), Ok(Some(event)));
    }
  }

  #[test]
  fn full_ring_never_overwrites_or_replays_even_across_wrap() {
    let mut memory = Memory::default();
    let mut host = Cursor(u32::MAX.wrapping_sub(3));
    let mut guest = Cursor(u32::MAX.wrapping_sub(3));

    let events = (0..SLOTS).map(|index| match index & 1 {
      0 => KEY,
      _ => TAP,
    });

    for _ in 0..3 {
      for event in events.clone() {
        assert_eq!(host.post(event).run(&mut memory), Ok(Admission::Accepted));
      }

      assert_eq!(host.post(TAP).run(&mut memory), Ok(Admission::Full));

      for event in events.clone() {
        assert_eq!(guest.take().run(&mut memory), Ok(Some(event)));
      }

      assert_eq!(guest.take().run(&mut memory), Ok(None));
      let Ok(()) = memory.assert_scrubbed();
    }
  }

  #[test]
  fn stale_and_invalid_messages_cannot_inject_keys() {
    let mut memory = Memory::default();
    let mut guest = Cursor::default();
    memory.0.insert(64, 4);
    memory.0.insert(68, u32::MAX);
    assert_eq!(guest.take().run(&mut memory), Ok(None));
    memory.0.insert(64, 0x10004);
    memory.0.insert(68, 1);
    assert_eq!(guest.take().run(&mut memory), Ok(None));
    let Ok(()) = memory.assert_scrubbed();

    for event in [
      Event::Key {
        usage: 0,
        shift: KeyShift::Clear,
      },
      Event::Contact {
        x: 32768,
        y: 0,
        state: ContactState::Up,
      },
    ] {
      assert_eq!(
        Cursor::default().post(event).run(&mut memory),
        Ok(Admission::Invalid)
      );
    }
  }
}
