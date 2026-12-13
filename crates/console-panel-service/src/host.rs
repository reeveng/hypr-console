//! Host services for the resident panel loop and its drawing workers.

use std::io;
use std::os::fd::OwnedFd;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Instant;

use console_concurrency::{HostWorkers, Workers};
use console_core_never::Never;
use console_core_time::{Duration, MonotonicClock};
use console_operating_system_linux::Effect;
use console_operating_system_linux::descriptor_wait::{LocalPolling, Polling, Wake};
use console_panel_user_interface::surface::Drawing;
use console_waiting::clock::{Clock, LiveClock, SystemMonotonicClock};
use rustix::event::PollFd;
use rustix::pipe::{PipeFlags, pipe_with};

pub trait Host: MonotonicClock<Instant = Instant> + Polling {
  type Workers: Workers<StartError = io::Error>;
  type CloseClock: Clock;

  fn workers(&mut self) -> &mut Self::Workers;

  fn shutdown_signal(&mut self) -> Result<Option<OwnedFd>, Never>;

  fn drawing_lifetime(&mut self) -> io::Result<DrawingLifetime>;

  fn drawing_within(
    &mut self,
    drawing: &Receiver<Drawing>,
    remaining: Duration,
  ) -> Result<Drawing, RecvTimeoutError>;

  fn close_clock(&mut self) -> Result<Self::CloseClock, Never>;
}

pub struct DrawingLifetime {
  pub monitor: OwnedFd,
  pub drawing: OwnedFd,
}

pub struct LocalHost(HostWorkers);

impl Default for LocalHost {
  fn default() -> Self {
    Self(HostWorkers)
  }
}

impl MonotonicClock for LocalHost {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    SystemMonotonicClock.now()
  }
}

impl Polling for LocalHost {
  fn wait(
    &mut self,
    descriptors: &mut [PollFd<'_>],
    timeout: Option<Duration>,
  ) -> io::Result<Wake> {
    LocalPolling.wait(descriptors, timeout)
  }
}

impl Host for LocalHost {
  type Workers = HostWorkers;
  type CloseClock = LiveClock;

  fn workers(&mut self) -> &mut Self::Workers {
    &mut self.0
  }

  fn shutdown_signal(&mut self) -> Result<Option<OwnedFd>, Never> {
    console_panel_user_interface::asked::signal_pipe()
  }

  fn drawing_lifetime(&mut self) -> io::Result<DrawingLifetime> {
    let (drawing, monitor) = pipe_with(PipeFlags::CLOEXEC)?;

    Ok(DrawingLifetime { monitor, drawing })
  }

  fn drawing_within(
    &mut self,
    drawing: &Receiver<Drawing>,
    remaining: Duration,
  ) -> Result<Drawing, RecvTimeoutError> {
    drawing.recv_timeout(remaining)
  }

  fn close_clock(&mut self) -> Result<Self::CloseClock, Never> {
    LiveClock::started()
  }
}

#[must_use]
pub fn drawing_within<Dependency: Host>(
  drawing: &Receiver<Drawing>,
  remaining: Duration,
) -> impl Effect<Drawing, RecvTimeoutError, Dependency> {
  move |host: &mut Dependency| host.drawing_within(drawing, remaining)
}
