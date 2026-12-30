//! An exclusive turn permits one recovery probe after the cooldown.
//! Only provider failures counted by the supplied classification open the circuit.
#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::Never;
use console_core_state_machine::portable::Effect;
use console_core_time::{Duration, DurationArithmetic};
use core::num::NonZeroU32;

#[derive(Clone, Copy)]
enum State {
  Closed(NonZeroU32),
  Open(Duration),
}

pub struct Circuit {
  threshold: NonZeroU32,
  cooldown: Duration,
  state: State,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
  Open(Duration),
  Operation(E),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Health {
  Unavailable,
  Responsive,
}

impl Circuit {
  pub fn new(threshold: NonZeroU32, cooldown: Duration) -> Result<Self, Never> {
    Ok(Self {
      threshold,
      cooldown,
      state: State::Closed(threshold),
    })
  }

  fn admission<E>(&self, now: Duration) -> Result<NonZeroU32, Failure<E>> {
    match self.state {
      State::Closed(count) => Ok(count),
      State::Open(opened) => {
        let elapsed = now.within_limits_subtract(opened);

        match self.cooldown.within_limits_subtract(elapsed) {
          Duration::ZERO => Ok(NonZeroU32::MIN),
          delay => Err(Failure::Open(delay)),
        }
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn protect<P: ?Sized, A, E>(
    &mut self,
    now: Duration,
    work: impl Effect<A, E, P>,
    classify: impl FnOnce(&E) -> Health,
  ) -> impl Effect<A, Failure<E>, P> {
    move |provider: &mut P| {
      let remaining = self.admission(now)?;
      let result = work.run(provider);
      let health = match &result {
        Ok(_) => Health::Responsive,
        Err(reason) => classify(reason),
      };
      let Ok(next) = self.next(health, remaining, now);
      self.state = next;
      result.map_err(Failure::Operation)
    }
  }

  fn next(&self, health: Health, remaining: NonZeroU32, now: Duration) -> Result<State, Never> {
    Ok(match health {
      Health::Responsive => State::Closed(self.threshold),
      Health::Unavailable => match remaining.get().checked_sub(1).and_then(NonZeroU32::new) {
        Some(left) => State::Closed(left),
        None => State::Open(now),
      },
    })
  }
}
