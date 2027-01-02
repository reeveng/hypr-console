//! Runs one network interface as a resident service. Interrupt and application
//! producers can signal it concurrently. The service owns the interface and
//! all socket mutations. Only the device owner sees the adapter and its clock.

#![no_std]
#![forbid(unsafe_code)]

#[doc = "Uses no services."]
mod machine;

pub mod admission;
pub mod activity;
pub mod dns;
pub mod driver_fixture;
pub mod frames;
pub mod local_network;

use console_core_state_machine::pair::{Pending, Slot};
use console_core_effect::portable::Effect;
use console_core_effect::{Cause, Exit, acquire_release};
use console_core_iteration::{Endless, Step, iterate};
use console_core_networking::device::Device;
use console_core_networking::interface::{Configuration, Interface, SocketSet};
use console_core_networking::time::Instant;
use console_core_state_machine::{Never, SingleEffectMachine, SingleTransition};

use machine::{NetworkMachine, Reply, State};

#[doc = "The host checks all wake sources before returning `Ready` for an immediate continuation. It may park for `Until` until a source signals, the deadline arrives, or shutdown is requested."]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
  Continue,
  Until(Option<Instant>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
  Ready(Instant),
  Shutdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceStop {
  Shutdown,
  Drained,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplicationWork {
  Drained,
  MorePending,
  #[doc = "No more socket work remains. Drain outstanding frames before returning."]
  Finished,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ServiceError<HostFault, ProtocolFault = HostFault> {
  Host(HostFault),
  Protocol(ProtocolFault),
  MediumMismatch,
  ClockMovedBackward,
  UnexpectedCompletion,
}

#[doc = "A concurrent readiness latch. Producers set their flag before waking the host's waiter. Only the service consumes the latched signals."]
#[derive(Default)]
pub struct WakeSignals {
  pending: Pending,
}

impl WakeSignals {
  pub fn device_ready(&self) -> Result<(), Never> {
    let Ok(()) = self.pending.signal(Slot::First);
    Ok(())
  }

  pub fn application_ready(&self) -> Result<(), Never> {
    let Ok(()) = self.pending.signal(Slot::Second);
    Ok(())
  }

  #[doc = "Check after arming a host wait to cover arrivals during registration."]
  pub fn pending(&self) -> Result<Option<()>, Never> {
    let Ok(pending) = self.pending.has_signal();
    Ok(pending)
  }
}

#[doc = "Grants one link for the duration of a service run. The opener is never"]
#[doc = "passed to the protocol or to the running network loop."]
pub trait Host {
  type Error;
  type Link: Link<Error = Self::Error>;

  fn open_device(&mut self) -> Result<Self::Link, Self::Error>;

  fn close_device(link: Self::Link) -> Result<(), Self::Error>;
}

#[doc = "Device events and a bounded frame endpoint. No socket access is required."]
pub trait Link {
  type Frames: Device;
  type Error;

  fn frames(&mut self) -> &mut Self::Frames;

  fn wait(&mut self, signals: &WakeSignals, plan: Wait) -> Result<Observation, Self::Error>;

  #[doc = "Confirm final transmissions within the existing wait budget."]
  fn drain(&mut self) -> Result<(), Self::Error>;
}

#[doc = "Serve a bounded batch of socket requests. The protocol has no device,"]
#[doc = "DMA, reset or scheduling operations."]
pub trait Protocol {
  type Error;

  fn process_application_work(
    &mut self,
    interface: &mut Interface,
    sockets: &mut SocketSet<'_>,
  ) -> Result<ApplicationWork, Self::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn serve<NetworkHost: Host, Work: Protocol>(
  signals: &WakeSignals,
  configuration: Configuration,
  sockets: SocketSet<'_>,
  protocol: &mut Work,
) -> impl Effect<ServiceStop, Cause<ServiceError<NetworkHost::Error, Work::Error>>, NetworkHost> {
  move |host: &mut NetworkHost| serve_network(host, signals, configuration, sockets, protocol)
}

fn serve_network<NetworkHost: Host, Work: Protocol>(
  host: &mut NetworkHost,
  signals: &WakeSignals,
  configuration: Configuration,
  sockets: SocketSet<'_>,
  protocol: &mut Work,
) -> Result<ServiceStop, Cause<ServiceError<NetworkHost::Error, Work::Error>>> {
  let Ok(device_scope) = acquire_release(
    |opening: &mut NetworkHost| opening.open_device().map_err(ServiceError::Host),
    |device, _exit: &Exit<ServiceStop, ServiceError<NetworkHost::Error, Work::Error>>| {
      NetworkHost::close_device(device).map_err(ServiceError::Host)
    },
  );

  let exit = device_scope.scoped(host, move |_host, link| {
    match Interface::new(configuration, Instant::ZERO).run(link.frames()) {
      Ok(interface) => {
        let mut driver = Driver {
          protocol,
          link,
          signals,
          interface,
          sockets,
        };
        let Ok(started) = NetworkMachine::initialize(&(), None);

        match driver.run(started) {
          Ok(reason) => Exit::Success(reason),
          Err(error) => Exit::Failure(Cause::Fail(error)),
        }
      }
      Err(_mismatch) => Exit::Failure(Cause::Fail(ServiceError::MediumMismatch)),
    }
  });

  match exit {
    Exit::Success(reason) => Ok(reason),
    Exit::Failure(cause) => Err(cause),
  }
}

struct Driver<'service, 'storage, Connection, Work> {
  protocol: &'service mut Work,
  link: &'service mut Connection,
  signals: &'service WakeSignals,
  interface: Interface,
  sockets: SocketSet<'storage>,
}

impl<Connection: Link, Work: Protocol> Driver<'_, '_, Connection, Work> {
  fn run(
    &mut self,
    transition: SingleTransition<State<Connection::Error, Work::Error>, machine::Effect>,
  ) -> Result<ServiceStop, ServiceError<Connection::Error, Work::Error>> {
    let settled = iterate((self, transition), |(driver, turn)| {
      Ok(
        match NetworkMachine::resume(turn, 1, Self::interpret).run(driver) {
          Ok(state) => Step::Halt(state),
          Err(pending) => Step::Again((driver, pending)),
        },
      )
    });

    match settled {
      Ok(State::Stopped(result)) => result,
      Ok(
        State::Waiting { .. }
        | State::Receiving(_)
        | State::Processing { .. }
        | State::Transmitting { .. }
        | State::Scheduling { .. }
        | State::Draining,
      )
      | Err(Endless) => Err(ServiceError::UnexpectedCompletion),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  fn interpret(
    effect: machine::Effect,
  ) -> impl Effect<Reply<Connection::Error, Work::Error>, Never, Self> {
    move |driver: &mut Self| {
      Ok(match effect {
        machine::Effect::Wait(plan) => match driver.link.wait(driver.signals, plan) {
          Ok(observation) => {
            let Ok(sources) = driver.signals.pending.take();
            Reply::Observed(observation, sources)
          }
          Err(error) => Reply::Failed(ServiceError::Host(error)),
        },
        machine::Effect::Receive(now) => {
          let Ok(outcome) = driver
            .interface
            .poll_receive(now, &mut driver.sockets)
            .run(driver.link.frames());
          Reply::Received(outcome)
        }
        machine::Effect::ProcessApplication(now) => {
          let Ok(()) = driver.interface.poll_maintenance(now);

          match driver
            .protocol
            .process_application_work(&mut driver.interface, &mut driver.sockets)
          {
            Ok(work) => Reply::Processed(work),
            Err(error) => Reply::Failed(ServiceError::Protocol(error)),
          }
        }
        machine::Effect::Transmit(now) => {
          let Ok(outcome) = driver
            .interface
            .poll_transmit(now, &mut driver.sockets)
            .run(driver.link.frames());
          Reply::Transmitted(outcome)
        }
        machine::Effect::Drain => match driver.link.drain() {
          Ok(()) => Reply::Drained,
          Err(error) => Reply::Failed(ServiceError::Host(error)),
        },
        machine::Effect::PollDeadline(now) => {
          let Ok(deadline) = driver.interface.poll_at(now, &driver.sockets);
          Reply::Deadline(deadline)
        }
      })
    }
  }
}
