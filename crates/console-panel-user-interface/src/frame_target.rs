//! A submitted frame is current only for the surface that it was painted for.

use console_core_geometry::Size;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_draw_surface::{Scale, Surface, Visible};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Target {
  pub(super) logical: Size<u32>,
  scale: Scale,
}

impl Target {
  #[cfg(test)]
  pub(super) const EXAMPLE: Self = Self {
    logical: Size {
      width: 640,
      height: 480,
    },
    scale: Scale::ONE,
  };

  pub(super) fn current(surface: &Surface) -> Result<Option<Self>, Never> {
    let Ok(logical) = surface.logical();

    logical.map(|size| Self::at(surface, size)).transpose()
  }

  pub(super) fn at(surface: &Surface, logical: Size<u32>) -> Result<Self, Never> {
    let Ok(scale) = surface.scale();

    Ok(Self { logical, scale })
  }
}

#[derive(Clone, Copy)]
pub(super) enum Frame {
  Waiting,
  Submitted(Target),
}

pub(super) enum Scene {
  Same,
  Different,
}

pub(super) enum Request {
  Display(Target, Scene),
  Submitted(Target),
}

pub(super) struct Paint(pub(super) Target);

impl EffectDependencies for Paint {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Compositor])
  }
}

#[doc = "Reject unknown services."]
#[doc = "Owner = Document window"]
#[doc = "Lifetime = 1 window surface"]
#[doc = "Cost = 1 paint at most per display request"]
#[doc = "Failure = An unsuccessful draw does not submit a target."]
#[doc = "Recovery = A later display request can repaint the pending target."]
#[doc = "Late events = The driver submits only after synchronous drawing completes."]
#[doc = "Authorize Initialize by window driver -> none"]
#[doc = "Authorize Display by window driver -> Paint"]
#[doc = "Authorize Submitted by frame presenter -> none"]
impl SingleEffectMachine for Frame {
  type Input = Option<Target>;
  type State = Self;
  type Request = Request;
  type Effect = Paint;

  fn initialize(
    target: &Option<Target>,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Paint>, Never> {
    let state = match (*target, previous) {
      (Some(first), _) => Self::Submitted(first),
      (None, Some(state)) => state,
      (None, None) => Self::Waiting,
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, request: Request) -> Result<SingleTransition<Self, Paint>, Never> {
    Ok(match request {
      Request::Display(target, scene) => {
        let effect = match (state, scene) {
          (Self::Submitted(previous), Scene::Same) => {
            (previous != target).then_some(Paint(target))
          }
          (Self::Waiting, _) | (Self::Submitted(_), Scene::Different) => Some(Paint(target)),
        };

        SingleTransition { state, effect }
      }
      Request::Submitted(target) => SingleTransition {
        state: Self::Submitted(target),
        effect: None,
      },
    })
  }
}

impl Frame {
  pub(super) fn submit<Context, Error>(
    turn: SingleTransition<Self, Paint>,
    context: Context,
    render: impl FnOnce(Context, Target) -> Result<(), Error>,
  ) -> Result<Self, Error> {
    let target = match turn.effect {
      Some(Paint(target)) => target,
      None => return Ok(turn.state),
    };
    render(context, target)?;
    let Ok(submitted) = Self::handle(turn.state, Request::Submitted(target));

    Ok(submitted.state)
  }

  pub(super) fn visible(self) -> Result<Visible, Never> {
    Ok(match self {
      Self::Waiting => Visible::NotYet,
      Self::Submitted(_) => Visible::Yes,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unpainted_window_and_a_window_resized_by_the_keyboard_both_need_paint() {
    let screen = Target {
      logical: Size {
        width: 1024,
        height: 640,
      },
      scale: Scale::ONE,
    };
    let above_keyboard = Target {
      logical: Size {
        width: 1024,
        height: 340,
      },
      ..screen
    };
    let Ok(opening) = Frame::handle(Frame::Waiting, Request::Display(screen, Scene::Same));
    let Ok(same) = Frame::handle(
      Frame::Submitted(screen),
      Request::Display(screen, Scene::Same),
    );
    let Ok(resized) = Frame::handle(
      Frame::Submitted(screen),
      Request::Display(above_keyboard, Scene::Same),
    );

    assert_eq!(opening.effect.map(|Paint(target)| target), Some(screen));
    assert!(same.effect.is_none());
    assert_eq!(
      resized.effect.map(|Paint(target)| target),
      Some(above_keyboard),
    );
  }

  #[test]
  fn scale_changes_request_a_new_frame_even_when_the_scene_stays_the_same() {
    let Ok(scale) = Scale::of(150);
    let first = Target::EXAMPLE;
    let next = Target { scale, ..first };
    let Ok(opening) = Frame::initialize(&Some(first), None);
    let Ok(changed) = Frame::handle(opening.state, Request::Display(next, Scene::Same));

    assert_eq!(changed.effect.map(|Paint(target)| target), Some(next));

    let Ok(retry) = Frame::handle(changed.state, Request::Display(next, Scene::Same));

    assert!(retry.effect.is_some());

    let Ok(done) = Frame::handle(retry.state, Request::Submitted(next));
    let Ok(same) = Frame::handle(done.state, Request::Display(next, Scene::Same));
    let Ok(edited) = Frame::handle(done.state, Request::Display(next, Scene::Different));
    let Ok(returned) = Frame::handle(done.state, Request::Display(first, Scene::Same));

    assert!(same.effect.is_none());
    assert!(edited.effect.is_some());
    assert_eq!(returned.effect.map(|Paint(target)| target), Some(first));
  }
}
