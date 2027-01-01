//! Only the latest repeating button owns the timer. A late tick offers one
//! step, then the next delay starts from that tick.

use console_core_computer_concepts::Equality;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use core::cmp::Ordering;

use super::{POLL, STEP_AFTER, STEP_FASTEST, STEP_FIRST, STEP_GATHER, Seconds, Wake};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) enum Repeat {
  #[default]
  Idle,
  Pressed {
    button: &'static str,
    until: Seconds,
    gap: Seconds,
  },
}

pub(super) enum Request {
  Start(&'static str),
  Release(&'static str),
  Tick(Seconds),
  Stop,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Due(pub &'static str);

impl EffectDependencies for Due {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

type Turn = SingleTransition<Repeat, Due>;

#[doc = "Owner = the input reader owns the repeating button"]
#[doc = "Lifetime = 1 turn per button event"]
#[doc = "Cost = 1 repeat per clock tick"]
#[doc = "Failure = stop repeat on cancellation"]
#[doc = "Recovery = restart the delay on a new press"]
#[doc = "Late events = ignore releases for a replaced button"]
#[doc = "Authorize Initialize by input reader -> none"]
#[doc = "Authorize Release by input reader -> none"]
#[doc = "Authorize Start by input reader -> none"]
#[doc = "Authorize Stop by input reader -> none"]
#[doc = "Authorize Tick by repeat timer -> Due"]
impl SingleEffectMachine for Repeat {
  type State = Self;
  type Input = ();
  type Request = Request;
  type Effect = Due;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn, Never> {
    Self::Idle.silent()
  }

  fn handle(state: Self, request: Request) -> Result<Turn, Never> {
    match request {
      Request::Start(button) => Self::Pressed {
        button,
        until: Seconds(STEP_AFTER),
        gap: Seconds(STEP_FIRST),
      }
      .silent(),
      Request::Release(button) => state.release(button),
      Request::Tick(elapsed) => state.tick(elapsed),
      Request::Stop => Self::Idle.silent(),
    }
  }
}

impl Repeat {
  fn silent(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: None,
    })
  }

  fn release(self, released: &'static str) -> Result<Turn, Never> {
    match self {
      Self::Idle => self.silent(),
      Self::Pressed { button, .. } => match Equality::from(button == released) {
        Equality::Equal => Self::Idle.silent(),
        Equality::Unequal => self.silent(),
      },
    }
  }

  fn tick(mut self, elapsed: Seconds) -> Result<Turn, Never> {
    let (button, until, gap) = match &mut self {
      Self::Idle => return self.silent(),
      Self::Pressed { button, until, gap } => (*button, until, gap),
    };
    until.0 -= elapsed.0;

    match until.0.partial_cmp(&0.0) {
      Some(Ordering::Greater) => self.silent(),
      Some(Ordering::Less | Ordering::Equal) | None => {
        *gap = Seconds((gap.0 * STEP_GATHER).max(STEP_FASTEST));
        *until = *gap;
        Ok(Turn {
          state: self,
          effect: Some(Due(button)),
        })
      }
    }
  }

  pub(super) fn wake(self) -> Result<Wake, Never> {
    Ok(match self {
      Self::Pressed { .. } => Wake::Within(POLL),
      Self::Idle => Wake::OnInput,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_replacement_has_its_own_delay_and_ignores_the_previous_release() {
    let mut repeat = Repeat::Idle;
    let half = Request::Tick(Seconds(STEP_AFTER / 2.0));
    assert_eq!(repeat.observe(Request::Start("left")), Ok(None));
    assert_eq!(repeat.observe(half), Ok(None));
    assert_eq!(repeat.observe(Request::Start("right")), Ok(None));
    assert_eq!(repeat.observe(Request::Release("left")), Ok(None));
    assert_eq!(
      repeat.observe(Request::Tick(Seconds(STEP_AFTER / 2.0))),
      Ok(None)
    );
    assert_eq!(
      repeat.observe(Request::Tick(Seconds(STEP_AFTER / 2.0))),
      Ok(Some(Due("right")))
    );
    assert_eq!(repeat.observe(Request::Release("right")), Ok(None));
    assert_eq!(repeat, Repeat::Idle);
    assert_eq!(repeat.observe(Request::Tick(Seconds(1.0))), Ok(None));
  }

  #[test]
  fn one_late_tick_cannot_queue_a_burst_and_stop_cancels_the_next_step() {
    let mut repeat = Repeat::Idle;
    assert_eq!(repeat.observe(Request::Start("up")), Ok(None));
    assert_eq!(
      repeat.observe(Request::Tick(Seconds(8.0))),
      Ok(Some(Due("up")))
    );
    assert_eq!(repeat.observe(Request::Tick(Seconds(0.0))), Ok(None));
    assert_eq!(repeat.observe(Request::Stop), Ok(None));
    assert_eq!(repeat.wake(), Ok(Wake::OnInput));
    assert_eq!(repeat.observe(Request::Tick(Seconds(8.0))), Ok(None));
  }
}
