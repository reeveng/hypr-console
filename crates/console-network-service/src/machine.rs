use console_concurrency::pair::Completions;
use console_core_networking::time::Instant;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use crate::{Fault, Observation, Wait};

pub(crate) struct NetworkMachine<HostFault>(core::marker::PhantomData<HostFault>);

pub(crate) enum ReceiveWork {
  Drain,
  WaitForDevice,
}

pub(crate) enum State<HostFault> {
  Waiting {
    previous: Instant,
    receive: ReceiveWork,
  },
  Servicing {
    observed_at: Instant,
  },
  Stopped(Result<(), Fault<HostFault>>),
}

pub(crate) enum Effect {
  Wait(Wait),
  ServiceNetwork {
    observed_at: Instant,
    receive: ReceiveWork,
  },
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Wait(_) => &[Service::Clock, Service::Network],
      Self::ServiceNetwork { .. } => &[Service::Network],
    })
  }
}

pub(crate) struct Batch {
  pub(crate) wait: Wait,
  pub(crate) receive: ReceiveWork,
}

pub(crate) enum Reply<HostFault> {
  Observed(Observation, Completions),
  Serviced(Batch),
  Failed(HostFault),
}

impl<HostFault> SingleEffectMachine for NetworkMachine<HostFault> {
  type Input = ();
  type State = State<HostFault>;
  type Request = Reply<HostFault>;
  type Effect = Effect;

  fn initialize(
    _: &(),
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Waiting {
        previous: Instant::ZERO,
        receive: ReceiveWork::Drain,
      },
      effect: Some(Effect::Wait(Wait::Continue)),
    })
  }

  fn handle(
    state: Self::State,
    reply: Self::Request,
  ) -> Result<SingleTransition<Self::State, Effect>, Never> {
    let (next_state, effect) = match (state, reply) {
      (stopped @ State::Stopped(_), _) => (stopped, None),
      (_, Reply::Failed(error)) => (State::Stopped(Err(Fault::Host(error))), None),
      (State::Waiting { .. }, Reply::Observed(Observation::Shutdown, _)) => {
        (State::Stopped(Ok(())), None)
      }
      (
        State::Waiting { previous, receive },
        Reply::Observed(Observation::Ready(observed_at), sources),
      ) => match observed_at.cmp(&previous) {
        core::cmp::Ordering::Less => (State::Stopped(Err(Fault::ClockMovedBackward)), None),
        core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
          let receive_work = match (receive, sources) {
            (ReceiveWork::Drain, _) | (_, Completions::First | Completions::Both) => {
              ReceiveWork::Drain
            }
            (ReceiveWork::WaitForDevice, Completions::Waiting | Completions::Second) => {
              ReceiveWork::WaitForDevice
            }
          };
          (
            State::Servicing { observed_at },
            Some(Effect::ServiceNetwork {
              observed_at,
              receive: receive_work,
            }),
          )
        }
      },
      (State::Servicing { observed_at }, Reply::Serviced(Batch { wait, receive })) => (
        State::Waiting {
          previous: observed_at,
          receive,
        },
        Some(Effect::Wait(wait)),
      ),
      (State::Waiting { .. }, Reply::Serviced(_))
      | (State::Servicing { .. }, Reply::Observed(_, _)) => {
        (State::Stopped(Err(Fault::UnexpectedCompletion)), None)
      }
    };

    Ok(SingleTransition {
      state: next_state,
      effect,
    })
  }
}
