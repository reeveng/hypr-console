//! Host services for the resident panel loop and its drawing workers.

use console_operating_system_waiting::clock::Instant;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::mpsc::{Receiver, RecvTimeoutError};

use console_operating_system_workers::{HostWorkers, Workers};
use console_core_never::Never;
use console_core_time::{Duration, MonotonicClock};
use console_operating_system::Effect;
use console_operating_system::descriptor_wait::{LocalPolling, Polling, Wake};
use console_operating_system_descriptors::WatchSource;
use console_panel_user_interface::surface::Drawing;
use console_operating_system_waiting::clock::SystemMonotonicClock;

pub trait Host: MonotonicClock<Instant = Instant> + Polling {
  type Workers: Workers<StartError = io::Error>;

  fn workers(&mut self) -> &mut Self::Workers;

  fn shutdown_signal(&mut self) -> Result<Option<OwnedFd>, Never>;

  fn drawing_lifetime(&mut self) -> io::Result<DrawingLifetime>;

  fn drawing_within(
    &mut self,
    drawing: &Receiver<Drawing>,
    remaining: Duration,
  ) -> Result<Drawing, RecvTimeoutError>;
}

pub struct DrawingLifetime {
  pub monitor: OwnedFd,
  pub drawing: OwnedFd,
}

#[derive(Default)]
pub struct LocalHost(HostWorkers);

impl MonotonicClock for LocalHost {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    SystemMonotonicClock.now()
  }
}

impl Polling for LocalHost {
  fn wait(
    &mut self,
    descriptors: &mut [WatchSource<'_>],
    timeout: Option<Duration>,
  ) -> io::Result<Wake> {
    LocalPolling.wait(descriptors, timeout)
  }
}

impl Host for LocalHost {
  type Workers = HostWorkers;

  fn workers(&mut self) -> &mut Self::Workers {
    &mut self.0
  }

  fn shutdown_signal(&mut self) -> Result<Option<OwnedFd>, Never> {
    console_panel_user_interface::asked::signal_pipe()
  }

  fn drawing_lifetime(&mut self) -> io::Result<DrawingLifetime> {
    let (drawing, monitor) = console_operating_system_descriptors::transfer_pipe()?;

    Ok(DrawingLifetime {
      monitor: OwnedFd::from(monitor),
      drawing: OwnedFd::from(drawing),
    })
  }

  fn drawing_within(
    &mut self,
    drawing: &Receiver<Drawing>,
    remaining: Duration,
  ) -> Result<Drawing, RecvTimeoutError> {
    drawing.recv_timeout(remaining)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn drawing_within<Dependency: Host>(
  drawing: &Receiver<Drawing>,
  remaining: Duration,
) -> impl Effect<Drawing, RecvTimeoutError, Dependency> {
  move |host: &mut Dependency| host.drawing_within(drawing, remaining)
}
