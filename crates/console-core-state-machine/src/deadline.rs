//! One replaceable deadline. The parent supplies absolute times from one clock
//! and includes [`Deadline::due`] in its next wait. An old wake can only release
//! the *current* work, and only if that work is already due.
//!
//! Re-arm on each edit to debounce a burst. Use `Flush` to run pending work
//! early. `Cancel` permits rearming, while `Stop` is terminal.

use core::cmp::Ordering;

use crate::{EffectDependencies, Never, SingleEffectMachine, SingleTransition};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Deadline<At, Work> {
  #[default]
  Idle,
  Armed {
    at: At,
    work: Work,
  },
  Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<At, Work> {
  Arm { at: At, work: Work },
  Poll(At),
  Flush,
  Cancel,
  Stop,
}

impl<At, Work> Deadline<At, Work> {
  pub fn due(&self) -> Result<Option<&At>, Never> {
    Ok(match self {
      Self::Armed { at, .. } => Some(at),
      Self::Idle | Self::Stopped => None,
    })
  }
}

#[doc = "Owner = The parent owns a single replaceable timed action."]
#[doc = "Lifetime = 1 arm until delivery, replacement, cancellation or stop"]
#[doc = "Cost = 1 clock comparison and at most one action per request"]
#[doc = "Failure = Cancellation drops pending work and stop permanently prevents rearming."]
#[doc = "Recovery = Resume saved state only on the same clock."]
#[doc = "Late events = An earlier wake can release only the current action after its own deadline."]
#[doc = "Authorize Initialize by timer owner -> none"]
#[doc = "Authorize Arm by timer owner -> none"]
#[doc = "Authorize Cancel by timer owner -> none"]
#[doc = "Authorize Poll by clock driver -> Effect"]
#[doc = "Authorize Flush by timer owner -> Effect"]
#[doc = "Authorize Stop by timer owner -> none"]
impl<At: Ord, Work: EffectDependencies> SingleEffectMachine for Deadline<At, Work> {
  type Input = ();
  type State = Self;
  type Request = Request<At, Work>;
  type Effect = Work;

  #[doc = "Resume only within the same clock epoch. Pass `None` after a clock reset."]
  fn initialize(_: &(), previous: Option<Self>) -> Result<SingleTransition<Self, Work>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self::Idle,
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, request: Self::Request) -> Result<SingleTransition<Self, Work>, Never> {
    let (next, effect) = match (state, request) {
      (Self::Stopped, _) | (_, Request::Stop) => (Self::Stopped, None),
      (_, Request::Arm { at, work }) => (Self::Armed { at, work }, None),
      (_, Request::Cancel) | (Self::Idle, Request::Poll(_) | Request::Flush) => {
        (Self::Idle, None)
      }
      (Self::Armed { work, .. }, Request::Flush) => (Self::Idle, Some(work)),
      (Self::Armed { at, work }, Request::Poll(now)) => return poll(at, work, now),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

fn poll<At: Ord, Work>(
  at: At,
  work: Work,
  now: At,
) -> Result<SingleTransition<Deadline<At, Work>, Work>, Never> {
  let (state, effect) = match now.cmp(&at) {
    Ordering::Less => (Deadline::Armed { at, work }, None),
    Ordering::Equal | Ordering::Greater => (Deadline::Idle, Some(work)),
  };

  Ok(SingleTransition { state, effect })
}
