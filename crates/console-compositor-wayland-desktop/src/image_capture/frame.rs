//! The protocol state of one image capture frame.

use console_compositor_wayland_buffers::{Buffer, CaptureConstraint};
use console_core_geometry::{Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine, SingleTransition};
use console_core_time::Duration;
use console_operating_system::wayland::protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_frame_v1::{
  Error, ExtImageCopyCaptureFrameV1, FailureReason,
};
use console_operating_system::wayland::server::Resource;
use console_operating_system::wayland::server::protocol::{wl_buffer::WlBuffer, wl_output};

pub(super) struct Frame {
  pub(super) wire: ExtImageCopyCaptureFrameV1,
  state: State,
}

#[derive(Default)]
enum State {
  #[default]
  AwaitingBuffer,
  Attached(WlBuffer),
  Pending(WlBuffer),
  Copying,
  Finished,
}

pub(super) enum ClientRequest {
  Attach(WlBuffer),
  Damage(Rectangle<i32>),
  Capture(Size<u32>),
}

pub(super) enum CopyOutcome {
  Ready { when: Duration, size: Size<u32> },
  AwaitingRevision(WlBuffer),
  Failed(FailureReason),
}

pub(super) enum Request {
  Client(ClientRequest),
  Present,
  Copied(CopyOutcome),
  Retire,
}

struct Capture;

enum Violation {
  AlreadyCaptured,
  InvalidDamage,
  MissingBuffer,
}

enum Effect {
  Copy(WlBuffer),
  Ready { when: Duration, size: Size<u32> },
  Failed(FailureReason),
  Rejected(Violation),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Copy(_) => &[Service::Display, Service::FileSystem, Service::Clock],
      Self::Ready { .. } | Self::Failed(_) | Self::Rejected(_) => &[Service::Display],
    })
  }
}

type Turn = SingleTransition<State, Effect>;

#[doc = "Owner = image capture frame resource"]
#[doc = "Lifetime = 1 frame through retirement"]
#[doc = "Cost = 1 buffer copy per presentation"]
#[doc = "Failure = Report invalid requests and failed copies"]
#[doc = "Recovery = Wait for a new revision or allocate a fresh frame"]
#[doc = "Late events = Only an active copy can deliver pixels"]
#[doc = "Authorize Initialize by capture manager -> none"]
#[doc = "Authorize Client by frame client -> Rejected, Failed"]
#[doc = "Authorize Copied by copy driver -> Ready, Failed"]
#[doc = "Authorize Present by output owner -> Copy"]
#[doc = "Authorize Retire by session owner -> Failed"]
impl SingleEffectMachine for Capture {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_: &(), previous: Option<State>) -> Result<Turn, Never> {
    let state = match previous {
      Some(state) => state,
      None => State::AwaitingBuffer,
    };

    Ok(Turn {
      state,
      effect: None,
    })
  }

  fn handle(previous: State, request: Request) -> Result<Turn, Never> {
    let (state, effect) = match (previous, request) {
      (current, Request::Client(client)) => return current.client(client),
      (State::Pending(buffer), Request::Present) => (State::Copying, Some(Effect::Copy(buffer))),
      (State::Copying, Request::Copied(CopyOutcome::Ready { when, size })) => {
        (State::Finished, Some(Effect::Ready { when, size }))
      }
      (State::Copying, Request::Copied(CopyOutcome::AwaitingRevision(buffer))) => {
        (State::Pending(buffer), None)
      }
      (State::Copying, Request::Copied(CopyOutcome::Failed(reason))) => {
        (State::Finished, Some(Effect::Failed(reason)))
      }
      (State::Pending(_) | State::Copying, Request::Retire) => (
        State::Finished,
        Some(Effect::Failed(FailureReason::Stopped)),
      ),
      (unchanged, Request::Present | Request::Copied(_) | Request::Retire) => (unchanged, None),
    };

    Ok(Turn { state, effect })
  }
}

impl State {
  fn client(self, request: ClientRequest) -> Result<Turn, Never> {
    let (state, effect) = match (self, request) {
      (active @ (Self::Pending(_) | Self::Copying | Self::Finished), _) => {
        (active, Some(Effect::Rejected(Violation::AlreadyCaptured)))
      }
      (Self::AwaitingBuffer | Self::Attached(_), ClientRequest::Attach(buffer)) => {
        (Self::Attached(buffer), None)
      }
      (waiting, ClientRequest::Damage(area)) => {
        let Ok(fault) = Self::client_for_damage(area);

        (waiting, fault)
      }
      (Self::AwaitingBuffer, ClientRequest::Capture(_)) => (
        Self::AwaitingBuffer,
        Some(Effect::Rejected(Violation::MissingBuffer)),
      ),
      (Self::Attached(buffer), ClientRequest::Capture(size)) => {
        let compatibility = buffer
          .data::<Buffer>()
          .map(|backing| backing.check_capture(size));

        match compatibility {
          Some(Ok(())) => (Self::Pending(buffer), None),
          Some(Err(
            CaptureConstraint::Format | CaptureConstraint::Size | CaptureConstraint::Stride,
          ))
          | None => (
            Self::Finished,
            Some(Effect::Failed(FailureReason::BufferConstraints)),
          ),
        }
      }
    };

    Ok(Turn { state, effect })
  }

  fn client_for_damage(area: Rectangle<i32>) -> Result<Option<Effect>, Never> {
    Ok(
      match (
        area.origin.x,
        area.origin.y,
        area.size.width,
        area.size.height,
      ) {
        (0.., 0.., 1.., 1..) => None,
        _ => Some(Effect::Rejected(Violation::InvalidDamage)),
      },
    )
  }
}

impl Frame {
  pub(super) fn new(wire: ExtImageCopyCaptureFrameV1) -> Result<Self, Never> {
    let Ok(Turn { state, effect: _ }) = Capture::initialize(&(), None);

    Ok(Self { wire, state })
  }

  pub(super) fn request(&mut self, request: Request) -> Result<Option<WlBuffer>, Never> {
    let previous = std::mem::take(&mut self.state);
    let Ok(Turn { state, effect }) = Capture::handle(previous, request);
    self.state = state;

    match effect {
      Some(Effect::Copy(buffer)) => return Ok(Some(buffer)),
      Some(Effect::Failed(reason)) => self.wire.failed(reason),
      Some(Effect::Ready { when, size }) => {
        let Ok(()) = self.ready(when, size);
      }
      Some(Effect::Rejected(problem)) => {
        let (error, message) = match problem {
          Violation::AlreadyCaptured => {
            (Error::AlreadyCaptured, "the capture was already requested")
          }
          Violation::InvalidDamage => {
            (Error::InvalidBufferDamage, "invalid image capture damage")
          }
          Violation::MissingBuffer => (Error::NoBuffer, "attach a buffer before capturing"),
        };
        self.wire.post_error(error, message);
      }
      None => {}
    }

    Ok(None)
  }

  fn ready(&self, when: Duration, size: Size<u32>) -> Result<(), Never> {
    let seconds = when.as_secs();
    let Ok(high) = fitted::<u64, u32>(seconds.wrapping_shr(u32::BITS));
    let Ok(low) = fitted::<u64, u32>(seconds & u64::from(u32::MAX));
    let Ok(width) = fitted(size.width);
    let Ok(height) = fitted(size.height);
    self.wire.transform(wl_output::Transform::Normal);
    self.wire.damage(0, 0, width, height);
    self.wire.presentation_time(high, low, when.subsec_nanos());
    self.wire.ready();

    Ok(())
  }
}
