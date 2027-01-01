//! A seat boundary invalidates the previous image even if the guest
//! stalls midway through painting its lock screen.
use super::{Duration, Instant, Never};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::ElapsedTime;
use std::cmp::Ordering;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Visibility {
  #[default]
  Visible,
  Drawing(Instant),
  Covered,
}

pub(super) enum Request {
  Boundary,
  Busy(Instant),
  Stable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Clear;

impl EffectDependencies for Clear {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

#[doc = "Owner = the preview owns the last visible frame"]
#[doc = "Lifetime = 1 turn per visibility event"]
#[doc = "Cost = 1 clear per transition to covered"]
#[doc = "Failure = cover the frame on a boundary or prolonged redraw"]
#[doc = "Recovery = restore visibility on a stable frame"]
#[doc = "Late events = covered frames ignore repeated busy signals"]
#[doc = "Authorize Initialize by window driver -> none"]
#[doc = "Authorize Boundary by privacy monitor -> Clear"]
#[doc = "Authorize Busy by render clock -> Clear"]
#[doc = "Authorize Stable by frame producer -> none"]
impl SingleEffectMachine for Visibility {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Clear;

  fn initialize(_: &(), previous: Option<Self>) -> Result<SingleTransition<Self, Clear>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(saved) => saved,
        None => Self::Visible,
      },
      effect: None,
    })
  }

  fn handle(current: Self, event: Request) -> Result<SingleTransition<Self, Clear>, Never> {
    use Request::*;
    use Visibility::*;
    let (state, effect) = match (current, event) {
      (_, Stable) => (Visible, None),
      (Covered, Boundary | Busy(_)) => (Covered, None),
      (_, Boundary) => (Covered, Some(Clear)),
      (Visible, Busy(now)) => (Drawing(now), None),
      (Drawing(start), Busy(now)) => {
        let Ok(next) = redraw(start, now);
        next
      }
    };
    Ok(SingleTransition { state, effect })
  }
}

fn redraw(start: Instant, now: Instant) -> Result<(Visibility, Option<Clear>), Never> {
  let elapsed = now.time_since_or_zero(start);

  Ok(match elapsed.cmp(&Duration::from_millis(250)) {
    Ordering::Less => (Visibility::Drawing(start), None),
    Ordering::Equal | Ordering::Greater => (Visibility::Covered, Some(Clear)),
  })
}

#[cfg(test)]
mod tests {
  use super::super::SystemMonotonicClock;
  use super::*;

  #[test]
  fn a_boundary_clears_immediately_and_recovery_requires_a_stable_frame() {
    let Ok(start) = SystemMonotonicClock::observe();
    let mut state = Visibility::default();
    assert_eq!(state.observe(Request::Busy(start)), Ok(None));
    assert_eq!(state.observe(Request::Boundary), Ok(Some(Clear)));
    assert_eq!(state.observe(Request::Busy(start)), Ok(None));
    assert_eq!(state.observe(Request::Boundary), Ok(None));
    assert_eq!(state, Visibility::Covered);
    assert_eq!(state.observe(Request::Stable), Ok(None));
    assert_eq!(state, Visibility::Visible);
  }

  #[test]
  fn a_stalled_writer_cannot_reset_its_deadline_on_every_poll() {
    let Ok(start) = SystemMonotonicClock::observe();
    let mut state = Visibility::default();

    for (ms, expected) in [(0, None), (249, None), (250, Some(Clear)), (500, None)] {
      let now = start + Duration::from_millis(ms);
      assert_eq!(state.observe(Request::Busy(now)), Ok(expected));
    }
  }
}
