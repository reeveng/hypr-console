//! A single listener turn has a bounded accept budget. Both doors share the
//! pending queue. A partial read moves to the back with its original deadline.
//! Each read hands its peer to the driver until the synchronous reply arrives.

use console_operating_system_waiting::clock::Instant;
use core::cmp::Ordering;
use std::collections::VecDeque;

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_number_conversion::{fixed_index, index};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, ElapsedTime};

use super::{ACCEPTS_PER_TURN, Frame, PENDING_REQUESTS};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Pending<T> {
  pub peer: T,
  pub expires: Instant,
}

#[derive(Default)]
enum Phase {
  #[default]
  Listening,
  Accepting {
    left: u8,
  },
  Reading {
    expires: Instant,
  },
}

pub(super) struct Inbox<T> {
  waiting: VecDeque<Pending<T>>,
  phase: Phase,
}

impl<T> Default for Inbox<T> {
  fn default() -> Self {
    Self {
      waiting: VecDeque::new(),
      phase: Phase::Listening,
    }
  }
}

pub(super) enum Attempt<T> {
  Accepted(Pending<T>),
  Retry,
  End,
}

pub(super) enum Request<T> {
  Begin,
  Attempted(Attempt<T>),
  Expire(Instant),
  Readable(u64),
  Read(T, Frame),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work<T> {
  Accept,
  Read(T),
  Dispatch(T),
}

impl<T> EffectDependencies for Work<T> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Accept => &[Service::Clock, Service::Channels],
      Self::Read(_) => &[Service::Channels],
      Self::Dispatch(_) => &[Service::Panels],
    })
  }
}

type Turn<T> = SingleTransition<Inbox<T>, Work<T>>;

#[doc = "Owner = Panel service listener"]
#[doc = "Lifetime = 1 listener session"]
#[doc = "Cost = 1 bounded queue shared by both sockets with a fixed accept budget per turn"]
#[doc = "Failure = Close or expire incomplete requests without dispatching them."]
#[doc = "Recovery = Requeue partial reads with their original deadline."]
#[doc = "Late events = The driver returns each synchronously borrowed peer once. Replies outside their phase are ignored."]
#[doc = "Authorize Initialize by panel service -> none"]
#[doc = "Authorize Begin by listener readiness -> Accept"]
#[doc = "Authorize Attempted by socket acceptor -> Accept"]
#[doc = "Authorize Expire by monotonic clock -> none"]
#[doc = "Authorize Readable by peer readiness -> Read"]
#[doc = "Authorize Read by request reader -> Dispatch"]
impl<T> SingleEffectMachine for Inbox<T> {
  type State = Self;
  type Input = ();
  type Request = Request<T>;
  type Effect = Work<T>;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn<T>, Never> {
    Self::default().listen()
  }

  fn handle(state: Self, request: Request<T>) -> Result<Turn<T>, Never> {
    match state.phase {
      Phase::Listening => state.listening(request),
      Phase::Accepting { left } => state.accepting(left, request),
      Phase::Reading { expires } => state.reading(expires, request),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Capacity {
  Available,
  Full,
}

impl<T> Inbox<T> {
  pub(super) fn peers(&self) -> Result<impl Iterator<Item = &T>, Never> {
    Ok(self.waiting.iter().map(|pending| &pending.peer))
  }

  pub(super) fn capacity(&self) -> Result<Capacity, Never> {
    let Ok(count) = fixed_index(self.waiting.len());
    Ok(match count.cmp(&PENDING_REQUESTS) {
      Ordering::Less => Capacity::Available,
      Ordering::Equal | Ordering::Greater => Capacity::Full,
    })
  }

  pub(super) fn timeout(&self, now: Instant) -> Result<Option<Duration>, Never> {
    let first = self.waiting.iter().map(|pending| pending.expires).min();
    Ok(first.map(|expires| expires.time_since_or_zero(now)))
  }

  fn listening(mut self, request: Request<T>) -> Result<Turn<T>, Never> {
    match request {
      Request::Begin => self.next_accept(ACCEPTS_PER_TURN),
      Request::Expire(now) => {
        self.waiting.retain(|pending| pending.expires > now);
        self.listen()
      }
      Request::Readable(at) => self.read(at),
      Request::Attempted(_) | Request::Read(..) => self.listen(),
    }
  }

  fn next_accept(mut self, attempts: u8) -> Result<Turn<T>, Never> {
    let Ok(capacity) = self.capacity();

    match (attempts, capacity) {
      (0, _) | (_, Capacity::Full) => self.listen(),
      (1.., Capacity::Available) => {
        self.phase = Phase::Accepting {
          left: attempts.within_limits_subtract(1),
        };
        self.emit(Some(Work::Accept))
      }
    }
  }

  fn accepting(mut self, left: u8, request: Request<T>) -> Result<Turn<T>, Never> {
    match request {
      Request::Attempted(Attempt::Accepted(peer)) => {
        self.waiting.push_back(peer);
        self.next_accept(left)
      }
      Request::Attempted(Attempt::Retry) => self.next_accept(left),
      Request::Attempted(Attempt::End) => self.listen(),
      Request::Begin | Request::Expire(_) | Request::Readable(_) | Request::Read(..) => {
        self.emit(None)
      }
    }
  }

  fn read(mut self, at: u64) -> Result<Turn<T>, Never> {
    let Ok(position) = index(at);

    match self.waiting.remove(position) {
      Some(Pending { peer, expires }) => {
        self.phase = Phase::Reading { expires };
        self.emit(Some(Work::Read(peer)))
      }
      None => self.listen(),
    }
  }

  fn reading(mut self, expires: Instant, request: Request<T>) -> Result<Turn<T>, Never> {
    match request {
      Request::Read(peer, Frame::Waiting) => {
        self.waiting.push_back(Pending { peer, expires });
        self.listen()
      }
      Request::Read(peer, Frame::Ready) => {
        self.phase = Phase::Listening;
        self.emit(Some(Work::Dispatch(peer)))
      }
      Request::Read(_, Frame::Closed) => self.listen(),
      Request::Begin | Request::Expire(_) | Request::Readable(_) | Request::Attempted(_) => {
        self.emit(None)
      }
    }
  }

  fn listen(mut self) -> Result<Turn<T>, Never> {
    self.phase = Phase::Listening;
    self.emit(None)
  }

  fn emit(self, effect: Option<Work<T>>) -> Result<Turn<T>, Never> {
    Ok(Turn {
      state: self,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_waiting::clock::SystemMonotonicClock;

  #[test]
  fn interrupted_accepts_spend_the_turn_without_filling_the_queue() {
    let mut inbox = Inbox::<u32>::default();
    let Ok(mut work) = Inbox::apply_to(&mut inbox, Request::Begin);

    for _ in 0..ACCEPTS_PER_TURN {
      assert_eq!(work, Some(Work::Accept));
      let Ok(next) = Inbox::apply_to(&mut inbox, Request::Attempted(Attempt::Retry));
      work = next;
    }

    assert_eq!(work, None);
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Begin),
      Ok(Some(Work::Accept))
    );
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Attempted(Attempt::End)),
      Ok(None)
    );
    assert!(inbox.waiting.is_empty());
  }

  #[test]
  fn a_partial_read_yields_to_the_next_peer_without_extending_its_deadline()
  -> Result<(), &'static str> {
    let Ok(now) = SystemMonotonicClock::observe();
    let first = Duration::from_millis(10);
    let later = Duration::from_millis(20);
    let expires = now.checked_add(first).ok_or("no first deadline")?;
    let last = now.checked_add(later).ok_or("no second deadline")?;
    let mut inbox = Inbox::default();
    let Ok(_) = Inbox::apply_to(&mut inbox, Request::Begin);

    for pending in [
      Pending { peer: 1, expires },
      Pending {
        peer: 2,
        expires: last,
      },
    ] {
      let Ok(_) = Inbox::apply_to(&mut inbox, Request::Attempted(Attempt::Accepted(pending)));
    }

    let Ok(_) = Inbox::apply_to(&mut inbox, Request::Attempted(Attempt::End));
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Readable(0)),
      Ok(Some(Work::Read(1)))
    );
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Read(1, Frame::Waiting)),
      Ok(None)
    );
    assert_eq!(inbox.timeout(now), Ok(Some(first)));
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Readable(0)),
      Ok(Some(Work::Read(2)))
    );
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Read(2, Frame::Ready)),
      Ok(Some(Work::Dispatch(2)))
    );
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Expire(expires)),
      Ok(None)
    );
    assert_eq!(Inbox::apply_to(&mut inbox, Request::Readable(0)), Ok(None));
    assert_eq!(inbox.timeout(now), Ok(None));
    Ok(())
  }

  #[test]
  fn the_last_slot_stops_accepts_until_a_peer_closes() {
    let Ok(expires) = SystemMonotonicClock::observe();
    let mut inbox = Inbox::default();

    for peer in 1..PENDING_REQUESTS {
      inbox.waiting.push_back(Pending { peer, expires });
    }

    let last = Pending {
      peer: PENDING_REQUESTS,
      expires,
    };
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Begin),
      Ok(Some(Work::Accept))
    );
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Attempted(Attempt::Accepted(last))),
      Ok(None)
    );
    assert_eq!(inbox.capacity(), Ok(Capacity::Full));
    assert_eq!(Inbox::apply_to(&mut inbox, Request::Begin), Ok(None));
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Readable(0)),
      Ok(Some(Work::Read(1)))
    );
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Read(1, Frame::Closed)),
      Ok(None)
    );
    assert_eq!(
      Inbox::apply_to(&mut inbox, Request::Begin),
      Ok(Some(Work::Accept))
    );
  }
}
