//! Leaving the original control cancels the press, even if the pointer
//! returns before release. Scrolling alone leaves the press intact.

use console_core_iteration::RejectSome;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_draw_surface::PointerEvent;

#[derive(Clone, Copy)]
pub struct Press<A>(Option<A>);

impl<A> Default for Press<A> {
  fn default() -> Self {
    Self(None)
  }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Activate<A>(pub A);

impl<A> EffectDependencies for Activate<A> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

impl<A: Copy + PartialEq> Press<A> {
  pub fn event(
    &mut self,
    event: PointerEvent,
    hit: impl FnOnce((f64, f64)) -> Option<A>,
  ) -> Result<Option<A>, Never> {
    let Ok(point) = self.hit_point(event);
    let target = point.and_then(hit);
    let Ok(activated) = self.observe((event, target));
    Ok(activated.map(|Activate(action)| action))
  }

  fn hit_point(self, event: PointerEvent) -> Result<Option<(f64, f64)>, Never> {
    Ok(match (self.0, event) {
      (_, PointerEvent::Down { at }) | (Some(_), PointerEvent::Moved { at }) => Some(at),
      (None, PointerEvent::Moved { .. })
      | (
        _,
        PointerEvent::Up
        | PointerEvent::Left
        | PointerEvent::Cancelled
        | PointerEvent::Pinched { .. }
        | PointerEvent::Scrolled { .. },
      ) => None,
    })
  }
}

#[doc = "Owner = Panel button owner"]
#[doc = "Lifetime = 1 pointer press through release or cancellation"]
#[doc = "Cost = 1 target comparison and at most one activation per input"]
#[doc = "Failure = Moving off the target, leaving or pinching disarms the press."]
#[doc = "Recovery = A new down can arm a target."]
#[doc = "Late events = Up consumes the armed action. Repeated releases cannot activate it."]
#[doc = "Authorize Initialize by panel -> none"]
#[doc = "Authorize Request by hit-tested pointer -> Activate"]
impl<A: Copy + PartialEq> SingleEffectMachine for Press<A> {
  type Input = ();
  type State = Self;
  type Request = (PointerEvent, Option<A>);
  type Effect = Activate<A>;

  fn initialize((): &(), _: Option<Self>) -> Result<SingleTransition<Self, Activate<A>>, Never> {
    Ok(SingleTransition {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(
    mut state: Self,
    (event, target): Self::Request,
  ) -> Result<SingleTransition<Self, Activate<A>>, Never> {
    let effect = match event {
      PointerEvent::Down { .. } => {
        state.0 = target;
        None
      }
      PointerEvent::Moved { .. } => {
        state.0 = state.0.reject(|action| target != Some(*action));
        None
      }
      PointerEvent::Up => state.0.take().map(Activate),
      PointerEvent::Cancelled | PointerEvent::Left | PointerEvent::Pinched { .. } => {
        state.0 = None;
        None
      }
      PointerEvent::Scrolled { .. } => None,
    };

    Ok(SingleTransition { state, effect })
  }
}
