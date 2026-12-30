//! Request bytes from the supplied source of randomness.

#![no_std]
#![forbid(unsafe_code)]

use console_core_schedules::{Cursor, Decision, Elapsed, Policy};
use console_core_state_machine::{Never, portable::Effect};
use console_core_time::{Duration, DurationArithmetic};

pub use console_core_randomness::Randomness;

#[must_use = "fill the entire buffer from the system entropy source"]
pub fn random_bytes<P: Randomness>(output: &mut [u8]) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.fill(output)
}

#[derive(Clone, Copy)]
pub struct Jittered<P, const N: usize>(P, [u8; N]);

pub struct Steps<C, const N: usize>(C, core::array::IntoIter<u8, N>);

#[doc = "Draw a bounded delay sequence at construction. Build a fresh sequence for each independent retrying client."]
#[must_use = "this effect does nothing until it is run"]
pub fn jittered<const N: usize, P: Policy, R: Randomness>(
  policy: P,
) -> impl Effect<Jittered<P, N>, R::Error, R> {
  move |source: &mut R| {
    let mut samples = [0_u8; N];
    random_bytes(&mut samples).run(source)?;
    Ok(Jittered(policy, samples))
  }
}

impl<P: Policy, const N: usize> Policy for Jittered<P, N> {
  type State = Steps<P::State, N>;

  fn begin(self) -> Result<Self::State, Never> {
    let Ok(inner) = self.0.begin();
    Ok(Steps(inner, self.1.into_iter()))
  }
}

impl<C: Cursor, const N: usize> Cursor for Steps<C, N> {
  fn advance(&mut self, elapsed: Elapsed) -> Result<Decision, Never> {
    let sample = match self.1.next() {
      Some(value) => value,
      None => return Ok(Decision::Finished),
    };
    let Ok(next) = self.0.advance(elapsed);
    Ok(match next {
      Decision::Finished => Decision::Finished,
      Decision::Continue(gap) => {
        let reduction = gap.checked_div(256).map_or(Duration::ZERO, |unit| {
          unit.within_limits_multiply(u32::from(sample))
        });
        Decision::Continue(gap.within_limits_subtract(reduction))
      }
    })
  }
}
