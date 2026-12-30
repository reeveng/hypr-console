#![cfg(feature = "installed-generation")]

#[path = "../src/generation/monitor/viewer.rs"]
mod viewer;

use console_core_state_machine::{Never, portable::Effect};
use console_operating_system_consoleos::{
  events::KeyEdge,
  input::{Shift, Turn},
  login::seat::{State, User},
};
use console_program_contract::services::desktop::viewer_input::{
  Admission, ContactState, Cursor, Event, KeyShift, Page, VERSION, Word,
};
use std::collections::BTreeMap;

#[derive(Default)]
struct Memory(BTreeMap<u64, u32>);

impl Page for Memory {
  type Error = Never;

  fn load(&mut self, word: Word) -> Result<u32, Never> {
    let Ok(at) = word.offset();
    Ok(*self.0.entry(at).or_default())
  }

  fn store(&mut self, word: Word, value: u32) -> Result<(), Never> {
    let Ok(at) = word.offset();
    self.0.insert(at, value);
    Ok(())
  }
}

#[test]
fn no_provisioned_seat_accepts_the_viewer_queue_even_after_sign_in() {
  for seat in [
    State::SignedOut,
    State::Locked(User::First),
    State::Locked(User::Second),
    State::Active(User::First),
    State::Active(User::Second),
  ] {
    assert!(matches!(viewer::Input::negotiate(VERSION, seat), Ok(None)));
  }

  assert!(matches!(
    viewer::Input::negotiate(0, State::Public),
    Ok(None)
  ));
}

#[test]
fn a_key_releases_before_the_following_contact_and_never_repeats() -> Result<(), &'static str> {
  let mut page = Memory::default();
  let Ok(negotiated) = viewer::Input::negotiate(VERSION, State::Public);
  let mut input = negotiated.ok_or("negotiation failed")?;
  let mut sender = Cursor::default();

  for event in [
    Event::Key {
      usage: 4,
      shift: KeyShift::Held,
    },
    Event::Contact {
      x: 3,
      y: 1,
      state: ContactState::Down,
    },
    Event::Contact {
      x: 32767,
      y: 12,
      state: ContactState::Up,
    },
  ] {
    assert_eq!(sender.post(event).run(&mut page), Ok(Admission::Accepted));
  }

  let Ok(press) = input.poll().run(&mut page);
  assert!(matches!(
    press,
    Some(Turn::Key { code: 4, edge: KeyEdge::Press, report })
      if matches!(report.shifted(), Ok(Shift::Pressed))
  ));
  assert!(matches!(
    input.poll().run(&mut page),
    Ok(Some(Turn::Key {
      code: 4,
      edge: KeyEdge::Release,
      ..
    }))
  ));

  for _ in 0..2 {
    assert!(matches!(
      input.poll().run(&mut page),
      Ok(Some(Turn::Tap(_)))
    ));
  }

  assert!(matches!(input.poll().run(&mut page), Ok(None)));
  assert!(page.0.values().all(|word| *word == 0));
  Ok(())
}
