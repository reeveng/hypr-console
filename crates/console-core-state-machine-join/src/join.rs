//! Wait for one result from each of two independent branches in either order.
//! Both branches carry the same parent operation ID. The first value on each
//! side wins. Completing or cancelling closes the join permanently.
//!
//! The parent starts the branches and handles timeouts and cleanup. To wait
//! for both outcomes even on failure, use `Result` payloads. To fail fast,
//! cancel the join when the parent sees the first error.

use console_core_state_machine_contract::identity::Tagged;
use console_core_state_machine_contract::{
  EffectDependencies, Fit, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Join<Id, Left, Right> {
  Waiting(Id),
  HaveLeft(Tagged<Id, Left>),
  HaveRight(Tagged<Id, Right>),
  #[default]
  Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<Left, Right> {
  Left(Left),
  Right(Right),
  Cancel,
}

#[doc = "Local delivery to the parent in branch order, regardless of arrival order."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Joined<Left, Right> {
  pub left: Left,
  pub right: Right,
}

impl<Left, Right> EffectDependencies for Joined<Left, Right> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

#[doc = "Owner = The parent owns two branches and the join retains the first unmatched value."]
#[doc = "Lifetime = 1 operation until both outcomes arrive or the parent cancels"]
#[doc = "Cost = 1 identity comparison and at most one paired result per reply"]
#[doc = "Failure = Cancellation drops the held result and closes the join."]
#[doc = "Recovery = Start a new join with a fresh ID after cancellation or failure."]
#[doc = "Late events = The first value per branch wins and other identities cannot settle the join."]
#[doc = "Authorize Initialize by branch owner -> none"]
#[doc = "Authorize Tagged by branch owner or its workers -> Tagged"]
impl<Id: Copy + Eq, Left, Right> SingleEffectMachine for Join<Id, Left, Right> {
  type Input = Id;
  type State = Self;
  type Request = Tagged<Id, Request<Left, Right>>;
  type Effect = Tagged<Id, Joined<Left, Right>>;

  #[doc = "Always start a new operation with a fresh ID. A saved half belongs to"]
  #[doc = "the previous operation. Continue a live join by passing its state to handle."]
  fn initialize(id: &Id, _: Option<Self>) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: Self::Waiting(*id),
      effect: None,
    })
  }

  fn handle(
    state: Self,
    request: Self::Request,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    let id = match &state {
      Self::Waiting(id)
      | Self::HaveLeft(Tagged { id, .. })
      | Self::HaveRight(Tagged { id, .. }) => *id,
      Self::Closed => return quiet(state),
    };

    let Ok(fit) = Fit::between(&id, &request.id);

    match fit {
      Fit::Different => return quiet(state),
      Fit::Same => {}
    }

    state.receive(id, request.value)
  }
}

type Turn<Id, Left, Right> =
  SingleTransition<Join<Id, Left, Right>, Tagged<Id, Joined<Left, Right>>>;

impl<Id, Left, Right> Join<Id, Left, Right> {
  fn receive(
    self,
    id: Id,
    request: Request<Left, Right>,
  ) -> Result<Turn<Id, Left, Right>, Never> {
    let (left, right) = match (self, request) {
      (Self::Waiting(_), first @ (Request::Left(_) | Request::Right(_) | Request::Cancel)) => {
        return Self::first(id, first);
      }
      (Self::HaveLeft(held), Request::Right(value)) => (held.value, value),
      (Self::HaveRight(held), Request::Left(value)) => (value, held.value),
      (same @ Self::HaveLeft(_), Request::Left(_))
      | (same @ Self::HaveRight(_), Request::Right(_)) => return quiet(same),
      (Self::Closed, Request::Left(_) | Request::Right(_) | Request::Cancel)
      | (Self::HaveLeft(_) | Self::HaveRight(_), Request::Cancel) => return quiet(Self::Closed),
    };

    Ok(SingleTransition {
      state: Self::Closed,
      effect: Some(Tagged {
        id,
        value: Joined { left, right },
      }),
    })
  }

  fn first(id: Id, request: Request<Left, Right>) -> Result<Turn<Id, Left, Right>, Never> {
    match request {
      Request::Left(value) => quiet(Self::HaveLeft(Tagged { id, value })),
      Request::Right(value) => quiet(Self::HaveRight(Tagged { id, value })),
      Request::Cancel => quiet(Self::Closed),
    }
  }
}

fn quiet<State, Effect>(state: State) -> Result<SingleTransition<State, Effect>, Never> {
  Ok(SingleTransition {
    state,
    effect: None,
  })
}
