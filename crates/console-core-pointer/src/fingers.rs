//! Translate numbered contacts into pointer presses and pinch updates.
//!
//! A second finger cancels the single-pointer press immediately. The remaining
//! contacts stay in the pinch until the last one lifts, even if they never move.
//! A new down with a still-held ID means the old sequence lost a release.

use core::cmp::Ordering;
use std::vec;
use std::vec::Vec;

use console_core_state_machine::Never;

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
  Single {
    id: i32,
    at: (f64, f64),
  },
  Multiple(Vec<(i32, (f64, f64))>),
}

fn apart(down: &[(i32, (f64, f64))]) -> Result<Option<f64>, Never> {
  Ok(match (down.first(), down.get(1)) {
    (Some((_, one)), Some((_, other))) => Some((other.0 - one.0).hypot(other.1 - one.1)),
    (Some(_) | None, _) => None,
  })
}

fn move_finger(
  pressed: &mut [(i32, (f64, f64))],
  id: i32,
  at: (f64, f64),
) -> Result<Option<PointerEvent>, Never> {
  let Ok(was) = apart(pressed);

  match pressed.iter_mut().find(|(which, _)| *which == id) {
    Some(finger) => finger.1 = at,
    None => return Ok(None),
  }

  let Ok(now) = apart(pressed);

  move_finger_with_now(was, now)
}

fn move_finger_with_now(
  was: Option<f64>,
  now: Option<f64>,
) -> Result<Option<PointerEvent>, Never> {
  Ok(match (was, now) {
    (Some(before), Some(after)) => match before.partial_cmp(&0.0) {
      Some(Ordering::Greater) => Some(PointerEvent::Pinched { by: after / before }),
      Some(Ordering::Less | Ordering::Equal) | None => None,
    },
    (Some(_) | None, _) => None,
  })
}

impl Fingers {
  pub fn handle_touch(&mut self, touch: Touch) -> Result<Option<PointerEvent>, Never> {
    let touching = std::mem::take(&mut self.touching);
    let (after, event) = match (touching, touch) {
      (Contact::None, Touch::Down { id, at }) => {
        (Contact::Single { id, at }, Some(PointerEvent::Down { at }))
      }
      (
        Contact::Single {
          id: first,
          at: start,
        },
        Touch::Down { id, at },
      ) => match first.cmp(&id) {
        Ordering::Equal => (Contact::Single { id, at }, Some(PointerEvent::Down { at })),
        Ordering::Less | Ordering::Greater => (
          Contact::Multiple(vec![(first, start), (id, at)]),
          Some(PointerEvent::Cancelled),
        ),
      },
      (Contact::Multiple(mut pressed), Touch::Down { id, at }) => {
        match pressed.iter().find(|(which, _)| *which == id) {
          Some(&(reused, _)) => (
            Contact::Single { id: reused, at },
            Some(PointerEvent::Down { at }),
          ),
          None => {
            pressed.push((id, at));
            (Contact::Multiple(pressed), None)
          }
        }
      }
      (
        Contact::Single {
          id: first,
          at: start,
        },
        Touch::Moved { id, at },
      ) => match first.cmp(&id) {
        Ordering::Equal => (Contact::Single { id, at }, Some(PointerEvent::Moved { at })),
        Ordering::Less | Ordering::Greater => (
          Contact::Single {
            id: first,
            at: start,
          },
          None,
        ),
      },
      (Contact::Multiple(mut pressed), Touch::Moved { id, at }) => {
        let Ok(event) = move_finger(&mut pressed, id, at);

        (Contact::Multiple(pressed), event)
      }
      (Contact::Single { id: first, at }, Touch::Up { id }) => match first.cmp(&id) {
        Ordering::Equal => (Contact::None, Some(PointerEvent::Up)),
        Ordering::Less | Ordering::Greater => (Contact::Single { id: first, at }, None),
      },
      (Contact::Multiple(mut pressed), Touch::Up { id }) => {
        pressed.retain(|(which, _)| *which != id);

        match pressed.as_slice() {
          [] => (Contact::None, Some(PointerEvent::Up)),
          [_, ..] => (Contact::Multiple(pressed), None),
        }
      }
      (Contact::Single { .. } | Contact::Multiple(_), Touch::Cancelled) => {
        (Contact::None, Some(PointerEvent::Cancelled))
      }
      (Contact::None, Touch::Moved { .. } | Touch::Up { .. } | Touch::Cancelled) => {
        (Contact::None, None)
      }
    };
    self.touching = after;

    Ok(event)
  }
}
