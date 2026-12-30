//! Bounded polling host. During the first attempt the driver stalls after
//! publishing a transmit descriptor. Only the independent timer advances.

use super::local_network::{self, Attempt, Response};
use super::supervision::PollBudget;
use super::{Error, device::Adapter};
use crate::timer::{self, LocalInterruptTimer};
use console_core_arithmetic::{OutsideRange, checked_in};
use console_core_effect::{Cause, portable::Effect};
use console_core_networking::time::Instant;
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use console_kernel::paravirtual_devices::network::watchdog::{Sample, Stalled, Watchdog};
use console_network_service::frames::Frames;
use console_network_service::{Host, Link, Observation, ServiceError, Wait, WakeSignals};

impl From<local_network::Error> for Error {
  fn from(error: local_network::Error) -> Self {
    match error {
      local_network::Error::Frame => Self::Frame,
      local_network::Error::Socket => Self::Socket,
    }
  }
}

#[derive(Clone, Copy)]
enum Completions {
  Poll,
  StallOnTransmit,
}

struct Owner {
  base: u64,
  generation: u64,
  completions: Completions,
}

struct Ethernet {
  adapter: Adapter,
  frames: Frames,
  completions: Completions,
  budget: PollBudget,
  watchdog: Watchdog,
}

fn clock() -> Result<u64, Never> {
  let Ok(()) = timer::allow_delivery();
  LocalInterruptTimer::run(timer::ticks())
}

impl Host for Owner {
  type Link = Ethernet;
  type Error = Error;

  fn open_device(&mut self) -> Result<Ethernet, Error> {
    let Ok(started) = clock();
    let Ok(budget) = PollBudget::new(started);
    let Ok(frames) = Frames::new(self.generation);
    let adapter = Adapter::open(self.base)?;
    Ok(Ethernet {
      adapter,
      frames,
      completions: self.completions,
      budget,
      watchdog: Watchdog::default(),
    })
  }

  fn close_device(link: Ethernet) -> Result<(), Error> {
    link.adapter.close()
  }
}

impl Link for Ethernet {
  type Frames = Frames;
  type Error = Error;

  fn frames(&mut self) -> &mut Frames {
    &mut self.frames
  }

  fn wait(&mut self, signals: &WakeSignals, plan: Wait) -> Result<Observation, Error> {
    self.adapter.submit(&mut self.frames)?;

    for _ in 0..2_000_000 {
      let Ok(outstanding) = self.adapter.transmitting();
      let now = self.sample_device(signals, outstanding)?;
      let Ok(pending) = signals.pending();
      let Ok(wake) = ready(plan, pending, now);

      match wake {
        Some(observation) => return Ok(observation),
        None => core::hint::spin_loop(),
      }
    }

    Err(Error::Timeout)
  }

  fn drain(&mut self) -> Result<(), Error> {
    self.adapter.submit(&mut self.frames)?;
    let signals = WakeSignals::default();

    for _ in 0..2_000_000 {
      let Ok(pending) = self.adapter.transmitting();

      match pending {
        None => return Ok(()),
        Some(index) => {
          let _now = self.sample_device(&signals, Some(index))?;
          core::hint::spin_loop();
        }
      }
    }

    Err(Error::Timeout)
  }
}

impl Ethernet {
  fn observe_completion(
    &mut self,
    signals: &WakeSignals,
    tick: u64,
    outstanding: Option<u16>,
  ) -> Result<(), Error> {
    let completion = match (self.completions, outstanding) {
      (Completions::StallOnTransmit, Some(_)) => None,
      (Completions::StallOnTransmit, None) | (Completions::Poll, None | Some(_)) => {
        self.adapter.poll(&mut self.frames)?
      }
    };
    let Ok(pending) = self.adapter.transmitting();
    let Ok(stall) = self.watchdog.observe(Sample { pending, tick });

    match stall {
      Some(Stalled) => return Err(Error::Stalled),
      None => {}
    }

    let _notified = completion.map(|()| signals.device_ready());
    Ok(())
  }

  fn sample_device(
    &mut self,
    signals: &WakeSignals,
    outstanding: Option<u16>,
  ) -> Result<Instant, Error> {
    let Ok(tick) = clock();
    let delta = self.budget.sample(tick)?;
    let Ok(now) = Instant::from_millis(delta);
    self.observe_completion(signals, tick, outstanding)?;
    Ok(now)
  }
}

fn ready(plan: Wait, pending: Option<()>, now: Instant) -> Result<Option<Observation>, Never> {
  Ok(match (plan, pending) {
    (Wait::Continue, None | Some(())) | (Wait::Until(_), Some(())) => {
      Some(Observation::Ready(now))
    }
    (Wait::Until(None), None) => None,
    (Wait::Until(Some(due)), None) => match checked_in(now, due..) {
      Ok(at) => Some(Observation::Ready(at)),
      Err(OutsideRange(_)) => None,
    },
  })
}

pub(super) fn exchange(base: u64, attempt: Attempt) -> Result<[u8; 4], Error> {
  let response = download(base, attempt)?;

  match response {
    Response::Value(value) => Ok(value),
    Response::Part(_) => Err(Error::Frame),
  }
}

#[cfg(all(feature = "native-session", feature = "native-network"))]
#[must_use = "drain and retire the session with close, including after a failed transfer"]
pub(crate) struct Session(Ethernet);

#[cfg(all(feature = "native-session", feature = "native-network"))]
impl Session {
  #[doc = "The session supervisor supplies the active scheduling timer and a fresh request number. This link keeps its own DMA arena and a single polling budget."]
  pub(crate) fn open(request: u64) -> Result<Self, Error> {
    let generation = core::num::NonZeroU64::new(request).ok_or(Error::Frame)?;
    let base = crate::amd_vi::reserve(super::device::PAIR).map_err(|_| Error::Allocation)?;
    let mut owner = Owner {
      base,
      generation: generation.get(),
      completions: Completions::Poll,
    };
    owner.open_device().map(Self)
  }

  pub(crate) fn send(&mut self, frame: &[u8; 60]) -> Result<(), Error> {
    use console_core_networking::device::{Device, TransmitToken};

    let token = self.0.frames.transmit(Instant::ZERO).ok_or(Error::Frame)?;
    token.consume(60, |output| {
      let target = <&mut [u8; 60]>::try_from(output).map_err(|_| Error::Frame)?;
      *target = *frame;
      Ok::<(), Error>(())
    })?;
    self.0.adapter.submit(&mut self.0.frames)
  }

  #[doc = "Only the first 60 bytes cross the session boundary. The guest verifies the frame and advertised protocol lengths. Transmit completions alone do not satisfy a receive."]
  pub(crate) fn receive(&mut self, output: &mut [u8; 60]) -> Result<u64, Error> {
    use console_core_networking::device::{Device, ReceiveToken};

    output.fill(0);

    for _ in 0..16 {
      let signals = WakeSignals::default();
      let observed = self.0.wait(&signals, Wait::Until(None))?;
      let now = match observed {
        Observation::Ready(now) => now,
        Observation::Shutdown => return Err(Error::Scope),
      };
      let incoming = match self.0.frames.receive(now) {
        Some((received, _)) => received,
        None => continue,
      };

      return incoming.consume(|bytes| {
        for (target, source) in output.iter_mut().zip(bytes) {
          *target = *source;
        }

        u64::try_from(output.len().min(bytes.len())).map_err(|_| Error::Frame)
      });
    }

    Err(Error::Timeout)
  }

  pub(crate) fn close(mut self) -> Result<(), Error> {
    let drained = self.0.drain();
    let closed = Owner::close_device(self.0);

    match (drained, closed) {
      (Ok(()), Ok(())) => Ok(()),
      (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
      (Err(_transmission), Err(_reset)) => Err(Error::Scope),
    }
  }
}

pub(super) fn download(base: u64, attempt: Attempt) -> Result<Response, Error> {
  let (completions, generation) = match attempt {
    Attempt::Stall => (Completions::StallOnTransmit, 1),
    Attempt::Replace => (Completions::Poll, 2),
    Attempt::Fetch(port, _) => (Completions::Poll, u64::from(port)),
  };
  let mut owner = Owner {
    base,
    generation,
    completions,
  };

  match local_network::download(attempt).run(&mut owner) {
    Ok(answer) => {
      match attempt {
        Attempt::Fetch(..) => {
          let Ok(()) = crate::input::line(format_args!("Resolved console.test"));
        }
        Attempt::Stall | Attempt::Replace => {}
      }

      Ok(answer)
    }
    Err(Cause::Fail(ServiceError::Host(error))) => Err(error),
    Err(Cause::Fail(ServiceError::Protocol(error))) => Err(Error::from(error)),
    Err(_) => Err(Error::Scope),
  }
}
