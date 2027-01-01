//! Translate numbered contacts into pointer presses and pinch updates.
//!
//! A second finger cancels the single-pointer press immediately. The remaining
//! contacts stay in the pinch until the last one lifts, even if they never move.
//! A new down with a still-held ID means the old sequence lost a release.

use core::cmp::Ordering;
use std::collections::VecDeque;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use super::PointerEvent;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Touch {
  Down { id: i32, at: (f64, f64) },
  Moved { id: i32, at: (f64, f64) },
  Up { id: i32 },
  Cancelled,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fingers {
  touching: Contact,
}

#[derive(Debug, Clone, Default, PartialEq)]
enum Contact {
  #[default]
  None,
  Single(Finger),
  Multiple(VecDeque<Finger>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Finger {
  id: i32,
  at: (f64, f64),
}

impl Finger {
  fn contact(&self, id: i32) -> Result<Option<&Self>, Never> {
    Ok(match self.id.cmp(&id) {
      Ordering::Equal => Some(self),
      Ordering::Less => None,
      Ordering::Greater => None,
    })
  }
}

fn apart(down: &VecDeque<Finger>) -> Result<Option<f64>, Never> {
  Ok(
    down
      .front()
      .zip(down.get(1))
      .map(|(one, other)| (other.at.0 - one.at.0).hypot(other.at.1 - one.at.1)),
  )
}

enum ContactChange {
  Down { at: (f64, f64) },
  Moved { at: (f64, f64) },
  Pinched { by: f64 },
  Up,
  Cancelled,
}

impl EffectDependencies for ContactChange {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Down { .. }
      | Self::Moved { .. }
      | Self::Pinched { .. }
      | Self::Up
      | Self::Cancelled => &[],
    })
  }
}

impl From<ContactChange> for PointerEvent {
  fn from(change: ContactChange) -> Self {
    match change {
      ContactChange::Down { at } => Self::Down { at },
      ContactChange::Moved { at } => Self::Moved { at },
      ContactChange::Pinched { by } => Self::Pinched { by },
      ContactChange::Up => Self::Up,
      ContactChange::Cancelled => Self::Cancelled,
    }
  }
}

fn move_finger(
  pressed: &mut VecDeque<Finger>,
  id: i32,
  at: (f64, f64),
) -> Result<Option<ContactChange>, Never> {
  let Ok(was) = apart(pressed);

  match pressed.iter_mut().find_map(|finger| {
    let Ok(found) = finger.contact(id);
    match found {
      Some(_) => Some(&mut finger.at),
      None => None,
    }
  }) {
    Some(position) => *position = at,
    None => return Ok(None),
  }

  let Ok(now) = apart(pressed);

  move_finger_with_now(was, now)
}

fn move_finger_with_now(
  was: Option<f64>,
  now: Option<f64>,
) -> Result<Option<ContactChange>, Never> {
  Ok(match was.zip(now) {
    Some((before, after)) => match before.partial_cmp(&0.0) {
      Some(Ordering::Greater) => Some(ContactChange::Pinched { by: after / before }),
      Some(Ordering::Less | Ordering::Equal) | None => None,
    },
    None => None,
  })
}

impl EffectDependencies for PointerEvent {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Down { .. }
      | Self::Moved { .. }
      | Self::Scrolled { .. }
      | Self::Pinched { .. }
      | Self::Up
      | Self::Cancelled
      | Self::Left => &[],
    })
  }
}

type Turn = SingleTransition<Contact, ContactChange>;

impl Fingers {
  pub fn handle_touch(&mut self, touch: Touch) -> Result<Option<PointerEvent>, Never> {
    let Ok(change) = Contact::apply_to(&mut self.touching, touch);
    Ok(change.map(PointerEvent::from))
  }
}

#[doc = "Owner = Touch translator"]
#[doc = "Lifetime = 1 contact sequence until all fingers lift or cancel"]
#[doc = "Cost = 1 contact list traversal and at most one pointer event per input"]
#[doc = "Failure = A second contact cancels the single press and starts multi-touch tracking."]
#[doc = "Recovery = Reusing an active ID starts a fresh press."]
#[doc = "Late events = Unknown motion and release IDs cannot activate an absent contact."]
#[doc = "Authorize Initialize by input surface -> none"]
#[doc = "Authorize Down by touch decoder -> Down, Cancelled"]
#[doc = "Authorize Moved by touch decoder -> Moved, Pinched"]
#[doc = "Authorize Up by touch decoder -> Up"]
#[doc = "Authorize Cancelled by touch decoder -> Cancelled"]
impl SingleEffectMachine for Contact {
  type Input = ();
  type State = Self;
  type Request = Touch;
  type Effect = ContactChange;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn, Never> {
    Self::None.emit(None)
  }

  fn handle(state: Self, touch: Touch) -> Result<Turn, Never> {
    match touch {
      Touch::Down { id, at } => state.down(id, at),
      Touch::Moved { id, at } => state.moved(id, at),
      Touch::Up { id } => state.up(id),
      Touch::Cancelled => state.cancel(),
    }
  }
}

impl Contact {
  fn emit(self, effect: Option<ContactChange>) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect,
    })
  }

  fn begin(id: i32, at: (f64, f64)) -> Result<Turn, Never> {
    Self::Single(Finger { id, at }).emit(Some(ContactChange::Down { at }))
  }

  fn down(self, id: i32, at: (f64, f64)) -> Result<Turn, Never> {
    match self {
      Self::None => Self::begin(id, at),
      Self::Single(first) => {
        let Ok(reused) = first.contact(id);

        match reused {
          Some(_) => Self::begin(id, at),
          None => Self::Multiple(VecDeque::from([first, Finger { id, at }]))
            .emit(Some(ContactChange::Cancelled)),
        }
      }
      Self::Multiple(mut pressed) => {
        for finger in &pressed {
          let Ok(reused) = finger.contact(id);

          match reused {
            Some(_) => return Self::begin(id, at),
            None => {}
          }
        }

        pressed.push_back(Finger { id, at });
        Self::Multiple(pressed).emit(None)
      }
    }
  }

  fn moved(mut self, id: i32, at: (f64, f64)) -> Result<Turn, Never> {
    let effect = match &mut self {
      Self::None => None,
      Self::Single(finger) => {
        let Ok(found) = finger.contact(id);

        match found {
          Some(_) => {
            finger.at = at;
            Some(ContactChange::Moved { at })
          }
          None => None,
        }
      }
      Self::Multiple(pressed) => {
        let Ok(motion) = move_finger(pressed, id, at);
        motion
      }
    };
    self.emit(effect)
  }

  fn up(self, id: i32) -> Result<Turn, Never> {
    match self {
      Self::None => self.emit(None),
      Self::Single(finger) => {
        let Ok(found) = finger.contact(id);

        match found {
          Some(_) => Self::None.emit(Some(ContactChange::Up)),
          None => self.emit(None),
        }
      }
      Self::Multiple(mut pressed) => {
        for (slot, finger) in pressed.iter().enumerate() {
          let Ok(found) = finger.contact(id);

          match found {
            Some(_) => {
              let _lifted = pressed.remove(slot);
              break;
            }
            None => {}
          }
        }

        match pressed.front() {
          None => Self::None.emit(Some(ContactChange::Up)),
          Some(_) => Self::Multiple(pressed).emit(None),
        }
      }
    }
  }

  fn cancel(self) -> Result<Turn, Never> {
    match self {
      Self::None => self.emit(None),
      Self::Single(_) | Self::Multiple(_) => Self::None.emit(Some(ContactChange::Cancelled)),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Gesture, LogicalPixelRadius, PressRecognizer, PressThresholds};
  use console_core_time::Duration;

  #[test]
  fn a_pinch_keeps_contact_order_when_the_first_finger_lifts() {
    let mut fingers = Fingers::default();

    for (id, x) in [(7, 0.0), (2, 2.0), (9, 6.0), (3, 10.0)] {
      let Ok(_) = fingers.handle_touch(Touch::Down { id, at: (x, 0.0) });
    }

    assert_eq!(fingers.handle_touch(Touch::Up { id: 7 }), Ok(None));
    assert_eq!(fingers.handle_touch(Touch::Up { id: 7 }), Ok(None));
    assert_eq!(
      fingers.handle_touch(Touch::Moved {
        id: 9,
        at: (4.0, 0.0)
      }),
      Ok(Some(PointerEvent::Pinched { by: 0.5 }))
    );
    let at = (8.0, 1.0);
    assert_eq!(
      fingers.handle_touch(Touch::Down { id: 2, at }),
      Ok(Some(PointerEvent::Down { at }))
    );
    assert_eq!(
      fingers.handle_touch(Touch::Up { id: 2 }),
      Ok(Some(PointerEvent::Up))
    );
  }

  #[test]
  fn a_pinch_cancels_the_pending_hold_through_the_last_lift() {
    let mut fingers = Fingers::default();
    let Ok(mut gestures) = PressRecognizer::new(PressThresholds {
      tap_radius: LogicalPixelRadius(2.0),
      hold_after: Duration::from_secs(1),
    });
    let at = (1.0, 1.0);

    for (touch, expected) in [
      (Touch::Down { id: 1, at }, None),
      (Touch::Down { id: 2, at }, Some(Gesture::Cancelled)),
      (Touch::Up { id: 1 }, None),
      (Touch::Moved { id: 2, at }, None),
      (Touch::Up { id: 2 }, None),
      (Touch::Down { id: 2, at }, None),
      (Touch::Up { id: 2 }, Some(Gesture::Tap { at })),
    ] {
      let Ok(pointer) = fingers.handle_touch(touch);
      let Ok(gesture) = match pointer {
        Some(event) => gestures.observe(event, Duration::ZERO),
        None => Ok(None),
      };
      assert_eq!(gesture, expected);
    }

    assert_eq!(gestures.poll(Duration::from_secs(1)), Ok(None));
  }
}
