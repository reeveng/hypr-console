//! The display owns the current picture until an install changes it.
//! Advance runs synchronously. Its reply settles before the next driver event.

use super::{Display, Timing};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, ElapsedTime};
use console_operating_system_waiting::clock::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
  Still,
  Due(Instant),
  Advancing,
}

pub enum Update {
  Changed(Timing, Instant),
  Woke(Instant, Display),
  Advanced(Timing, Instant),
  Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
  Present,
  Advance,
}

impl EffectDependencies for Frame {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Present => &[Service::Display],
      Self::Advance => &[Service::Clock],
    })
  }
}

impl Playback {
  pub(super) fn wait(self, display: Display, now: Instant) -> Result<Option<Duration>, Never> {
    Ok(match (self, display) {
      (_, Display::Dirty) => Some(Duration::ZERO),
      (Self::Due(due), Display::Ready) => Some(due.time_since_or_zero(now)),
      (Self::Still | Self::Advancing, Display::Ready) | (_, Display::Waiting) => None,
    })
  }

  fn ready(self, now: Instant) -> Result<SingleTransition<Self, Frame>, Never> {
    let (state, effect) = match self {
      Self::Still | Self::Advancing => (self, None),
      Self::Due(at) => match now.cmp(&at) {
        std::cmp::Ordering::Less => (self, None),
        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
          (Self::Advancing, Some(Frame::Advance))
        }
      },
    };

    Ok(SingleTransition { state, effect })
  }

  fn schedule(timing: Timing, now: Instant) -> Result<Self, Never> {
    Ok(match timing {
      Timing::Still => Self::Still,
      Timing::Moving(delay) => match now.checked_add(delay) {
        Some(next) => Self::Due(next),
        None => Self::Still,
      },
    })
  }
}

#[doc = "Owner = the wallpaper player owns the frame deadline"]
#[doc = "Lifetime = 1 turn per playback event"]
#[doc = "Cost = 1 frame action per update"]
#[doc = "Failure = wait while the display is unavailable"]
#[doc = "Recovery = present again when the display is dirty"]
#[doc = "Late events = accept advances only while advancing"]
#[doc = "Authorize Initialize by session -> none"]
#[doc = "Authorize Advanced by frame driver -> Present"]
#[doc = "Authorize Changed by session -> Present"]
#[doc = "Authorize Clear by session -> Present"]
#[doc = "Authorize Woke by display driver -> Present, Advance"]
impl SingleEffectMachine for Playback {
  type Input = ();
  type State = Self;
  type Request = Update;
  type Effect = Frame;

  fn initialize((): &(), _: Option<Self>) -> Result<SingleTransition<Self, Frame>, Never> {
    Ok(SingleTransition {
      state: Self::Still,
      effect: None,
    })
  }

  fn handle(state: Self, request: Update) -> Result<SingleTransition<Self, Frame>, Never> {
    let (next_state, effect) = match (state, request) {
      (_, Update::Changed(timing, now)) | (Self::Advancing, Update::Advanced(timing, now)) => {
        let Ok(next) = Self::schedule(timing, now);
        (next, Some(Frame::Present))
      }
      (_, Update::Clear) => (Self::Still, Some(Frame::Present)),
      (_, Update::Woke(_, Display::Dirty)) => (state, Some(Frame::Present)),
      (_, Update::Woke(now, Display::Ready)) => return state.ready(now),
      (_, Update::Woke(_, Display::Waiting))
      | (Self::Still | Self::Due(_), Update::Advanced(..)) => (state, None),
    };

    Ok(SingleTransition {
      state: next_state,
      effect,
    })
  }
}
