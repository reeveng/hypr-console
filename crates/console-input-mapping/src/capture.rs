//! Record one pad chord from a single claim. The first button in a report
//! wins, with the trigger state at the end of that report. A lost claim
//! invalidates the entire report and all previously held triggers.

use std::collections::VecDeque;

use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_schema::{Effect, Identity, Schema, first_by_key};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_input_bindings::{Binding, Input};
use console_input_gamepad::axis::{Trigger, pulled};
use console_input_event_devices::AbsoluteAxisCode;
use console_input_focus::{Claim, Direction, InputEvent, Spans};
use console_input_gamepad::vocabulary::{spoken_for, trigger_spoken};

#[derive(Debug)]
pub struct Disconnected;

#[doc = "Deliver one finite nonblocking report, or revoke the whole claim."]
pub trait Controller {
  fn report(&mut self) -> Result<impl Iterator<Item = InputEvent>, Disconnected>;
}

impl Controller for Claim {
  fn report(&mut self) -> Result<impl Iterator<Item = InputEvent>, Disconnected> {
    let Ok(batch) = self.receive();

    match batch.unplugged.as_slice() {
      [] => Ok(batch.events.into_iter().map(|(which, event)| {
        let Ok(input) =
          console_input_focus::translate(which, event.kind, event.code, event.value);
        input
      })),
      [_, ..] => Err(Disconnected),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  struct Reports(VecDeque<Vec<InputEvent>>);

  impl Controller for Reports {
    fn report(&mut self) -> Result<impl Iterator<Item = InputEvent>, Disconnected> {
      let events = self.0.pop_front().ok_or(Disconnected)?;
      Ok(events.into_iter())
    }
  }

  const SOUTH: InputEvent = InputEvent::Pressed {
    button: "South",
    direction: Direction::Down,
  };

  const LEFT: InputEvent = InputEvent::Pulled {
    trigger: "LeftTrigger",
    value: 900,
  };

  const RIGHT: InputEvent = InputEvent::Trigger {
    trigger: "RightTrigger",
    direction: Direction::Down,
  };

  #[test]
  fn a_report_selects_one_button_and_applies_each_trigger_once_in_press_order() {
    let spans = vec![(AbsoluteAxisCode::ABS_Z, (0, 1023))];
    let Ok(mut capture) = Capture::new(&spans);
    let mut reports = Reports(VecDeque::from([
      vec![RIGHT, RIGHT],
      vec![
        SOUTH,
        LEFT,
        LEFT,
        InputEvent::Pressed {
          button: "East",
          direction: Direction::Down,
        },
      ],
      vec![SOUTH],
    ]));
    let pending = capture.poll();
    assert_eq!(reports.0.len(), 3);
    assert_eq!(pending.run(&mut reports), Ok(None));
    let Ok(chord) = Binding::chord(Input::Pad, &["r2", "l2"], "a");
    assert_eq!(
      capture.poll().run(&mut reports),
      Ok(Some(Outcome::Captured(chord)))
    );
    assert_eq!(capture.poll().run(&mut reports), Ok(None));
    assert_eq!(reports.0.len(), 1);
  }

  #[test]
  fn release_and_axis_drift_do_not_modify_the_next_button() {
    let spans = vec![(AbsoluteAxisCode::ABS_Z, (0, 1023))];
    let Ok(mut capture) = Capture::new(&spans);
    let mut reports = Reports(VecDeque::from([
      vec![LEFT, RIGHT],
      vec![
        InputEvent::Pulled {
          trigger: "LeftTrigger",
          value: 9,
        },
        InputEvent::Trigger {
          trigger: "RightTrigger",
          direction: Direction::Up,
        },
        InputEvent::None,
        SOUTH,
      ],
    ]));
    assert_eq!(capture.poll().run(&mut reports), Ok(None));
    let Ok(button) = Binding::pad("a");
    assert_eq!(
      capture.poll().run(&mut reports),
      Ok(Some(Outcome::Captured(button)))
    );
  }

  #[test]
  fn a_lost_claim_cannot_supply_a_binding_or_leak_held_triggers_into_the_next_claim() {
    let spans = Spans::new();
    let Ok(mut capture) = Capture::new(&spans);
    let mut reports = Reports(VecDeque::from([vec![RIGHT]]));
    assert_eq!(capture.poll().run(&mut reports), Ok(None));
    assert_eq!(capture.poll().run(&mut reports), Ok(Some(Outcome::Revoked)));
    reports.0.push_back(vec![SOUTH]);
    assert_eq!(capture.poll().run(&mut reports), Ok(None));
    let Ok(mut fresh) = Capture::new(&spans);
    let Ok(button) = Binding::pad("a");
    assert_eq!(
      fresh.poll().run(&mut reports),
      Ok(Some(Outcome::Captured(button)))
    );
  }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
  Captured(Binding),
  Revoked,
}

impl EffectDependencies for Outcome {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Captured(_) | Self::Revoked => &[],
    })
  }
}

#[derive(Default)]
enum State {
  Listening {
    span: (i32, i32),
    held: VecDeque<&'static str>,
    first: Option<&'static str>,
  },
  #[default]
  Closed,
}

enum Request {
  Input(InputEvent),
  Finish,
  Disconnect,
}

type Turn = SingleTransition<State, Outcome>;

#[doc = "Owner = one controller claim in the binding prompt"]
#[doc = "Lifetime = 1 claim until capture, disconnection or prompt cancellation"]
#[doc = "Cost = 1 event per turn and at most two distinct held triggers"]
#[doc = "Failure = discard a disconnected report without emitting a binding"]
#[doc = "Recovery = acquire a new claim and start with no held triggers"]
#[doc = "Late events = a closed capture ignores all inputs"]
#[doc = "Authorize Initialize by prompt -> none"]
#[doc = "Authorize Input by controller -> none"]
#[doc = "Authorize Finish by controller -> Captured"]
#[doc = "Authorize Disconnect by controller -> Revoked"]
impl SingleEffectMachine for State {
  type State = Self;
  type Input = (i32, i32);
  type Request = Request;
  type Effect = Outcome;

  fn initialize(span: &Self::Input, _previous: Option<Self>) -> Result<Turn, Never> {
    Ok(Turn {
      state: Self::Listening {
        span: *span,
        held: VecDeque::new(),
        first: None,
      },
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<Turn, Never> {
    let (span, held, first) = match &mut state {
      Self::Listening { span, held, first } => (span, held, first),
      Self::Closed => {
        return Ok(Turn {
          state,
          effect: None,
        });
      }
    };

    let effect = match request {
      Request::Disconnect => Some(Outcome::Revoked),
      Request::Input(event) => {
        let Ok(()) = observe_input(event, *span, held, first);
        None
      }
      Request::Finish => match *first {
        None => None,
        Some(button) => {
          let Ok(pressed) = spoken_for(button);
          let Ok(binding) = Binding::chord(Input::Pad, held.make_contiguous(), pressed);
          Some(Outcome::Captured(binding))
        }
      },
    };

    match effect {
      Some(_) => Ok(Turn {
        state: Self::Closed,
        effect,
      }),
      None => Ok(Turn { state, effect }),
    }
  }
}

fn observe_input(
  event: InputEvent,
  span: (i32, i32),
  held: &mut VecDeque<&'static str>,
  first: &mut Option<&'static str>,
) -> Result<(), Never> {
  match event {
    InputEvent::Pressed {
      button,
      direction: Direction::Down,
    } => {
      first.get_or_insert(button);
      Ok(())
    }
    InputEvent::Pulled { trigger, value } => {
      let Ok(position) = pulled(value, span);
      hold(held, trigger, position)
    }
    InputEvent::Trigger { trigger, direction } => {
      let position = match direction {
        Direction::Down => Trigger::Pressed,
        Direction::Up => Trigger::Loose,
      };

      hold(held, trigger, position)
    }
    InputEvent::Pressed {
      direction: Direction::Up,
      ..
    }
    | InputEvent::Typed { .. }
    | InputEvent::Unnamed { .. }
    | InputEvent::None => Ok(()),
  }
}

fn hold(
  held: &mut VecDeque<&'static str>,
  trigger: &str,
  position: Trigger,
) -> Result<(), Never> {
  let Ok(spoken) = trigger_spoken(trigger);
  let name = match spoken {
    Some(name) => name,
    None => return Ok(()),
  };
  let Ok(at) = Identity::<&str>::SCHEMA
    .position_by_key(held.make_contiguous(), &name, |word| *word)
    .run(&mut ());

  match (position, at) {
    (Trigger::Pressed, None) => held.push_back(name),
    (Trigger::Loose, Some(found)) => {
      let Ok(slot) = index(found);
      let _released = held.remove(slot);
    }
    (Trigger::Pressed, Some(_)) | (Trigger::Loose, None) => {}
  }

  Ok(())
}

pub struct Capture(State);

impl Capture {
  pub fn new(spans: &Spans) -> Result<Self, Never> {
    let Ok(axis) = first_by_key(spans, &AbsoluteAxisCode::ABS_Z, |row| &row.0).run(&mut ());
    let span = axis.map_or((0, 1), |(_, span)| *span);
    let Ok(start) = State::initialize(&span, None);
    Ok(Self(start.state))
  }

  #[must_use = "poll one report from the current input service"]
  pub fn poll<S: Controller>(&mut self) -> impl Effect<Option<Outcome>, Never, S> {
    move |controller: &mut S| {
      match self.0 {
        State::Closed => return Ok(None),
        State::Listening { .. } => {}
      }

      let events = match controller.report() {
        Ok(events) => events,
        Err(Disconnected) => return State::apply_to(&mut self.0, Request::Disconnect),
      };

      for event in events {
        let Ok(outcome) = State::apply_to(&mut self.0, Request::Input(event));

        match outcome {
          Some(reply) => return Ok(Some(reply)),
          None => {}
        }
      }

      State::apply_to(&mut self.0, Request::Finish)
    }
  }
}
