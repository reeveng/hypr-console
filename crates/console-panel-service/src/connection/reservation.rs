//! A bar refresh supersedes any preparation. Ordinary replenishment never
//! replaces a pending first frame. Each accepted job has a fresh reply port.

use console_core_computer_concepts::Equality;
use console_core_state_machine::identity::{Operation, Tagged};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Task {
  Prepare,
  Connect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reservation {
  Vacant(Operation),
  Pending(Operation),
  Closed,
}

pub(super) enum Request {
  Refresh,
  Replenish,
  Ready(Operation),
  Failed(Operation),
  Stop,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Submit(Tagged<Operation, Task>),
  Deliver,
  Revoke,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Submit(_) => &[
        Service::WorkQueue,
        Service::Channels,
        Service::Display,
        Service::Panels,
      ],
      Self::Deliver => &[],
      Self::Revoke => &[Service::WorkQueue, Service::Channels],
    })
  }
}

type Turn = SingleTransition<Reservation, Work>;

#[doc = "Owner = The panel host owns one reserve and the worker owns its in-flight connection."]
#[doc = "Lifetime = 1 session, ending when the host revokes the reply port."]
#[doc = "Cost = 1 running task, one replaceable queued task and one single-use reply port per task."]
#[doc = "Failure = Submission refusal or a dropped reply releases only its matching reservation."]
#[doc = "Recovery = The next opening may replenish or a bar refresh may request fresh frames."]
#[doc = "Late events = A replaced or stopped operation cannot deliver or release another operation."]
#[doc = "Authorize Initialize by panel host -> none"]
#[doc = "Authorize Refresh by status bar -> Submit, Revoke"]
#[doc = "Authorize Replenish by panel host -> Submit, Revoke"]
#[doc = "Authorize Ready by worker reply port -> Deliver"]
#[doc = "Authorize Failed by worker or submission queue -> none"]
#[doc = "Authorize Stop by panel host -> Revoke"]
impl SingleEffectMachine for Reservation {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Work;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn, Never> {
    Ok(Turn {
      state: Self::Vacant(Operation(0)),
      effect: None,
    })
  }

  fn handle(state: Self, request: Request) -> Result<Turn, Never> {
    match request {
      Request::Refresh => state.submit(Task::Prepare),
      Request::Replenish => state.submit(Task::Connect),
      Request::Ready(id) => state.settle(id, Some(Work::Deliver)),
      Request::Failed(id) => state.settle(id, None),
      Request::Stop => state.close(),
    }
  }
}

impl Reservation {
  fn submit(self, task: Task) -> Result<Turn, Never> {
    let last = match (self, task) {
      (Self::Vacant(last), _) | (Self::Pending(last), Task::Prepare) => last,
      (Self::Pending(_), Task::Connect) | (Self::Closed, _) => return self.unchanged(),
    };

    match last.0.checked_add(1) {
      Some(next) => {
        let id = Operation(next);
        Ok(Turn {
          state: Self::Pending(id),
          effect: Some(Work::Submit(Tagged { id, value: task })),
        })
      }
      None => self.close(),
    }
  }

  fn settle(self, id: Operation, effect: Option<Work>) -> Result<Turn, Never> {
    match Equality::from(self == Self::Pending(id)) {
      Equality::Equal => Ok(Turn {
        state: Self::Vacant(id),
        effect,
      }),
      Equality::Unequal => self.unchanged(),
    }
  }

  fn close(self) -> Result<Turn, Never> {
    match self {
      Self::Closed => self.unchanged(),
      Self::Pending(_) | Self::Vacant(_) => Ok(Turn {
        state: Self::Closed,
        effect: Some(Work::Revoke),
      }),
    }
  }

  fn unchanged(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: None,
    })
  }
}
