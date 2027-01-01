use super::{Configuration, Timing};
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;
use console_operating_system::wayland::server::protocol::wl_buffer::WlBuffer;

pub(super) struct Frame;

#[derive(Default)]
pub(super) enum State {
  Offered(Configuration),
  Admitting,
  Pending,
  Ready,
  #[default]
  Failed,
}

pub(super) enum Request {
  Copy { buffer: WlBuffer, timing: Timing },
  Admitted(Result<(), AdmissionFault>),
  Presented(Result<Presentation, CopyFault>),
}

pub(super) enum AdmissionFault {
  InvalidBuffer,
  Unavailable,
}

#[derive(Debug)]
pub(super) enum OutputFault {
  NotFound,
  GeometryChanged,
}

#[derive(Debug)]
pub(super) enum CopyFault {
  OutputUnavailable,
  Output(OutputFault),
  CopyFailed(std::io::Error),
}

pub(super) struct Presentation {
  pub(super) time: Duration,
  pub(super) damage: Option<Size<u32>>,
}

pub(super) struct Work {
  pub(super) buffer: WlBuffer,
  pub(super) spec: Configuration,
  pub(super) timing: Timing,
}

pub(super) enum Notice {
  Ready(Presentation),
  Failed,
  AlreadyUsed,
  InvalidBuffer,
}

pub(super) enum Effect {
  Queue(Work),
  Notify(Notice),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

#[doc = "Reject unknown services."]
#[doc = "Owner = screencopy frame owner"]
#[doc = "Lifetime = 1 admitted copy through presentation"]
#[doc = "Cost = 1 queue or protocol action per turn"]
#[doc = "Failure = Notify the client when admission or presentation fails"]
#[doc = "Recovery = Create a fresh frame after failure"]
#[doc = "Late events = Only pending work accepts a presentation"]
#[doc = "Authorize Initialize by compositor -> none"]
#[doc = "Authorize Admitted by copy queue -> Notify"]
#[doc = "Authorize Copy by frame client -> Queue, Notify"]
#[doc = "Authorize Presented by output driver -> Notify"]
impl SingleEffectMachine for Frame {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _: &(),
    previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: match previous {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => crate::screencopy::frame::State::Failed,
      },
      effect: None,
    })
  }

  fn handle(state: State, request: Request) -> Result<SingleTransition<State, Effect>, Never> {
    let (state_2, effect) = match (state, request) {
      (State::Offered(spec), Request::Copy { buffer, timing }) => (
        State::Admitting,
        Some(Effect::Queue(Work {
          buffer,
          spec,
          timing,
        })),
      ),
      (
        used @ (State::Admitting | State::Pending | State::Ready | State::Failed),
        Request::Copy { .. },
      ) => (used, Some(Effect::Notify(Notice::AlreadyUsed))),
      (State::Admitting, Request::Admitted(Ok(()))) => (State::Pending, None),
      (State::Admitting, Request::Admitted(Err(fault))) => {
        let notice = match fault {
          AdmissionFault::InvalidBuffer => Notice::InvalidBuffer,
          AdmissionFault::Unavailable => Notice::Failed,
        };
        (State::Failed, Some(Effect::Notify(notice)))
      }
      (State::Pending, Request::Presented(Ok(presentation))) => (
        State::Ready,
        Some(Effect::Notify(Notice::Ready(presentation))),
      ),
      (
        State::Pending,
        Request::Presented(Err(
          CopyFault::OutputUnavailable | CopyFault::Output(_) | CopyFault::CopyFailed(_),
        )),
      ) => (State::Failed, Some(Effect::Notify(Notice::Failed))),
      (
        unchanged @ (State::Offered(_) | State::Pending | State::Ready | State::Failed),
        Request::Admitted(_),
      )
      | (
        unchanged @ (State::Offered(_) | State::Admitting | State::Ready | State::Failed),
        Request::Presented(_),
      ) => (unchanged, None),
    };

    Ok(SingleTransition {
      state: state_2,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unavailable_pending_capture_only_reports_failure_once() {
    let Ok(admitted) = Frame::handle(State::Admitting, Request::Admitted(Ok(())));
    assert!(matches!(admitted.state, State::Pending));
    assert!(admitted.effect.is_none());

    let Ok(retired) = Frame::handle(
      admitted.state,
      Request::Presented(Err(CopyFault::OutputUnavailable)),
    );
    assert!(matches!(retired.state, State::Failed));
    assert!(matches!(
      retired.effect,
      Some(Effect::Notify(Notice::Failed))
    ));

    let Ok(late) = Frame::handle(
      retired.state,
      Request::Presented(Ok(Presentation {
        time: Duration::ZERO,
        damage: None,
      })),
    );
    assert!(matches!(late.state, State::Failed));
    assert!(late.effect.is_none());
  }
}
