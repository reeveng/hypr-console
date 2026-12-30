//! Pairing confirms a peer and shares nothing until a collection is granted.
//! A disconnected writer may queue a write its current grant still allows.
//! That queue is released only after reconnect reports the grant is live.
//! Revocation observed then rejects the write. A grant that has not been
//! observed cannot be learned while the link is down.

use core::marker::PhantomData;

use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_state_machine::identity::{Grant, Operation};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct App(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Collection(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permit {
  pub app: App,
  pub collection: Collection,
  pub grant: Grant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Write {
  pub app: App,
  pub collection: Collection,
  pub operation: Operation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
  Unknown,
  Awaiting,
  Paired,
  Offline,
  Checking,
  Forgotten,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
  Quiet,
  Awaiting,
  Paired,
  Declined,
  Shared(Permit),
  Offline,
  Refresh,
  Queued(Operation),
  Admitted(Operation),
  Rejected(Operation),
  Repeated(Operation),
  Withdrawn(Grant),
  Forgotten,
  Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight {
  Shown,
  Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
  Live(Grant),
  Revoked(Grant),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State<const N: usize> {
  link: Link,
  permits: [Option<Permit>; N],
  queued: Option<Write>,
  notice: Notice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
  Discover,
  Confirm,
  Decline,
  Share(Permit),
  Disconnect,
  Reconnect,
  Revoke(Grant),
  Scope(Freshness),
  Forget,
  Enqueue(Write),
  Dispatch,
}

#[doc = "The explicit tag lets Kani 0.68 decode Option<Action> without overflowing."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Action {
  Present,
  Persist,
  Refresh,
  Release(Operation),
  Reject(Operation),
}

pub struct Gate<const N: usize>(PhantomData<[(); N]>);

type Turn<const N: usize> = SingleTransition<State<N>, Action>;

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Action::Present | Action::Persist | Action::Refresh => &[Service::Peers],
      Action::Release(_) => &[Service::FileSystem],
      Action::Reject(_) => &[Service::Authority],
    })
  }
}

impl<const N: usize> State<N> {
  pub fn link(self) -> Result<Link, Never> {
    Ok(self.link)
  }

  pub fn notice(self) -> Result<Notice, Never> {
    Ok(self.notice)
  }

  pub fn queued(self) -> Result<Option<Write>, Never> {
    Ok(self.queued)
  }

  pub fn see(self, app: App, collection: Collection) -> Result<Sight, Never> {
    Ok(match self.link {
      Link::Unknown | Link::Awaiting | Link::Forgotten => Sight::Hidden,
      Link::Paired | Link::Offline | Link::Checking => match find(&self.permits, app, collection)
      {
        Ok(Some(_)) => Sight::Shown,
        Ok(None) => Sight::Hidden,
      },
    })
  }

  fn new() -> Result<Self, console_core_never::Never> {
    Ok(Self {
      link: Link::Unknown,
      permits: [None; N],
      queued: None,
      notice: Notice::Quiet,
    })
  }
}

#[doc = "Owner = the pairing session holding the peer's scoped permits"]
#[doc = "Lifetime = 1 transition per input, with a queued write retained across disconnects"]
#[doc = "Cost = 1 queued write, N permit slots and at most one effect per turn"]
#[doc = "Failure = keep an unconfirmed write queued or reject it when authority is lost"]
#[doc = "Recovery = refresh scope on reconnection and on restore while checking"]
#[doc = "Late events = check the current link and permit before releasing a queued write"]
#[doc = "Authorize Initialize by the session restoring its grants -> Refresh"]
#[doc = "Authorize Discover by the peer directory -> Present"]
#[doc = "Authorize Confirm by the person confirming the displayed peer -> Persist"]
#[doc = "Authorize Decline by the person rejecting the peer -> none"]
#[doc = "Authorize Forget by the pairing owner -> Reject"]
#[doc = "Authorize Share by the collection grantor -> none"]
#[doc = "Authorize Revoke by the collection grantor -> Reject"]
#[doc = "Authorize Disconnect by the current link provider -> none"]
#[doc = "Authorize Reconnect by the authenticated link provider -> Refresh"]
#[doc = "Authorize Scope by the grant authority -> Reject"]
#[doc = "Authorize Enqueue by the requesting application -> Release, Reject"]
#[doc = "Authorize Dispatch by the queue owner checking current scope -> Release, Reject"]
impl<const N: usize> SingleEffectMachine for Gate<N> {
  type Input = ();
  type State = State<N>;
  type Request = Event;
  type Effect = Action;

  fn initialize((): &(), previous: Option<State<N>>) -> Result<Turn<N>, Never> {
    match previous {
      None => {
        let Ok(state) = State::new();
        stay(state)
      }
      Some(saved) => match saved.link {
        Link::Checking => refresh(saved),
        Link::Unknown | Link::Awaiting | Link::Paired | Link::Offline | Link::Forgotten => {
          stay(saved)
        }
      },
    }
  }

  fn handle(state: State<N>, event: Event) -> Result<Turn<N>, Never> {
    match event {
      Event::Discover | Event::Confirm | Event::Decline | Event::Forget => pairing(state, event),
      Event::Disconnect | Event::Reconnect | Event::Scope(_) => connection(state, event),
      Event::Share(_) | Event::Revoke(_) | Event::Enqueue(_) | Event::Dispatch => {
        access(state, event)
      }
    }
  }
}

fn pairing<const N: usize>(state: State<N>, event: Event) -> Result<Turn<N>, Never> {
  match event {
    Event::Discover => discover(state),
    Event::Confirm => confirm(state),
    Event::Decline => decline(state),
    Event::Forget => forget(state),
    Event::Share(_)
    | Event::Revoke(_)
    | Event::Disconnect
    | Event::Reconnect
    | Event::Scope(_)
    | Event::Enqueue(_)
    | Event::Dispatch => stay(state),
  }
}

fn connection<const N: usize>(state: State<N>, event: Event) -> Result<Turn<N>, Never> {
  match event {
    Event::Disconnect => disconnect(state),
    Event::Reconnect => reconnect(state),
    Event::Scope(Freshness::Live(grant)) => resume(state, grant),
    Event::Scope(Freshness::Revoked(grant)) => revoke(state, grant),
    Event::Discover
    | Event::Confirm
    | Event::Decline
    | Event::Forget
    | Event::Share(_)
    | Event::Revoke(_)
    | Event::Enqueue(_)
    | Event::Dispatch => stay(state),
  }
}

fn access<const N: usize>(state: State<N>, event: Event) -> Result<Turn<N>, Never> {
  match event {
    Event::Share(permit) => share(state, permit),
    Event::Revoke(grant) => revoke(state, grant),
    Event::Enqueue(write) => enqueue(state, write),
    Event::Dispatch => dispatch(state),
    Event::Discover
    | Event::Confirm
    | Event::Decline
    | Event::Forget
    | Event::Disconnect
    | Event::Reconnect
    | Event::Scope(_) => stay(state),
  }
}

enum Allowance {
  Permitted,
  Denied,
  Waiting,
}

fn stay<const N: usize>(state: State<N>) -> Result<Turn<N>, Never> {
  Ok(Turn {
    state,
    effect: None,
  })
}

fn discover<const N: usize>(mut state: State<N>) -> Result<Turn<N>, Never> {
  match state.link {
    Link::Unknown => {
      state.link = Link::Awaiting;
      state.notice = Notice::Awaiting;

      Ok(Turn {
        state,
        effect: Some(Action::Present),
      })
    }
    Link::Awaiting | Link::Paired | Link::Offline | Link::Checking | Link::Forgotten => {
      stay(state)
    }
  }
}

fn confirm<const N: usize>(mut state: State<N>) -> Result<Turn<N>, Never> {
  match state.link {
    Link::Awaiting => {
      state.link = Link::Paired;
      state.notice = Notice::Paired;

      Ok(Turn {
        state,
        effect: Some(Action::Persist),
      })
    }
    Link::Unknown | Link::Paired | Link::Offline | Link::Checking | Link::Forgotten => {
      stay(state)
    }
  }
}

fn decline<const N: usize>(mut state: State<N>) -> Result<Turn<N>, Never> {
  match state.link {
    Link::Awaiting => {
      state.link = Link::Unknown;
      state.notice = Notice::Declined;
      stay(state)
    }
    Link::Unknown | Link::Paired | Link::Offline | Link::Checking | Link::Forgotten => {
      stay(state)
    }
  }
}

fn share<const N: usize>(state: State<N>, permit: Permit) -> Result<Turn<N>, Never> {
  match state.link {
    Link::Paired => insert(state, permit),
    Link::Unknown | Link::Awaiting | Link::Offline | Link::Checking | Link::Forgotten => {
      stay(state)
    }
  }
}

fn insert<const N: usize>(mut state: State<N>, permit: Permit) -> Result<Turn<N>, Never> {
  state.notice = match find(&state.permits, permit.app, permit.collection) {
    Ok(Some(_)) => Notice::Shared(permit),
    Ok(None) => {
      let Ok(notice) = store(&mut state.permits, permit);
      notice
    }
  };
  stay(state)
}

fn disconnect<const N: usize>(mut state: State<N>) -> Result<Turn<N>, Never> {
  match state.link {
    Link::Paired | Link::Checking => {
      state.link = Link::Offline;
      state.notice = Notice::Offline;
      stay(state)
    }
    Link::Unknown | Link::Awaiting | Link::Offline | Link::Forgotten => stay(state),
  }
}

fn reconnect<const N: usize>(state: State<N>) -> Result<Turn<N>, Never> {
  match state.link {
    Link::Offline => refresh(state),
    Link::Unknown | Link::Awaiting | Link::Paired | Link::Checking | Link::Forgotten => {
      stay(state)
    }
  }
}

fn refresh<const N: usize>(mut state: State<N>) -> Result<Turn<N>, Never> {
  state.link = Link::Checking;
  state.notice = Notice::Refresh;

  Ok(Turn {
    state,
    effect: Some(Action::Refresh),
  })
}

fn resume<const N: usize>(state: State<N>, grant: Grant) -> Result<Turn<N>, Never> {
  match state.link {
    Link::Checking => match state.queued {
      None => paired(state),
      Some(write) => confirm_write(state, write, grant),
    },
    Link::Unknown | Link::Awaiting | Link::Paired | Link::Offline | Link::Forgotten => {
      stay(state)
    }
  }
}

fn confirm_write<const N: usize>(
  state: State<N>,
  write: Write,
  grant: Grant,
) -> Result<Turn<N>, Never> {
  match find(&state.permits, write.app, write.collection) {
    Ok(Some(permit)) => match Identity::SCHEMA.equivalent(&permit.grant, &grant) {
      Ok(Equivalence::Equal) => paired(state),
      Ok(Equivalence::Different) => stay(state),
    },
    Ok(None) => reject(state, write),
  }
}

fn paired<const N: usize>(mut state: State<N>) -> Result<Turn<N>, Never> {
  state.link = Link::Paired;
  state.notice = Notice::Paired;
  stay(state)
}

fn revoke<const N: usize>(state: State<N>, grant: Grant) -> Result<Turn<N>, Never> {
  match state.link {
    Link::Paired | Link::Checking => withdraw(state, grant),
    Link::Unknown | Link::Awaiting | Link::Offline | Link::Forgotten => stay(state),
  }
}

fn withdraw<const N: usize>(mut state: State<N>, grant: Grant) -> Result<Turn<N>, Never> {
  let Ok(()) = clear(&mut state.permits, grant);
  state.notice = Notice::Withdrawn(grant);

  match state.queued {
    None => {
      state.link = Link::Paired;
      stay(state)
    }
    Some(write) => match allowance(&state, write) {
      Ok(Allowance::Permitted | Allowance::Waiting) => stay(state),
      Ok(Allowance::Denied) => {
        state.link = Link::Paired;
        reject(state, write)
      }
    },
  }
}

fn forget<const N: usize>(mut state: State<N>) -> Result<Turn<N>, Never> {
  state.link = Link::Forgotten;
  state.permits = [None; N];
  state.notice = Notice::Forgotten;

  match state.queued {
    None => stay(state),
    Some(write) => reject(state, write),
  }
}

fn enqueue<const N: usize>(state: State<N>, write: Write) -> Result<Turn<N>, Never> {
  match state.queued {
    Some(saved) => duplicate(state, saved, write),
    None => match allowance(&state, write) {
      Ok(Allowance::Permitted) => release(state, write),
      Ok(Allowance::Denied) => reject(state, write),
      Ok(Allowance::Waiting) => queue(state, write),
    },
  }
}

fn duplicate<const N: usize>(
  mut state: State<N>,
  saved: Write,
  write: Write,
) -> Result<Turn<N>, Never> {
  match Identity::SCHEMA.equivalent(&saved, &write) {
    Ok(Equivalence::Equal) => state.notice = Notice::Repeated(write.operation),
    Ok(Equivalence::Different) => {}
  }

  stay(state)
}

fn queue<const N: usize>(mut state: State<N>, write: Write) -> Result<Turn<N>, Never> {
  state.queued = Some(write);
  state.notice = Notice::Queued(write.operation);
  stay(state)
}

fn dispatch<const N: usize>(state: State<N>) -> Result<Turn<N>, Never> {
  match state.queued {
    None => stay(state),
    Some(write) => match allowance(&state, write) {
      Ok(Allowance::Permitted) => release(state, write),
      Ok(Allowance::Denied) => reject(state, write),
      Ok(Allowance::Waiting) => stay(state),
    },
  }
}

fn release<const N: usize>(mut state: State<N>, write: Write) -> Result<Turn<N>, Never> {
  state.queued = None;
  state.notice = Notice::Admitted(write.operation);

  Ok(Turn {
    state,
    effect: Some(Action::Release(write.operation)),
  })
}

fn reject<const N: usize>(mut state: State<N>, write: Write) -> Result<Turn<N>, Never> {
  state.queued = None;
  state.notice = Notice::Rejected(write.operation);

  Ok(Turn {
    state,
    effect: Some(Action::Reject(write.operation)),
  })
}

fn allowance<const N: usize>(
  state: &State<N>,
  write: Write,
) -> ::core::result::Result<Allowance, ::console_core_never::Never> {
  Ok(match find(&state.permits, write.app, write.collection) {
    Ok(None) => Allowance::Denied,
    Ok(Some(_)) => match state.link {
      Link::Paired => Allowance::Permitted,
      Link::Offline | Link::Checking => Allowance::Waiting,
      Link::Unknown | Link::Awaiting | Link::Forgotten => Allowance::Denied,
    },
  })
}

fn find<const N: usize>(
  permits: &[Option<Permit>; N],
  app: App,
  collection: Collection,
) -> Result<Option<Permit>, Never> {
  for slot in permits {
    match slot {
      Some(permit) => {
        match Identity::SCHEMA.equivalent(&(permit.app, permit.collection), &(app, collection)) {
          Ok(Equivalence::Equal) => return Ok(Some(*permit)),
          Ok(Equivalence::Different) => {}
        }
      }
      None => {}
    }
  }

  Ok(None)
}

fn store<const N: usize>(
  permits: &mut [Option<Permit>; N],
  permit: Permit,
) -> Result<Notice, Never> {
  for slot in permits {
    match slot {
      Some(_) => {}
      None => {
        *slot = Some(permit);
        return Ok(Notice::Shared(permit));
      }
    }
  }

  Ok(Notice::Full)
}

fn clear<const N: usize>(permits: &mut [Option<Permit>; N], grant: Grant) -> Result<(), Never> {
  for slot in permits {
    match slot {
      Some(permit) => match Identity::SCHEMA.equivalent(&permit.grant, &grant) {
        Ok(Equivalence::Equal) => *slot = None,
        Ok(Equivalence::Different) => {}
      },
      None => {}
    }
  }

  Ok(())
}
