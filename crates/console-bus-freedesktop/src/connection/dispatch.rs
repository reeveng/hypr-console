//! One socket epoch. A serial is issued once, only by a successful send.
//! Exclusive access covers admission through registration and each complete read.

use super::{ConnectionError, Disconnected, Dispatched, Instant, Message, PENDING_CALLS};
use crate::replies::{Pending, Received};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

pub(super) struct Waiting<Tag> {
  pub tag: Tag,
  pub until: Instant,
}

pub(super) enum Calls<Tag> {
  Open(Pending<Waiting<Tag>>),
  Closed(ConnectionError),
}

impl<Tag> Default for Calls<Tag> {
  fn default() -> Self {
    let Ok(pending) = Pending::new();
    Self::Open(pending)
  }
}

pub(super) enum Read {
  Message(Message),
  Expired(u32),
  Failed(ConnectionError),
}

#[derive(Debug, PartialEq)]
pub(super) enum Work<Tag> {
  Deliver(Dispatched<Tag>),
  Shutdown(Disconnected<Tag>),
}

impl<Tag> EffectDependencies for Work<Tag> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Deliver(_) => &[],
      Self::Shutdown(_) => &[Service::Channels],
    })
  }
}

impl<Tag> Calls<Tag> {
  pub fn open(&self) -> Result<&Pending<Waiting<Tag>>, ConnectionError> {
    match self {
      Self::Open(pending) => Ok(pending),
      Self::Closed(reason) => Err(reason.clone()),
    }
  }

  pub fn admit(&mut self) -> Result<&mut Pending<Waiting<Tag>>, ConnectionError> {
    let pending = match self {
      Self::Open(pending) => pending,
      Self::Closed(reason) => return Err(reason.clone()),
    };
    let Ok(count) = pending.len();

    match count {
      PENDING_CALLS.. => Err(ConnectionError::CallsFull),
      _ => Ok(pending),
    }
  }

  pub fn close(&mut self, reason: ConnectionError) -> Result<Disconnected<Tag>, Never> {
    let (cause, pending) = match self {
      Self::Closed(previous) => (previous.clone(), Vec::new()),
      Self::Open(calls) => {
        let Ok(waiting) = calls.take();
        let tags = waiting.map(|call| call.tag).collect();
        *self = Self::Closed(reason.clone());
        (reason, tags)
      }
    };
    Ok(Disconnected {
      reason: cause,
      pending,
    })
  }

  pub fn earliest(&self) -> Result<Option<(u32, Instant)>, ConnectionError> {
    let pending = self.open()?;
    let Ok(next) = pending.earliest(|call| call.until);
    Ok(next)
  }
}

type Turn<Tag> = SingleTransition<Calls<Tag>, Work<Tag>>;

#[doc = "Owner = One dispatcher holds the tags for one socket."]
#[doc = "Lifetime = 1 connection until shutdown or drop"]
#[doc = "Cost = 32 pending calls maximum and one delivery per read"]
#[doc = "Failure = An interrupted frame retires every outstanding tag once."]
#[doc = "Recovery = Open a fresh dispatcher on a new socket."]
#[doc = "Late events = An expired serial is unmatched and closed sockets ignore reads."]
#[doc = "Authorize Initialize by socket owner -> none"]
#[doc = "Authorize Message by socket reader -> Deliver"]
#[doc = "Authorize Expired by socket reader -> Deliver"]
#[doc = "Authorize Failed by socket reader -> Shutdown"]
impl<Tag> SingleEffectMachine for Calls<Tag> {
  type Input = ();
  type State = Self;
  type Request = Read;
  type Effect = Work<Tag>;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn<Tag>, Never> {
    Ok(Turn {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Read) -> Result<Turn<Tag>, Never> {
    let pending = match &mut state {
      Self::Open(calls) => calls,
      Self::Closed(_) => {
        return Ok(Turn {
          state,
          effect: None,
        });
      }
    };
    let effect = match request {
      Read::Message(message) => {
        let Ok(received) = pending.received(message);
        let Ok(reply) = deliver(received);
        Some(Work::Deliver(reply))
      }
      Read::Expired(serial) => {
        let Ok(expired) = pending.remove(serial);
        expired.map(|call| Work::Deliver(Dispatched::TimedOut(call.tag)))
      }
      Read::Failed(reason) => {
        let Ok(disconnected) = state.close(reason);
        Some(Work::Shutdown(disconnected))
      }
    };
    Ok(Turn { state, effect })
  }
}

fn deliver<Tag>(received: Received<Waiting<Tag>>) -> Result<Dispatched<Tag>, Never> {
  Ok(Dispatched::Message(match received {
    Received::Reply { to, reply } => Received::Reply { to: to.tag, reply },
    Received::Error { to, error } => Received::Error { to: to.tag, error },
    Received::Call(call) => Received::Call(call),
    Received::Signal(signal) => Received::Signal(signal),
    Received::Unmatched(other) => Received::Unmatched(other),
  }))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::messages::Kind;
  use console_core_time::Duration;
  use console_operating_system_waiting::clock::SystemMonotonicClock;

  #[test]
  fn expiry_and_duplicate_delivery_cannot_settle_another_call() -> Result<(), ConnectionError> {
    let Ok(now) = SystemMonotonicClock::observe();
    let later = now
      .checked_add(Duration::from_secs(1))
      .ok_or(ConnectionError::TimedOut)?;
    let mut calls = Calls::default();
    let pending = calls.admit()?;
    let Ok(()) = pending.sent(
      1,
      Waiting {
        tag: "first",
        until: later,
      },
    );
    let second = calls.admit()?;
    let Ok(()) = second.sent(
      2,
      Waiting {
        tag: "second",
        until: now,
      },
    );
    assert_eq!(calls.earliest(), Ok(Some((2, now))));
    let Ok(expired) = Calls::apply_to(&mut calls, Read::Expired(2));
    assert!(matches!(
      expired,
      Some(Work::Deliver(Dispatched::TimedOut("second")))
    ));
    let Ok(stale) = Calls::apply_to(&mut calls, Read::Expired(2));
    assert_eq!(stale, None);
    assert_eq!(calls.earliest(), Ok(Some((1, later))));

    for (serial, expected) in [(2, None), (1, Some("first")), (1, None)] {
      let reply = Message {
        kind: Kind::Answer,
        reply_to: Some(serial),
        ..Message::default()
      };
      let Ok(work) = Calls::apply_to(&mut calls, Read::Message(reply.clone()));
      let received = match expected {
        Some(to) => Received::Reply { to, reply },
        None => Received::Unmatched(reply),
      };
      assert_eq!(work, Some(Work::Deliver(Dispatched::Message(received))));
    }

    assert_eq!(calls.earliest(), Ok(None));
    Ok(())
  }

  #[test]
  fn refusal_preserves_all_tags_and_stop_retires_them_once() -> Result<(), ConnectionError> {
    let Ok(until) = SystemMonotonicClock::observe();
    let mut calls = Calls::default();

    for serial in 1..=32 {
      let pending = calls.admit()?;
      let Ok(()) = pending.sent(serial, Waiting { tag: serial, until });
    }

    assert!(matches!(calls.admit(), Err(ConnectionError::CallsFull)));
    let Ok(work) = Calls::apply_to(&mut calls, Read::Failed(ConnectionError::Stopped));
    assert_eq!(
      work,
      Some(Work::Shutdown(Disconnected {
        reason: ConnectionError::Stopped,
        pending: (1..=32).collect(),
      }))
    );
    assert_eq!(calls.earliest(), Err(ConnectionError::Stopped));
    assert!(matches!(calls.admit(), Err(ConnectionError::Stopped)));
    let Ok(late) = Calls::apply_to(&mut calls, Read::Failed(ConnectionError::Ended));
    assert_eq!(late, None);
    let Ok(fresh) = Calls::initialize(&(), Some(calls));
    assert_eq!(fresh.state.earliest(), Ok(None));
    Ok(())
  }
}
