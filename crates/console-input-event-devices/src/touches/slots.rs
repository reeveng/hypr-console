//! Decode evdev's slot-based multi-touch reports into panel coordinates.

use super::{Span, along};
use crate::codes::{AbsoluteAxisCode, EventType, SynchronizationCode};
use crate::event::InputEvent;
use alloc::vec::Vec;
use console_core_geometry::Point;
use console_core_number_conversion::{const_u16_index, index};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use core::cmp::Ordering;

pub const MAX_TOUCH_SLOTS: u16 = 64;

pub type TouchSlotValues = [i32; match const_u16_index(MAX_TOUCH_SLOTS) {
  Ok(length) => length,
}];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ContactChange {
  Down { contact: i32, at: Point<f64> },
  Motion { contact: i32, at: Point<f64> },
  Up(i32),
}

#[derive(Clone, Copy)]
struct Slot {
  position: Point<i32>,
  contact: Contact,
}

#[derive(Clone, Copy)]
enum Contact {
  Vacant,
  Started(i32),
  Reported { id: i32, at: Point<i32> },
  Released(i32),
  Replaced { released: i32, started: i32 },
}

#[derive(Clone, Copy)]
struct Axes {
  x: Span,
  y: Span,
}

enum SlotRequest {
  Update(SlotUpdate),
  Report(Axes),
}

enum SlotUpdate {
  Track(i32),
  PositionX(i32),
  PositionY(i32),
}

enum SlotEffect {
  Emit(ContactChange),
  Replace {
    released: i32,
    started: i32,
    at: Point<f64>,
  },
}

impl EffectDependencies for SlotEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Input])
  }
}

#[doc = "Owner = Touch device slot table"]
#[doc = "Lifetime = 1 device slot from setup until device removal"]
#[doc = "Cost = 1 contact update or report per request"]
#[doc = "Failure = Lost releases become a replacement when the tracking ID changes."]
#[doc = "Recovery = A report releases the previous ID before starting its replacement."]
#[doc = "Late events = Only the current tracking state is published at a frame boundary."]
#[doc = "Authorize Initialize by slot table -> none"]
#[doc = "Authorize Update by device event decoder -> none"]
#[doc = "Authorize Report by frame synchronizer -> Emit, Replace"]
impl SingleEffectMachine for Slot {
  type Input = Point<i32>;
  type State = Self;
  type Request = SlotRequest;
  type Effect = SlotEffect;

  fn initialize(
    position: &Point<i32>,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, SlotEffect>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(slot) => slot,
        None => Self {
          position: *position,
          contact: Contact::Vacant,
        },
      },
      effect: None,
    })
  }

  fn handle(
    mut state: Self,
    request: SlotRequest,
  ) -> Result<SingleTransition<Self, SlotEffect>, Never> {
    match request {
      SlotRequest::Update(SlotUpdate::Track(value)) => {
        let Ok(contact) = state.contact.track(value);
        state.contact = contact;
      }
      SlotRequest::Update(SlotUpdate::PositionX(value)) => state.position.x = value,
      SlotRequest::Update(SlotUpdate::PositionY(value)) => state.position.y = value,
      SlotRequest::Report(axes) => return state.report(axes),
    }

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }
}

impl Contact {
  fn track(self, value: i32) -> Result<Self, Never> {
    match value.cmp(&0) {
      Ordering::Less => self.release(),
      Ordering::Equal | Ordering::Greater => self.start(value),
    }
  }

  fn release(self) -> Result<Self, Never> {
    Ok(match self {
      Self::Vacant | Self::Started(_) => Self::Vacant,
      Self::Reported { id, .. } | Self::Released(id) | Self::Replaced { released: id, .. } => {
        Self::Released(id)
      }
    })
  }

  fn start(self, value: i32) -> Result<Self, Never> {
    Ok(match self {
      Self::Vacant | Self::Started(_) => Self::Started(value),
      Self::Reported { id, at } => match id.cmp(&value) {
        Ordering::Equal => Self::Reported { id, at },
        Ordering::Less | Ordering::Greater => Self::Replaced {
          released: id,
          started: value,
        },
      },
      Self::Released(id) | Self::Replaced { released: id, .. } => Self::Replaced {
        released: id,
        started: value,
      },
    })
  }
}

impl Slot {
  fn report(mut self, axes: Axes) -> Result<SingleTransition<Self, SlotEffect>, Never> {
    let (contact, effect) = match self.contact {
      Contact::Vacant => (Contact::Vacant, None),
      Contact::Released(id) => (
        Contact::Vacant,
        Some(SlotEffect::Emit(ContactChange::Up(id))),
      ),
      Contact::Started(id) => {
        let Ok(at) = self.project(axes);

        (
          Contact::Reported {
            id,
            at: self.position,
          },
          Some(SlotEffect::Emit(ContactChange::Down { contact: id, at })),
        )
      }
      Contact::Reported { id, at } => {
        let Ok(effect) = self.report_for_reported(axes, id, at);

        (
          Contact::Reported {
            id,
            at: self.position,
          },
          effect,
        )
      }
      Contact::Replaced { released, started } => {
        let Ok(at) = self.project(axes);

        (
          Contact::Reported {
            id: started,
            at: self.position,
          },
          Some(SlotEffect::Replace {
            released,
            started,
            at,
          }),
        )
      }
    };
    self.contact = contact;

    Ok(SingleTransition {
      state: self,
      effect,
    })
  }

  fn report_for_reported(
    self,
    axes: Axes,
    id: i32,
    at: Point<i32>,
  ) -> Result<Option<SlotEffect>, Never> {
    Ok(
      match (self.position.x.cmp(&at.x), self.position.y.cmp(&at.y)) {
        (Ordering::Equal, Ordering::Equal) => None,
        (Ordering::Less | Ordering::Greater, _) | (_, Ordering::Less | Ordering::Greater) => {
          let Ok(projected) = self.project(axes);

          Some(SlotEffect::Emit(ContactChange::Motion {
            contact: id,
            at: projected,
          }))
        }
      },
    )
  }

  fn project(&self, axes: Axes) -> Result<Point<f64>, Never> {
    let Ok(x) = along(self.position.x, axes.x);
    let Ok(y) = along(self.position.y, axes.y);

    Ok(Point { x, y })
  }
}

pub struct Multitouch {
  axes: Axes,
  selected: Option<u16>,
  slots: Vec<Slot>,
}

impl Multitouch {
  pub fn new(
    x: Span,
    y: Span,
    selected: i32,
    positions: impl Iterator<Item = Point<i32>>,
  ) -> Result<Self, Never> {
    let Ok(capacity) = index(MAX_TOUCH_SLOTS);
    let slots: Vec<_> = positions
      .take(capacity)
      .map(|position| {
        let Ok(transition) = Slot::initialize(&position, None);

        transition.state
      })
      .collect();
    let Ok(initial) = selection(&slots, selected);

    Ok(Self {
      axes: Axes { x, y },
      selected: initial,
      slots,
    })
  }

  pub fn advance(&mut self, event: InputEvent) -> Result<Option<Vec<ContactChange>>, Never> {
    match (event.kind, SynchronizationCode(event.code)) {
      (EventType::SYNCHRONIZATION, SynchronizationCode::SYN_REPORT) => {
        let Ok(changes) = self.report();
        Ok(Some(changes))
      }
      (EventType::ABSOLUTE, _) => {
        let Ok(()) = self.absolute(AbsoluteAxisCode(event.code), event.value);
        Ok(None)
      }
      _ => Ok(None),
    }
  }

  fn absolute(&mut self, axis: AbsoluteAxisCode, value: i32) -> Result<(), Never> {
    match axis {
      AbsoluteAxisCode::ABS_MT_SLOT => {
        let Ok(selected) = selection(&self.slots, value);
        self.selected = selected;
        Ok(())
      }
      AbsoluteAxisCode::ABS_MT_TRACKING_ID => self.update_selected(SlotUpdate::Track(value)),
      AbsoluteAxisCode::ABS_MT_POSITION_X => self.update_selected(SlotUpdate::PositionX(value)),
      AbsoluteAxisCode::ABS_MT_POSITION_Y => self.update_selected(SlotUpdate::PositionY(value)),
      _ => Ok(()),
    }
  }

  fn update_selected(&mut self, update: SlotUpdate) -> Result<(), Never> {
    let selected = match self.selected {
      Some(selected) => selected,
      None => return Ok(()),
    };
    let Ok(position) = index(selected);

    match self.slots.get_mut(position) {
      Some(slot) => {
        let Ok(transition) = Slot::handle(*slot, SlotRequest::Update(update));
        *slot = transition.state;
      }
      None => {}
    }

    Ok(())
  }

  fn report(&mut self) -> Result<Vec<ContactChange>, Never> {
    let mut changes = Vec::new();

    for slot in &mut self.slots {
      let Ok(SingleTransition { state, effect }) =
        Slot::handle(*slot, SlotRequest::Report(self.axes));
      *slot = state;

      match effect {
        Some(SlotEffect::Emit(change)) => changes.push(change),
        Some(SlotEffect::Replace {
          released,
          started,
          at,
        }) => {
          changes.push(ContactChange::Up(released));
          changes.push(ContactChange::Down {
            contact: started,
            at,
          });
        }
        None => {}
      }
    }

    Ok(changes)
  }
}

fn selection(slots: &[Slot], value: i32) -> Result<Option<u16>, Never> {
  match u16::try_from(value) {
    Ok(selected) => {
      let Ok(position) = index(selected);
      Ok(slots.get(position).map(|_| selected))
    }
    Err(_outside_slot_range) => Ok(None),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn screen() -> Result<Multitouch, Never> {
    let span = Span {
      least: 0,
      most: 100,
    };

    Multitouch::new(
      span,
      span,
      0,
      [Point { x: 25, y: 50 }, Point { x: 75, y: 25 }].into_iter(),
    )
  }

  fn touch(screen: &mut Multitouch, axis: AbsoluteAxisCode, value: i32) -> Result<(), Never> {
    let Ok(result) = screen.advance(InputEvent {
      kind: EventType::ABSOLUTE,
      code: axis.0,
      value,
    });

    assert_eq!(
      result, None,
      "the contact must wait for a synchronization report"
    );

    Ok(())
  }

  #[test]
  fn contacts_keep_their_own_axes() {
    let Ok(mut screen) = screen();
    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_TRACKING_ID, 20);
    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_SLOT, 1);
    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_TRACKING_ID, 21);
    let Ok(first) = screen.advance(InputEvent::REPORT);
    assert_eq!(
      first.as_deref(),
      Some(
        [
          ContactChange::Down {
            contact: 20,
            at: Point { x: 0.25, y: 0.5 }
          },
          ContactChange::Down {
            contact: 21,
            at: Point { x: 0.75, y: 0.25 }
          },
        ]
        .as_slice()
      )
    );

    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_POSITION_Y, 50);
    let Ok(motion) = screen.advance(InputEvent::REPORT);
    assert_eq!(
      motion.as_deref(),
      Some(
        [ContactChange::Motion {
          contact: 21,
          at: Point { x: 0.75, y: 0.5 }
        },]
        .as_slice()
      )
    );

    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_TRACKING_ID, 22);
    let Ok(replaced) = screen.advance(InputEvent::REPORT);
    assert_eq!(
      replaced.as_deref(),
      Some(
        [
          ContactChange::Up(21),
          ContactChange::Down {
            contact: 22,
            at: Point { x: 0.75, y: 0.5 }
          },
        ]
        .as_slice()
      )
    );

    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_TRACKING_ID, -1);
    let Ok(lifted) = screen.advance(InputEvent::REPORT);
    assert_eq!(lifted.as_deref(), Some([ContactChange::Up(22)].as_slice()));
  }

  #[test]
  fn reusing_a_released_tracking_id_preserves_both_contact_changes() {
    let Ok(mut screen) = screen();
    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_TRACKING_ID, 17);
    let Ok(initial) = screen.advance(InputEvent::REPORT);
    let down = ContactChange::Down {
      contact: 17,
      at: Point { x: 0.25, y: 0.5 },
    };
    assert_eq!(initial.as_deref(), Some([down].as_slice()));

    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_SLOT, -1);
    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_TRACKING_ID, -1);
    let Ok(invalid_slot) = screen.advance(InputEvent::REPORT);
    assert_eq!(invalid_slot.as_deref(), Some([].as_slice()));

    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_SLOT, 0);
    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_TRACKING_ID, -1);
    let Ok(()) = touch(&mut screen, AbsoluteAxisCode::ABS_MT_TRACKING_ID, 17);
    let Ok(reused) = screen.advance(InputEvent::REPORT);
    assert_eq!(
      reused.as_deref(),
      Some([ContactChange::Up(17), down].as_slice())
    );
  }
}
