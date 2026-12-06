//! Runs one network interface as a resident service. Interrupt and application
//! producers can signal it concurrently. The service owns the interface and
//! all socket mutations, and its host supplies device and clock effects.

#![no_std]
#![forbid(unsafe_code)]

mod machine;

use core::cmp::Ordering;

use console_concurrency::pair::{Pending, Slot};
use console_core_effect::{Cause, Exit, acquire_release};
use console_core_iteration::{Endless, Step, iterate};
use console_core_networking::device::{Device, Medium};
use console_core_networking::interface::{
  Configuration, Interface, ReceivePollOutcome, SocketPollOutcome, SocketSet,
};
use console_core_networking::time::Instant;
use console_core_networking::wire::HardwareAddress;
use console_core_state_machine::{Never, SingleEffectMachine, SingleTransition};

use machine::{Batch, Effect, NetworkMachine, ReceiveWork, Reply, State};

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
pub enum Fault<HostFault> {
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
  type Fault;

  fn open_device(&mut self) -> Result<Self::NetworkDevice, Self::Fault>;

  fn close_device(device: Self::NetworkDevice) -> Result<(), Self::Fault>;

  fn wait(
    &mut self,
    device: &mut Self::NetworkDevice,
    signals: &WakeSignals,
    plan: Wait,
  ) -> Result<Observation, Self::Fault>;

  #[doc = "Serve a bounded batch of application requests and publish socket readiness. The service thread owns this call and all socket access."]
  fn process_application_work(
    &mut self,
    interface: &mut Interface,
    sockets: &mut SocketSet<'_>,
  ) -> Result<ApplicationWork, Self::Fault>;
}

#[must_use]
pub fn serve<NetworkHost: Host>(
  signals: &WakeSignals,
  configuration: Configuration,
  sockets: SocketSet<'_>,
) -> impl console_core_effect::portable::Effect<(), Cause<Fault<NetworkHost::Fault>>, NetworkHost>
{
  move |host: &mut NetworkHost| serve_network(host, signals, configuration, sockets)
}

fn serve_network<NetworkHost: Host>(
  host: &mut NetworkHost,
  signals: &WakeSignals,
  configuration: Configuration,
  sockets: SocketSet<'_>,
) -> Result<(), Cause<Fault<NetworkHost::Fault>>> {
  let Ok(device_scope) = acquire_release(
    |opening: &mut NetworkHost| opening.open_device().map_err(Fault::Host),
    |device, _exit: &Exit<(), Fault<NetworkHost::Fault>>| {
      NetworkHost::close_device(device).map_err(Fault::Host)
    },
  );

  let exit = device_scope.scoped(host, |running, device| {
    match (configuration.hardware_address, device.capabilities().medium) {
      (HardwareAddress::Ethernet(_), Medium::Ethernet)
      | (HardwareAddress::Internet, Medium::Internet) => {
        let interface = Interface::new(configuration, device, Instant::ZERO);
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
      (HardwareAddress::Ethernet(_), Medium::Internet)
      | (HardwareAddress::Internet, Medium::Ethernet) => {
        Exit::Failure(Cause::Fail(Fault::MediumMismatch))
      }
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
    transition: SingleTransition<State<NetworkHost::Fault>, Effect>,
  ) -> Result<(), Fault<NetworkHost::Fault>> {
    let settled = iterate((self, transition), |(driver, turn)| {
      Ok(match turn.effect {
        Some(effect) => {
          let Ok(reply) = driver.perform(effect);
          let Ok(next) = NetworkMachine::handle(turn.state, reply);
          Step::Again((driver, next))
        }
        None => Step::Halt(turn.state),
      })
    });

    match settled {
      Ok(State::Stopped(result)) => result,
      Ok(State::Waiting { .. } | State::Servicing { .. }) | Err(Endless) => {
        Err(Fault::UnexpectedCompletion)
      }
    }
  }

  fn perform(&mut self, effect: Effect) -> Result<Reply<NetworkHost::Fault>, Never> {
    Ok(match effect {
      Effect::Wait(plan) => match self.host.wait(self.device, self.signals, plan) {
        Ok(observation) => {
          let Ok(sources) = self.signals.pending.take();
          Reply::Observed(observation, sources)
        }
        Err(error) => Reply::Failed(error),
      },
      Effect::ServiceNetwork {
        observed_at,
        receive,
      } => match self.service_network(observed_at, receive) {
        Ok(batch) => Reply::Serviced(batch),
        Err(error) => Reply::Failed(error),
      },
    })
  }

  fn service_network(
    &mut self,
    observed_at: Instant,
    receive: ReceiveWork,
  ) -> Result<Batch, NetworkHost::Fault> {
    let next_receive = match receive {
      ReceiveWork::WaitForDevice => ReceiveWork::WaitForDevice,
      ReceiveWork::Drain => {
        match self
          .interface
          .poll_receive(observed_at, self.device, &mut self.sockets)
        {
          ReceivePollOutcome::None => ReceiveWork::WaitForDevice,
          ReceivePollOutcome::PacketProcessed | ReceivePollOutcome::SocketStateChanged => {
            ReceiveWork::Drain
          }
        }
      }
    };
    let application = self
      .host
      .process_application_work(&mut self.interface, &mut self.sockets)?;
    let transmitted = self
      .interface
      .poll_transmit(observed_at, self.device, &mut self.sockets);
    let wait = match (&next_receive, application) {
      (ReceiveWork::Drain, _) | (_, ApplicationWork::MorePending) => Wait::Continue,
      (ReceiveWork::WaitForDevice, ApplicationWork::Drained) => {
        let deadline = self.interface.poll_at(observed_at, &self.sockets);
        let waiting = match transmitted {
          SocketPollOutcome::TransmitBufferUnavailable => {
            deadline.filter(|when| when.cmp(&observed_at) == Ordering::Greater)
          }
          SocketPollOutcome::None | SocketPollOutcome::SocketStateChanged => deadline,
        };
        Wait::Until(waiting)
      }
    };
    Ok(Batch {
      wait,
      receive: next_receive,
    })
  }
}
