//! Runs one network interface as a resident service. Interrupt and application
//! producers can signal it concurrently. The service owns the interface and
//! all socket mutations, and its host supplies device and clock effects.

#![no_std]
#![forbid(unsafe_code)]

#[doc = "Uses no services."]
mod machine;

use console_concurrency::pair::{Pending, Slot};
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
pub enum ApplicationWork {
  Drained,
  MorePending,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ServiceError<HostFault> {
  Host(HostFault),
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

#[doc = "The effects used by the network service. Implementations of `wait` combine device readiness, application wakeups, the deadline, and shutdown. Drivers signal readiness for new receive frames and newly available transmit buffers."]
pub trait Host {
  type NetworkDevice: Device;
  type Error;

  fn open_device(&mut self) -> Result<Self::NetworkDevice, Self::Error>;

  fn close_device(device: Self::NetworkDevice) -> Result<(), Self::Error>;

  fn wait(
    &mut self,
    device: &mut Self::NetworkDevice,
    signals: &WakeSignals,
    plan: Wait,
  ) -> Result<Observation, Self::Error>;

  #[doc = "Serve a bounded batch of application requests and publish socket readiness. The service thread owns this call and all socket access."]
  fn process_application_work(
    &mut self,
    interface: &mut Interface,
    sockets: &mut SocketSet<'_>,
  ) -> Result<ApplicationWork, Self::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn serve<NetworkHost: Host>(
  signals: &WakeSignals,
  configuration: Configuration,
  sockets: SocketSet<'_>,
) -> impl Effect<(), Cause<ServiceError<NetworkHost::Error>>, NetworkHost> {
  move |host: &mut NetworkHost| serve_network(host, signals, configuration, sockets)
}

fn serve_network<NetworkHost: Host>(
  host: &mut NetworkHost,
  signals: &WakeSignals,
  configuration: Configuration,
  sockets: SocketSet<'_>,
) -> Result<(), Cause<ServiceError<NetworkHost::Error>>> {
  let Ok(device_scope) = acquire_release(
    |opening: &mut NetworkHost| opening.open_device().map_err(ServiceError::Host),
    |device, _exit: &Exit<(), ServiceError<NetworkHost::Error>>| {
      NetworkHost::close_device(device).map_err(ServiceError::Host)
    },
  );

  let exit = device_scope.scoped(host, |running, device| {
    match Interface::new(configuration, Instant::ZERO).run(device) {
      Ok(interface) => {
        let mut driver = Driver {
          host: running,
          device,
          signals,
          interface,
          sockets,
        };
        let Ok(started) = NetworkMachine::initialize(&(), None);

        match driver.run(started) {
          Ok(()) => Exit::Success(()),
          Err(error) => Exit::Failure(Cause::Fail(error)),
        }
      }
      Err(_mismatch) => Exit::Failure(Cause::Fail(ServiceError::MediumMismatch)),
    }
  });

  match exit {
    Exit::Success(()) => Ok(()),
    Exit::Failure(cause) => Err(cause),
  }
}

struct Driver<'service, 'storage, NetworkHost: Host> {
  host: &'service mut NetworkHost,
  device: &'service mut NetworkHost::NetworkDevice,
  signals: &'service WakeSignals,
  interface: Interface,
  sockets: SocketSet<'storage>,
}

impl<NetworkHost: Host> Driver<'_, '_, NetworkHost> {
  fn run(
    &mut self,
    transition: SingleTransition<State<NetworkHost::Error>, machine::Effect>,
  ) -> Result<(), ServiceError<NetworkHost::Error>> {
    let settled = iterate((self, transition), |(driver, turn)| {
      Ok(
        match NetworkMachine::run_portable_effects(turn, 1, driver, Self::interpret) {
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
        | State::Scheduling { .. },
      )
      | Err(Endless) => Err(ServiceError::UnexpectedCompletion),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  fn interpret(effect: machine::Effect) -> impl Effect<Reply<NetworkHost::Error>, Never, Self> {
    move |driver: &mut Self| {
      Ok(match effect {
        machine::Effect::Wait(plan) => {
          match driver.host.wait(driver.device, driver.signals, plan) {
            Ok(observation) => {
              let Ok(sources) = driver.signals.pending.take();
              Reply::Observed(observation, sources)
            }
            Err(error) => Reply::Failed(error),
          }
        }
        machine::Effect::Receive(now) => {
          let Ok(outcome) = driver
            .interface
            .poll_receive(now, &mut driver.sockets)
            .run(driver.device);
          Reply::Received(outcome)
        }
        machine::Effect::ProcessApplication(now) => {
          let Ok(()) = driver.interface.poll_maintenance(now);

          match driver
            .host
            .process_application_work(&mut driver.interface, &mut driver.sockets)
          {
            Ok(work) => Reply::Processed(work),
            Err(error) => Reply::Failed(error),
          }
        }
        machine::Effect::Transmit(now) => {
          let Ok(outcome) = driver
            .interface
            .poll_transmit(now, &mut driver.sockets)
            .run(driver.device);
          Reply::Transmitted(outcome)
        }
        machine::Effect::PollDeadline(now) => {
          let Ok(deadline) = driver.interface.poll_at(now, &driver.sockets);
          Reply::Deadline(deadline)
        }
      })
    }
  }
}
