//! Keep a pointer grab on the surface that received the first button press.
//! The adapter supplies the surface identity, button code, and press token.

use super::Press;
use alloc::collections::BTreeSet;
use console_core_computer_concepts::{Bit, Equality};
use console_core_iteration::reject::*;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

pub mod constraint;

#[derive(Default)]
pub enum Buttons<Origin, Button, Token> {
  #[default]
  Idle,
  Pressed(Grab<Origin, Button, Token>),
}

pub struct Grab<Origin, Button, Token> {
  origin: Origin,
  held: BTreeSet<Button>,
  trigger: Option<Trigger<Button, Token>>,
}

struct Trigger<Button, Token> {
  button: Button,
  token: Token,
}

pub enum Request<Origin, Button, Token> {
  Press {
    button: Button,
    token: Token,
    at: Option<Origin>,
  },
  Release {
    button: Button,
    at: Option<Origin>,
  },
  Cancel,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect<Button> {
  Send(Press),
  Cancelled(BTreeSet<Button>),
}

impl<Button> EffectDependencies for Effect<Button> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Send(_) => &[Service::Input],
      Self::Cancelled(_) => &[],
    })
  }
}

impl<Origin: Eq, Button: Copy + Ord, Token: Eq> Buttons<Origin, Button, Token> {
  pub fn origin(&self) -> Result<Option<&Origin>, Never> {
    Ok(match self {
      Self::Idle => None,
      Self::Pressed(grab) => Some(&grab.origin),
    })
  }

  pub fn drag_button(&self, origin: &Origin, token: Token) -> Result<Option<Button>, Never> {
    let grab = match self {
      Self::Idle => return Ok(None),
      Self::Pressed(grab) => grab,
    };

    Ok(
      match (&grab.trigger, Equality::from(&grab.origin == origin)) {
        (Some(trigger), Equality::Equal) => match Equality::from(trigger.token == token) {
          Equality::Equal => Some(trigger.button),
          Equality::Unequal => None,
        },
        (Some(_), Equality::Unequal) | (None, _) => None,
      },
    )
  }

  pub fn apply(
    &mut self,
    request: Request<Origin, Button, Token>,
  ) -> Result<Option<Effect<Button>>, Never> {
    Self::apply_to(self, request)
  }

  fn press(
    self,
    button: Button,
    token: Token,
    at: Option<Origin>,
  ) -> Result<SingleTransition<Self, Effect<Button>>, Never> {
    let (state, effect) = match (self, at) {
      (Self::Idle, Some(origin)) => (
        Self::Pressed(Grab {
          origin,
          held: BTreeSet::from([button]),
          trigger: Some(Trigger { button, token }),
        }),
        Some(Effect::Send(Press::Down)),
      ),
      (Self::Idle, None) => (Self::Idle, None),
      (Self::Pressed(mut grab), target) => {
        let effect = match Equality::from(target.as_ref() == Some(&grab.origin)) {
          Equality::Equal => match Bit::from(grab.held.insert(button)) {
            Bit::One => Some(Effect::Send(Press::Down)),
            Bit::Zero => None,
          },
          Equality::Unequal => None,
        };

        (Self::Pressed(grab), effect)
      }
    };

    Ok(SingleTransition { state, effect })
  }

  fn release(
    self,
    button: Button,
    at: Option<Origin>,
  ) -> Result<SingleTransition<Self, Effect<Button>>, Never> {
    let mut grab = match self {
      Self::Idle => {
        return Ok(SingleTransition {
          state: Self::Idle,
          effect: None,
        });
      }
      Self::Pressed(grab) => grab,
    };
    let effect = match (
      Bit::from(grab.held.remove(&button)),
      Equality::from(at.as_ref() == Some(&grab.origin)),
    ) {
      (Bit::One, Equality::Equal) => Some(Effect::Send(Press::Up)),
      (Bit::Zero, _) | (Bit::One, Equality::Unequal) => None,
    };
    grab.trigger = grab.trigger.reject(|trigger| trigger.button == button);
    let state = match Bit::from(grab.held.is_empty()) {
      Bit::Zero => Self::Pressed(grab),
      Bit::One => Self::Idle,
    };

    Ok(SingleTransition { state, effect })
  }
}

#[doc = "Owner = seat button grab"]
#[doc = "Lifetime = 1 grab until release or cancellation"]
#[doc = "Cost = 1 button update per input event"]
#[doc = "Failure = Cancel the held set on focus loss"]
#[doc = "Recovery = Begin a new grab on press"]
#[doc = "Late events = Ignore orphan releases"]
#[doc = "Authorize Initialize by seat owner -> none"]
#[doc = "Authorize Cancel by seat owner -> Cancelled"]
#[doc = "Authorize Press by pointer driver -> Send"]
#[doc = "Authorize Release by pointer driver -> Send"]
impl<Origin: Eq, Button: Copy + Ord, Token: Eq> SingleEffectMachine
  for Buttons<Origin, Button, Token>
{
  type Input = ();
  type State = Self;
  type Request = Request<Origin, Button, Token>;
  type Effect = Effect<Button>;

  fn initialize(
    _: &(),
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Effect<Button>>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self::Idle,
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    state: Self,
    request: Request<Origin, Button, Token>,
  ) -> Result<SingleTransition<Self, Effect<Button>>, Never> {
    match request {
      Request::Press { button, token, at } => state.press(button, token, at),
      Request::Release { button, at } => state.release(button, at),
      Request::Cancel => {
        let effect = match state {
          Self::Idle => None,
          Self::Pressed(grab) => Some(Effect::Cancelled(grab.held)),
        };

        Ok(SingleTransition {
          state: Self::Idle,
          effect,
        })
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn releasing_the_first_button_spends_its_drag_token_for_the_whole_grab() {
    let mut buttons = Buttons::Idle;
    let Ok(first) = buttons.apply(Request::Press {
      button: 1,
      token: 10_u64,
      at: Some(1_u8),
    });
    assert_eq!(first, Some(Effect::Send(Press::Down)));
    assert_eq!(buttons.drag_button(&1, 10), Ok(Some(1)));

    let Ok(second) = buttons.apply(Request::Press {
      button: 2,
      token: 11,
      at: Some(1),
    });
    assert_eq!(second, Some(Effect::Send(Press::Down)));

    let Ok(released) = buttons.apply(Request::Release {
      button: 1,
      at: Some(1),
    });
    assert_eq!(released, Some(Effect::Send(Press::Up)));

    let Ok(repressed) = buttons.apply(Request::Press {
      button: 1,
      token: 13,
      at: Some(1),
    });
    assert_eq!(repressed, Some(Effect::Send(Press::Down)));
    assert_eq!(buttons.drag_button(&1, 10), Ok(None));
    assert_eq!(buttons.drag_button(&1, 13), Ok(None));

    let Ok(cancelled) = buttons.apply(Request::Cancel);
    assert_eq!(cancelled, Some(Effect::Cancelled(BTreeSet::from([1, 2]))));
    assert_eq!(buttons.origin(), Ok(None));
  }

  #[test]
  fn only_actual_edges_are_sent_and_a_release_cannot_cross_focus() {
    let mut buttons = Buttons::Idle;
    let Ok(orphaned) = buttons.apply(Request::Release {
      button: 1,
      at: Some(1_u8),
    });
    assert_eq!(orphaned, None);

    let Ok(first) = buttons.apply(Request::Press {
      button: 1,
      token: 11_u64,
      at: Some(1),
    });
    assert_eq!(first, Some(Effect::Send(Press::Down)));

    let Ok(duplicate) = buttons.apply(Request::Press {
      button: 1,
      token: 12,
      at: Some(1),
    });
    assert_eq!(duplicate, None);
    assert_eq!(buttons.drag_button(&1, 12), Ok(None));

    let Ok(crossed) = buttons.apply(Request::Release {
      button: 1,
      at: Some(2),
    });
    assert_eq!(crossed, None);
    assert_eq!(buttons.origin(), Ok(None));
  }
}
