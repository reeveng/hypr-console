//! Admit one job and ignore further submissions until it finishes.
//! Shares the [`Latest`](console_core_state_machine_latest::latest::Latest) protocol. Only the active
//! identity occupies a slot, even for large work and reply types.
//!
//! Supply a fresh ID for every attempt. Report a submission failure with
//! `Rejected` and worker failures as data in `Completed`. `Stop` revokes
//! delivery. The driver owns cancellation and joining.

use core::marker::PhantomData;

use console_core_state_machine_contract::{
  EffectDependencies, Fit, Never, SingleEffectMachine, SingleTransition,
};
pub use console_core_state_machine_latest::latest::{Effect, Request};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum State<Id> {
  #[default]
  Idle,
  Running(Id),
  Stopped,
}

pub struct SingleFlight<Id, Work, Reply>(PhantomData<(Id, Work, Reply)>);

impl<Id: Copy + Eq> State<Id> {
  #[doc = "Reserve an ID before constructing the parent's work. A busy or stopped"]
  #[doc = "slot returns None. The parent declares the services used by its work."]
  pub fn admit(&mut self, id: Id) -> Result<Option<Id>, Never> {
    Ok(match self {
      Self::Idle => {
        *self = Self::Running(id);
        Some(id)
      }
      Self::Running(_) | Self::Stopped => None,
    })
  }

  #[doc = "Release a matching job once. The parent keeps the actual reply."]
  pub fn complete(&mut self, id: Id) -> Result<Option<Id>, Never> {
    let Ok(fit) = Fit::between(self, &Self::Running(id));

    Ok(match fit {
      Fit::Same => {
        *self = Self::Idle;
        Some(id)
      }
      Fit::Different => None,
    })
  }

  pub fn stop(&mut self) -> Result<(), Never> {
    *self = Self::Stopped;
    Ok(())
  }
}

type Turn<Id, Work, Reply> = SingleTransition<State<Id>, Effect<Id, Work, Reply>>;

#[doc = "Owner = The worker controller keeps one active identity and no waiting payload."]
#[doc = "Lifetime = 1 attempt until rejection, completion or stop"]
#[doc = "Cost = 1 start or result notification per request"]
#[doc = "Failure = Submission rejection clears only the matching active slot."]
#[doc = "Recovery = Begin idle and allocate fresh IDs across restarts."]
#[doc = "Late events = A reply for any other identity or a stopped session is ignored."]
#[doc = "Authorize Initialize by worker controller -> none"]
#[doc = "Authorize Submit by producer -> Start"]
#[doc = "Authorize Completed by active worker -> Ready"]
#[doc = "Authorize Rejected by submission queue -> none"]
#[doc = "Authorize Stop by worker controller -> none"]
impl<Id: Copy + Eq, Work: EffectDependencies, Reply> SingleEffectMachine
  for SingleFlight<Id, Work, Reply>
{
  type Input = ();
  type State = State<Id>;
  type Request = Request<Id, Work, Reply>;
  type Effect = Effect<Id, Work, Reply>;

  #[doc = "A new worker session has no live job. Keep IDs fresh across restarts."]
  fn initialize(_: &(), _: Option<Self::State>) -> Result<Turn<Id, Work, Reply>, Never> {
    Ok(SingleTransition {
      state: State::Idle,
      effect: None,
    })
  }

  fn handle(
    mut state: Self::State,
    request: Self::Request,
  ) -> Result<Turn<Id, Work, Reply>, Never> {
    let effect = match request {
      Request::Submit(job) => {
        let Ok(start) = state.admit(job.id);
        start.map(|_| Effect::Start(job))
      }
      Request::Completed(reply) => {
        let Ok(ready) = state.complete(reply.id);
        ready.map(|_| Effect::Ready(reply))
      }
      Request::Rejected(id) => {
        let Ok(_released) = state.complete(id);
        None
      }
      Request::Stop => {
        let Ok(()) = state.stop();
        None
      }
    };

    Ok(SingleTransition { state, effect })
  }
}
