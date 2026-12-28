//! One live capture grant and a bounded latest-frame mailbox per camera.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_program_contract::services::{
  Delivery, Grant, Subscription,
  devices::{Capture, Sample},
  kernel::Fault,
};

pub struct Camera<F, T> {
  grant: Grant,
  available: F,
  serial: u64,
  stream: Option<Stream<T>>,
}

struct Stream<T> {
  id: Subscription,
  latest: Option<Sample<T>>,
}

impl<F, T> Camera<F, T> {
  pub fn bind(grant: Grant, available: F) -> Result<Self, Never> {
    Ok(Self {
      grant,
      available,
      serial: 0,
      stream: None,
    })
  }

  fn active(&mut self, stream: Subscription) -> Result<&mut Stream<T>, Fault> {
    let active = self.stream.as_mut().ok_or(Fault::Stale)?;

    match active.id.0.cmp(&stream.0) {
      core::cmp::Ordering::Equal => Ok(active),
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => Err(Fault::Stale),
    }
  }

  pub fn deliver(&mut self, stream: Subscription, sample: Sample<T>) -> Result<(), Fault> {
    let active = self.active(stream)?;
    active.latest = Some(sample);
    Ok(())
  }
}

impl<F: Eq, T> Capture for Camera<F, T> {
  type Format = F;
  type Value = T;

  fn start(&mut self, grant: Grant, format: F) -> Result<Subscription, Fault> {
    match (grant == self.grant, format == self.available, &self.stream) {
      (false, _, _) => return Err(Fault::Denied),
      (true, false, _) => return Err(Fault::Unsupported),
      (true, true, Some(_)) => return Err(Fault::Busy),
      (true, true, None) => {}
    }

    let next = self.serial.checked_add(1).ok_or(Fault::Exhausted)?;
    self.serial = next;
    let id = Subscription(self.serial);
    self.stream = Some(Stream { id, latest: None });
    Ok(id)
  }

  fn sample(&mut self, stream: Subscription) -> Result<Delivery<Sample<T>>, Fault> {
    let active = self.active(stream)?;
    Ok(match active.latest.take() {
      Some(sample) => Delivery::Fragment(sample),
      None => Delivery::CaughtUp,
    })
  }

  fn stop(&mut self, stream: Subscription) -> Result<(), Fault> {
    self.active(stream)?;
    self.stream = None;
    Ok(())
  }
}
