//! One active job and space for its newest replacement. Unlike an ordered
//! refresh, the waiting job carries its own inputs and replies carry identities.
//! Supply a fresh ID for every submission. The machine retains no ID history.
//!
//! Report a failed submission with `Rejected`. Report a worker failure in the
//! reply (for example, `Result<T, E>`). Either frees the active slot and starts
//! a replacement if present. Only the final reply reaches the parent.
//! `Stop` discards waiting work and ignores late replies. The driver owns cleanup.

use core::marker::PhantomData;

use console_core_state_machine_contract::identity::Tagged;
use console_core_state_machine_contract::{
  EffectDependencies, Fit, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State<Id, Work> {
  #[default]
  Idle,
  Running {
    active: Id,
    pending: Option<Tagged<Id, Work>>,
  },
  Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<Id, Work, Reply> {
  Submit(Tagged<Id, Work>),
  Completed(Tagged<Id, Reply>),
  Rejected(Id),
  Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect<Id, Work, Reply> {
  Start(Tagged<Id, Work>),
  #[doc = "Local delivery to the parent. The parent declares any publication I/O."]
  Ready(Tagged<Id, Reply>),
}

impl<Id, Work: EffectDependencies, Reply> EffectDependencies for Effect<Id, Work, Reply> {
  fn services(&self) -> Result<&'static [Service], Never> {
    match self {
      Self::Start(job) => job.services(),
      Self::Ready(_) => Ok(&[]),
    }
  }
}

pub struct Latest<Id, Work, Reply>(PhantomData<(Id, Work, Reply)>);

type Turn<Id, Work, Reply> = SingleTransition<State<Id, Work>, Effect<Id, Work, Reply>>;

#[doc = "Owner = The dispatcher owns one active identity and the newest pending replacement."]
#[doc = "Lifetime = 1 worker session ending at stop or teardown"]
#[doc = "Cost = 1 start or ready notification per transition"]
#[doc = "Failure = Submission rejection frees the matching slot and permits the queued replacement."]
#[doc = "Recovery = Start idle with fresh identities on a new session."]
#[doc = "Late events = Ignore other identities and suppress the old result when a replacement is waiting."]
#[doc = "Authorize Initialize by dispatcher -> none"]
#[doc = "Authorize Submit by producer -> Start"]
#[doc = "Authorize Completed by active worker -> Start, Ready"]
#[doc = "Authorize Rejected by work queue -> Start"]
#[doc = "Authorize Stop by dispatcher -> none"]
impl<Id: Copy + Eq, Work: EffectDependencies, Reply> SingleEffectMachine
  for Latest<Id, Work, Reply>
{
  type Input = ();
  type State = State<Id, Work>;
  type Request = Request<Id, Work, Reply>;
  type Effect = Effect<Id, Work, Reply>;

  #[doc = "Start a fresh worker session. A saved job has no live worker to answer it."]
  fn initialize(_: &(), _: Option<Self::State>) -> Result<Turn<Id, Work, Reply>, Never> {
    quiet(State::Idle)
  }

  fn handle(state: Self::State, request: Self::Request) -> Result<Turn<Id, Work, Reply>, Never> {
    match request {
      Request::Stop => quiet(State::Stopped),
      Request::Submit(job) => submit(state, job),
      Request::Completed(reply) => finish(state, reply.id, Some(reply)),
      Request::Rejected(id) => finish(state, id, None),
    }
  }
}

fn submit<Id: Copy + Eq, Work, Reply>(
  state: State<Id, Work>,
  job: Tagged<Id, Work>,
) -> Result<Turn<Id, Work, Reply>, Never> {
  match state {
    State::Stopped => quiet(state),
    State::Idle => start(job),
    State::Running { active, .. } => {
      let Ok(fit) = Fit::between(&active, &job.id);

      match fit {
        Fit::Same => quiet(state),
        Fit::Different => quiet(State::Running {
          active,
          pending: Some(job),
        }),
      }
    }
  }
}

fn finish<Id: Copy + Eq, Work, Reply>(
  state: State<Id, Work>,
  received: Id,
  reply: Option<Tagged<Id, Reply>>,
) -> Result<Turn<Id, Work, Reply>, Never> {
  let (active, pending) = match state {
    State::Running { active, pending } => (active, pending),
    State::Idle | State::Stopped => return quiet(state),
  };

  let Ok(fit) = Fit::between(&active, &received);

  match (fit, pending) {
    (Fit::Different, waiting @ (Some(_) | None)) => quiet(State::Running {
      active,
      pending: waiting,
    }),
    (Fit::Same, Some(job)) => start(job),
    (Fit::Same, None) => Ok(SingleTransition {
      state: State::Idle,
      effect: reply.map(Effect::Ready),
    }),
  }
}

fn start<Id: Copy, Work, Reply>(job: Tagged<Id, Work>) -> Result<Turn<Id, Work, Reply>, Never> {
  Ok(SingleTransition {
    state: State::Running {
      active: job.id,
      pending: None,
    },
    effect: Some(Effect::Start(job)),
  })
}

fn quiet<Id, Work, Reply>(state: State<Id, Work>) -> Result<Turn<Id, Work, Reply>, Never> {
  Ok(SingleTransition {
    state,
    effect: None,
  })
}
