//! Portable compositor policy for surfaces, input, and floating gestures.
//!
//! A surface adapter reports commits, buffer changes, and acceptance of
//! configurations. The compositor supplies the desired geometry and dispatches
//! the effects. Each adapter owns its platform messages, handles, and buffers.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(kani)]
#[path = "../proofs/pointer_constraint.rs"]
mod pointer_constraint;

pub mod floating;
pub mod frame;
pub mod input;
pub use console_core_display_modes::output;
pub mod popup;
pub mod rendering;
pub mod session;
pub mod transfer;
pub mod window;

use console_core_geometry::Rectangle;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Configure {
  pub serial: u32,
  pub window: WindowState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMode {
  Tiled,
  Fullscreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
  Active,
  Inactive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowState {
  pub area: Rectangle<i32>,
  pub mode: WindowMode,
  pub activation: Activation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
  WaitingForCommit,
  NeedsConfigure,
  Awaiting {
    pending: Configure,
    previous: Option<WindowState>,
  },
  Ready(WindowState),
}

#[derive(Debug, Clone, Copy)]
pub enum SurfaceRequest<Configuration> {
  Commit,
  Attach,
  Detach,
  OfferConfigure(Configuration),
  Acknowledge(u32),
  Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceEffect<Configuration> {
  Configure(Configuration),
  ReadBuffer,
  Unmap,
  UnconfiguredBuffer,
  InvalidSerial,
  Close,
}

impl<Configuration> EffectDependencies for SurfaceEffect<Configuration> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

pub type Request = SurfaceRequest<Configure>;
pub type Effect = SurfaceEffect<Configure>;

pub struct Toplevel;

#[doc = "Reject unknown services."]
#[doc = "Owner = compositor surface role"]
#[doc = "Lifetime = 1 surface through close"]
#[doc = "Cost = 1 configuration or buffer decision per request"]
#[doc = "Failure = Reject invalid serials and unconfigured buffers"]
#[doc = "Recovery = Configure before accepting a new buffer"]
#[doc = "Late events = Only the outstanding serial can advance configuration"]
#[doc = "Authorize Initialize by role owner -> none"]
#[doc = "Authorize Acknowledge by surface client -> InvalidSerial"]
#[doc = "Authorize Attach by surface client -> ReadBuffer, UnconfiguredBuffer"]
#[doc = "Authorize Close by compositor -> Close"]
#[doc = "Authorize Commit by surface client -> none"]
#[doc = "Authorize Detach by surface client -> Unmap"]
#[doc = "Authorize OfferConfigure by compositor -> Configure"]
impl SingleEffectMachine for Toplevel {
  type Input = ();
  type State = Phase;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _: &(),
    previous: Option<Phase>,
  ) -> Result<SingleTransition<Phase, Effect>, Never> {
    Ok(match previous {
      Some(state) => SingleTransition {
        state,
        effect: None,
      },
      None => SingleTransition {
        state: Phase::WaitingForCommit,
        effect: None,
      },
    })
  }

  fn handle(state: Phase, request: Request) -> Result<SingleTransition<Phase, Effect>, Never> {
    let Ok((next, effect)) = match request {
      Request::Commit => state.committed(),
      Request::Attach => state.attachment(),
      Request::Detach => state.detached(),
      Request::OfferConfigure(configure) => state.offer(configure),
      Request::Acknowledge(serial) => state.acknowledge(serial),
      Request::Close => Ok((state, Some(Effect::Close))),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

impl Phase {
  fn committed(self) -> Result<(Self, Option<Effect>), Never> {
    let state = match self {
      Self::WaitingForCommit => Self::NeedsConfigure,
      Self::NeedsConfigure | Self::Awaiting { .. } | Self::Ready(_) => self,
    };

    Ok((state, None))
  }

  fn attachment(self) -> Result<(Self, Option<Effect>), Never> {
    let effect = match self {
      Self::Ready(_)
      | Self::Awaiting {
        previous: Some(_), ..
      } => Effect::ReadBuffer,
      Self::WaitingForCommit | Self::NeedsConfigure | Self::Awaiting { previous: None, .. } => {
        Effect::UnconfiguredBuffer
      }
    };

    Ok((self, Some(effect)))
  }

  fn detached(self) -> Result<(Self, Option<Effect>), Never> {
    Ok(match self {
      Self::WaitingForCommit => (Self::NeedsConfigure, None),
      Self::NeedsConfigure | Self::Awaiting { .. } | Self::Ready(_) => {
        (Self::WaitingForCommit, Some(Effect::Unmap))
      }
    })
  }

  fn offer(self, configure: Configure) -> Result<(Self, Option<Effect>), Never> {
    let previous = match self {
      Self::WaitingForCommit | Self::Awaiting { .. } => return Ok((self, None)),
      Self::Ready(area) => Some(area),
      Self::NeedsConfigure => None,
    };
    let effect = (previous != Some(configure.window)).then_some(Effect::Configure(configure));

    Ok(match effect {
      Some(sent) => (
        Self::Awaiting {
          pending: configure,
          previous,
        },
        Some(sent),
      ),
      None => (self, None),
    })
  }

  fn acknowledge(self, serial: u32) -> Result<(Self, Option<Effect>), Never> {
    let accepted = match self {
      Self::Awaiting { pending, .. } => (pending.serial == serial).then_some(pending.window),
      Self::Ready(_) | Self::WaitingForCommit | Self::NeedsConfigure => None,
    };

    Ok(match accepted {
      Some(area) => (Self::Ready(area), None),
      None => (self, Some(Effect::InvalidSerial)),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn buffers_are_requested_only_after_the_initial_configure_is_acknowledged() {
    let Ok(initial) = Toplevel::initialize(&(), None);
    let Ok(early) = Toplevel::handle(initial.state, Request::Attach);
    let Ok(committed) = Toplevel::handle(early.state, Request::Commit);
    let configure = Configure {
      serial: 12,
      window: WindowState {
        area: Rectangle::default(),
        mode: WindowMode::Tiled,
        activation: Activation::Inactive,
      },
    };
    let Ok(offered) = Toplevel::handle(committed.state, Request::OfferConfigure(configure));
    let Ok(wrong) = Toplevel::handle(offered.state, Request::Acknowledge(13));
    let Ok(acknowledged) = Toplevel::handle(wrong.state, Request::Acknowledge(12));
    let Ok(attached) = Toplevel::handle(acknowledged.state, Request::Attach);
    let Ok(detached) = Toplevel::handle(attached.state, Request::Detach);

    assert_eq!(early.effect, Some(Effect::UnconfiguredBuffer));
    assert_eq!(offered.effect, Some(Effect::Configure(configure)));
    assert_eq!(wrong.effect, Some(Effect::InvalidSerial));
    assert_eq!(wrong.state, offered.state);
    assert_eq!(attached.effect, Some(Effect::ReadBuffer));
    assert_eq!(detached.effect, Some(Effect::Unmap));
    assert_eq!(detached.state, Phase::WaitingForCommit);
  }

  #[test]
  fn fullscreen_state_requires_configure_even_when_geometry_is_identical() {
    let tiled = WindowState {
      area: Rectangle::default(),
      mode: WindowMode::Tiled,
      activation: Activation::Inactive,
    };
    let requested = Configure {
      serial: 1,
      window: WindowState {
        mode: WindowMode::Fullscreen,
        ..tiled
      },
    };
    let Ok(result) = Toplevel::handle(Phase::Ready(tiled), Request::OfferConfigure(requested));
    assert_eq!(result.effect, Some(Effect::Configure(requested)));
  }
}
