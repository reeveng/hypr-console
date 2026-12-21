use crate::time::Instant;

use super::RoundTripTimeEstimator;

pub(super) mod no_control;

pub(super) mod reno;

pub(super) trait Controller {
  fn window(&self) -> Option<u32>;

  fn set_remote_window(
    &mut self,
    _remote_window: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    Ok(())
  }

  fn on_ack(
    &mut self,
    _now: Instant,
    _len: u32,
    _rtt: &RoundTripTimeEstimator,
  ) -> core::result::Result<(), console_core_never::Never> {
    Ok(())
  }

  fn on_dup_ack(
    &mut self,
    _now: Instant,
    _len: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    Ok(())
  }

  fn on_rto(
    &mut self,
    _now: Instant,
    _in_flight: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    Ok(())
  }

  fn on_loss(
    &mut self,
    _now: Instant,
    _in_flight: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    Ok(())
  }

  fn pre_transmit(
    &mut self,
    _now: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    Ok(())
  }

  fn post_transmit(
    &mut self,
    _now: Instant,
    _len: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    Ok(())
  }

  fn set_mss(&mut self, _mss: u32) -> core::result::Result<(), console_core_never::Never> {
    Ok(())
  }
}

#[derive(Debug)]
pub(super) enum AnyController {
  None(no_control::NoControl),

  Reno(reno::Reno),
}

impl AnyController {
  #[inline]
  pub fn new() -> core::result::Result<Self, console_core_never::Never> {
    let Ok(reno) = reno::Reno::new();
    Ok(AnyController::Reno(reno))
  }

  #[inline]
  pub fn inner_mut(
    &mut self,
  ) -> core::result::Result<&mut dyn Controller, console_core_never::Never> {
    Ok(match self {
      AnyController::None(n) => n,

      AnyController::Reno(r) => r,
    })
  }

  #[inline]
  pub fn inner(&self) -> core::result::Result<&dyn Controller, console_core_never::Never> {
    Ok(match self {
      AnyController::None(n) => n,

      AnyController::Reno(r) => r,
    })
  }
}
