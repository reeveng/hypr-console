use core::cmp::Ordering;

use console_core_state_machine::pair::Completions;
use console_core_networking::interface::{ReceivePollOutcome, SocketPollOutcome};
use console_core_networking::time::Instant;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use crate::{ApplicationWork, Observation, ServiceError, ServiceStop, Wait};

pub(crate) struct NetworkMachine<HostFault, ProtocolFault>(
  core::marker::PhantomData<(HostFault, ProtocolFault)>,
);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReceiveWork {
  Drain,
  WaitForDevice,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AfterTransmit {
  Continue(ReceiveWork),
  PollDeadline,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum State<HostFault, ProtocolFault> {
  Waiting {
    previous: Instant,
    receive: ReceiveWork,
  },
  Receiving(Instant),
  Processing {
    observed_at: Instant,
    receive: ReceiveWork,
  },
  Transmitting {
    observed_at: Instant,
    then: AfterTransmit,
  },
  Scheduling {
    observed_at: Instant,
    transmitted: SocketPollOutcome,
  },
  Draining,
  Stopped(Result<ServiceStop, ServiceError<HostFault, ProtocolFault>>),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Effect {
  Wait(Wait),
  Receive(Instant),
  ProcessApplication(Instant),
  Transmit(Instant),
  PollDeadline(Instant),
  Drain,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Wait(_) | Self::Drain => &[Service::Clock, Service::Network],
      Self::Receive(_)
      | Self::ProcessApplication(_)
      | Self::Transmit(_)
      | Self::PollDeadline(_) => &[Service::Network],
    })
  }
}

pub(crate) enum Reply<HostFault, ProtocolFault> {
  Observed(Observation, Completions),
  Received(ReceivePollOutcome),
  Processed(ApplicationWork),
  Transmitted(SocketPollOutcome),
  Deadline(Option<Instant>),
  Drained,
  Failed(ServiceError<HostFault, ProtocolFault>),
}

type Turn<HostFault, ProtocolFault> = SingleTransition<State<HostFault, ProtocolFault>, Effect>;

fn wait<HostFault, ProtocolFault>(
  previous: Instant,
  receive: ReceiveWork,
  plan: Wait,
) -> Result<Turn<HostFault, ProtocolFault>, Never> {
  Ok(SingleTransition {
    state: State::Waiting { previous, receive },
    effect: Some(Effect::Wait(plan)),
  })
}

fn process<HostFault, ProtocolFault>(
  observed_at: Instant,
  receive: ReceiveWork,
) -> Result<Turn<HostFault, ProtocolFault>, Never> {
  Ok(SingleTransition {
    state: State::Processing {
      observed_at,
      receive,
    },
    effect: Some(Effect::ProcessApplication(observed_at)),
  })
}

fn stop<HostFault, ProtocolFault>(
  result: Result<ServiceStop, ServiceError<HostFault, ProtocolFault>>,
) -> Result<Turn<HostFault, ProtocolFault>, Never> {
  Ok(SingleTransition {
    state: State::Stopped(result),
    effect: None,
  })
}

#[doc = "Owner = the service driver holding the interface, sockets and device lease"]
#[doc = "Lifetime = 1 outstanding poll until shutdown, failure or a completed drain"]
#[doc = "Cost = 1 device or protocol action per reply"]
#[doc = "Failure = stop and return the first fault to the device scope for release"]
#[doc = "Recovery = open a new interface with a fresh link generation"]
#[doc = "Late events = a mismatched reply stops the driver and a stopped driver stays stopped"]
#[doc = "Authorize Initialize by the link owner -> Wait"]
#[doc = "Authorize Observed by the wake driver -> Receive, ProcessApplication"]
#[doc = "Authorize Received by the device poller -> ProcessApplication"]
#[doc = "Authorize Processed by the protocol owner -> Drain, Transmit"]
#[doc = "Authorize Transmitted by the socket poller -> Wait, PollDeadline"]
#[doc = "Authorize Deadline by the interface timer -> Wait"]
#[doc = "Authorize Drained by the link owner -> none"]
#[doc = "Authorize Failed by the current action -> none"]
impl<HostFault, ProtocolFault> SingleEffectMachine for NetworkMachine<HostFault, ProtocolFault> {
  type Input = ();
  type State = State<HostFault, ProtocolFault>;
  type Request = Reply<HostFault, ProtocolFault>;
  type Effect = Effect;

  fn initialize(
    _: &(),
    _previous: Option<Self::State>,
  ) -> Result<Turn<HostFault, ProtocolFault>, Never> {
    wait(Instant::ZERO, ReceiveWork::Drain, Wait::Continue)
  }

  fn handle(
    state: Self::State,
    reply: Self::Request,
  ) -> Result<Turn<HostFault, ProtocolFault>, Never> {
    match (state, reply) {
      (State::Stopped(result), _) => stop(result),
      (_, Reply::Failed(error)) => stop(Err(error)),
      (State::Waiting { .. }, Reply::Observed(Observation::Shutdown, _)) => {
        stop(Ok(ServiceStop::Shutdown))
      }
      (
        State::Waiting { previous, receive },
        Reply::Observed(Observation::Ready(now), sources),
      ) => Self::handle_observed(previous, receive, now, sources),
      (State::Receiving(now), Reply::Received(outcome)) => Self::handle_receiving(now, outcome),
      (State::Draining, Reply::Drained) => stop(Ok(ServiceStop::Drained)),
      (
        State::Processing {
          observed_at,
          receive,
        },
        Reply::Processed(application),
      ) => Self::handle_processed(observed_at, receive, application),
      (State::Transmitting { observed_at, then }, Reply::Transmitted(transmitted)) => {
        Self::handle_transmitted(observed_at, then, transmitted)
      }
      (
        State::Scheduling {
          observed_at,
          transmitted,
        },
        Reply::Deadline(deadline),
      ) => Self::handle_deadline(observed_at, transmitted, deadline),
      (
        State::Waiting { .. }
        | State::Receiving(_)
        | State::Processing { .. }
        | State::Transmitting { .. }
        | State::Scheduling { .. }
        | State::Draining,
        Reply::Observed(..)
        | Reply::Received(_)
        | Reply::Processed(_)
        | Reply::Transmitted(_)
        | Reply::Deadline(_)
        | Reply::Drained,
      ) => stop(Err(ServiceError::UnexpectedCompletion)),
    }
  }
}

impl<HostFault, ProtocolFault> NetworkMachine<HostFault, ProtocolFault> {
  fn handle_observed(
    previous: Instant,
    receive: ReceiveWork,
    now: Instant,
    sources: Completions,
  ) -> Result<Turn<HostFault, ProtocolFault>, Never> {
    match now.cmp(&previous) {
      Ordering::Less => stop(Err(ServiceError::ClockMovedBackward)),
      Ordering::Equal | Ordering::Greater => match (receive, sources) {
        (ReceiveWork::Drain, _) | (_, Completions::First | Completions::Both) => {
          Ok(SingleTransition {
            state: State::Receiving(now),
            effect: Some(Effect::Receive(now)),
          })
        }
        (ReceiveWork::WaitForDevice, Completions::Waiting | Completions::Second) => {
          process(now, ReceiveWork::WaitForDevice)
        }
      },
    }
  }

  fn handle_receiving(
    now: Instant,
    outcome: ReceivePollOutcome,
  ) -> Result<Turn<HostFault, ProtocolFault>, Never> {
    let receive = match outcome {
      ReceivePollOutcome::None => ReceiveWork::WaitForDevice,
      ReceivePollOutcome::PacketProcessed | ReceivePollOutcome::SocketStateChanged => {
        ReceiveWork::Drain
      }
    };
    process(now, receive)
  }

  fn handle_processed(
    observed_at: Instant,
    receive: ReceiveWork,
    application: ApplicationWork,
  ) -> Result<Turn<HostFault, ProtocolFault>, Never> {
    let then = match (application, receive) {
      (ApplicationWork::Finished, _) => {
        return Ok(SingleTransition {
          state: State::Draining,
          effect: Some(Effect::Drain),
        });
      }
      (ApplicationWork::MorePending, next) => AfterTransmit::Continue(next),
      (ApplicationWork::Drained, ReceiveWork::Drain) => {
        AfterTransmit::Continue(ReceiveWork::Drain)
      }
      (ApplicationWork::Drained, ReceiveWork::WaitForDevice) => AfterTransmit::PollDeadline,
    };

    Ok(SingleTransition {
      state: State::Transmitting { observed_at, then },
      effect: Some(Effect::Transmit(observed_at)),
    })
  }

  fn handle_transmitted(
    observed_at: Instant,
    then: AfterTransmit,
    transmitted: SocketPollOutcome,
  ) -> Result<Turn<HostFault, ProtocolFault>, Never> {
    match then {
      AfterTransmit::Continue(receive) => wait(observed_at, receive, Wait::Continue),
      AfterTransmit::PollDeadline => Ok(SingleTransition {
        state: State::Scheduling {
          observed_at,
          transmitted,
        },
        effect: Some(Effect::PollDeadline(observed_at)),
      }),
    }
  }

  fn handle_deadline(
    observed_at: Instant,
    transmitted: SocketPollOutcome,
    deadline: Option<Instant>,
  ) -> Result<Turn<HostFault, ProtocolFault>, Never> {
    let until = match transmitted {
      SocketPollOutcome::TransmitBufferUnavailable => {
        deadline.and_then(|when| match when.cmp(&observed_at) {
          Ordering::Greater => Some(when),
          Ordering::Less | Ordering::Equal => None,
        })
      }
      SocketPollOutcome::None | SocketPollOutcome::SocketStateChanged => deadline,
    };
    wait(observed_at, ReceiveWork::WaitForDevice, Wait::Until(until))
  }
}

#[cfg(test)]
mod tests;
