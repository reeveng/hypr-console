use console_core_iteration::reject::*;
use core::cmp::Ordering;

use console_concurrency::pair::Completions;
use console_core_networking::interface::{ReceivePollOutcome, SocketPollOutcome};
use console_core_networking::time::Instant;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use crate::{ApplicationWork, Observation, ServiceError, Wait};

pub(crate) struct NetworkMachine<HostFault>(core::marker::PhantomData<HostFault>);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReceiveWork {
  Drain,
  WaitForDevice,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum State<HostFault> {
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
    receive: ReceiveWork,
    application: ApplicationWork,
  },
  Scheduling {
    observed_at: Instant,
    transmitted: SocketPollOutcome,
  },
  Stopped(Result<(), ServiceError<HostFault>>),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Effect {
  Wait(Wait),
  Receive(Instant),
  ProcessApplication(Instant),
  Transmit(Instant),
  PollDeadline(Instant),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Wait(_) => &[Service::Clock, Service::Network],
      Self::Receive(_)
      | Self::ProcessApplication(_)
      | Self::Transmit(_)
      | Self::PollDeadline(_) => &[Service::Network],
    })
  }
}

pub(crate) enum Reply<HostFault> {
  Observed(Observation, Completions),
  Received(ReceivePollOutcome),
  Processed(ApplicationWork),
  Transmitted(SocketPollOutcome),
  Deadline(Option<Instant>),
  Failed(HostFault),
}

type Turn<HostFault> = SingleTransition<State<HostFault>, Effect>;

fn wait<HostFault>(
  previous: Instant,
  receive: ReceiveWork,
  plan: Wait,
) -> Result<Turn<HostFault>, Never> {
  Ok(SingleTransition {
    state: State::Waiting { previous, receive },
    effect: Some(Effect::Wait(plan)),
  })
}

fn process<HostFault>(
  observed_at: Instant,
  receive: ReceiveWork,
) -> Result<Turn<HostFault>, Never> {
  Ok(SingleTransition {
    state: State::Processing {
      observed_at,
      receive,
    },
    effect: Some(Effect::ProcessApplication(observed_at)),
  })
}

fn stop<HostFault>(
  result: Result<(), ServiceError<HostFault>>,
) -> Result<Turn<HostFault>, Never> {
  Ok(SingleTransition {
    state: State::Stopped(result),
    effect: None,
  })
}

impl<HostFault> SingleEffectMachine for NetworkMachine<HostFault> {
  type Input = ();
  type State = State<HostFault>;
  type Request = Reply<HostFault>;
  type Effect = Effect;

  fn initialize(_: &(), _previous: Option<Self::State>) -> Result<Turn<HostFault>, Never> {
    wait(Instant::ZERO, ReceiveWork::Drain, Wait::Continue)
  }

  fn handle(state: Self::State, reply: Self::Request) -> Result<Turn<HostFault>, Never> {
    match (state, reply) {
      (State::Stopped(result), _) => stop(result),
      (_, Reply::Failed(error)) => stop(Err(ServiceError::Host(error))),
      (State::Waiting { .. }, Reply::Observed(Observation::Shutdown, _)) => stop(Ok(())),
      (
        State::Waiting { previous, receive },
        Reply::Observed(Observation::Ready(now), sources),
      ) => Self::handle_observed(previous, receive, now, sources),
      (State::Receiving(now), Reply::Received(outcome)) => Self::handle_receiving(now, outcome),
      (
        State::Processing {
          observed_at,
          receive,
        },
        Reply::Processed(application),
      ) => Ok(SingleTransition {
        state: State::Transmitting {
          observed_at,
          receive,
          application,
        },
        effect: Some(Effect::Transmit(observed_at)),
      }),
      (
        State::Transmitting {
          observed_at,
          receive,
          application,
        },
        Reply::Transmitted(transmitted),
      ) => Self::handle_transmitted(observed_at, receive, application, transmitted),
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
        | State::Scheduling { .. },
        Reply::Observed(..)
        | Reply::Received(_)
        | Reply::Processed(_)
        | Reply::Transmitted(_)
        | Reply::Deadline(_),
      ) => stop(Err(ServiceError::UnexpectedCompletion)),
    }
  }
}

impl<HostFault> NetworkMachine<HostFault> {
  fn handle_observed(
    previous: Instant,
    receive: ReceiveWork,
    now: Instant,
    sources: Completions,
  ) -> Result<Turn<HostFault>, Never> {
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
  ) -> Result<Turn<HostFault>, Never> {
    let receive = match outcome {
      ReceivePollOutcome::None => ReceiveWork::WaitForDevice,
      ReceivePollOutcome::PacketProcessed | ReceivePollOutcome::SocketStateChanged => {
        ReceiveWork::Drain
      }
    };
    process(now, receive)
  }

  fn handle_transmitted(
    observed_at: Instant,
    receive: ReceiveWork,
    application: ApplicationWork,
    transmitted: SocketPollOutcome,
  ) -> Result<Turn<HostFault>, Never> {
    match (&receive, application) {
      (ReceiveWork::Drain, _) | (_, ApplicationWork::MorePending) => {
        wait(observed_at, receive, Wait::Continue)
      }
      (ReceiveWork::WaitForDevice, ApplicationWork::Drained) => Ok(SingleTransition {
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
  ) -> Result<Turn<HostFault>, Never> {
    let until = match transmitted {
      SocketPollOutcome::TransmitBufferUnavailable => {
        deadline.reject(|when| when.cmp(&observed_at) != Ordering::Greater)
      }
      SocketPollOutcome::None | SocketPollOutcome::SocketStateChanged => deadline,
    };
    wait(observed_at, ReceiveWork::WaitForDevice, Wait::Until(until))
  }
}

#[cfg(test)]
mod tests;
