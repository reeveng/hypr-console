//! Each permit owns one connection. A transition returns the old charge
//! once. A replacement must fit the shared limits before the parent commits
//! either the new phase or the change in reserved bytes.

use super::{Listener, Pending, Phase};
use console_core_operation_slots::SlotEntry;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy)]
pub(super) enum Request {
  HandshakeComplete,
  Accept,
  Release,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ReturnCharge(pub(super) Phase);

impl EffectDependencies for ReturnCharge {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Memory])
  }
}

pub(super) struct Connection;

type State = SlotEntry<Pending, ()>;
type Turn = SingleTransition<State, ReturnCharge>;

#[doc = "Owner = admission slot for one listener and permit generation"]
#[doc = "Lifetime = 1 deadline shared by handshake and accept"]
#[doc = "Cost = 1 reservation bounded by the phase limit and shared memory budget"]
#[doc = "Failure = retain the old phase and charge until the exchange succeeds"]
#[doc = "Recovery = the service timer releases abandoned permits and returns each charge once"]
#[doc = "Late events = admission rejects a retired generation before invoking the machine"]
#[doc = "Authorize Initialize by listener -> none"]
#[doc = "Authorize HandshakeComplete by permit holder -> ReturnCharge"]
#[doc = "Authorize Accept by permit holder -> ReturnCharge"]
#[doc = "Authorize Release by permit holder -> ReturnCharge"]
impl SingleEffectMachine for Connection {
  type Input = Listener;
  type State = State;
  type Request = Request;
  type Effect = ReturnCharge;

  fn initialize(listener: &Listener, previous: Option<State>) -> Result<Turn, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => SlotEntry::Occupied(Pending {
        listener: *listener,
        phase: Phase::HalfOpen,
      }),
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: State, request: Request) -> Result<Turn, Never> {
    let pending = match state {
      SlotEntry::Occupied(pending) => pending,
      SlotEntry::Vacant(()) => {
        return Ok(SingleTransition {
          state,
          effect: None,
        });
      }
    };
    let next = match (pending.phase, request) {
      (Phase::HalfOpen, Request::HandshakeComplete) => SlotEntry::Occupied(Pending {
        phase: Phase::WaitingToAccept,
        ..pending
      }),
      (Phase::WaitingToAccept, Request::Accept)
      | (Phase::HalfOpen | Phase::WaitingToAccept, Request::Release) => SlotEntry::Vacant(()),
      (Phase::HalfOpen, Request::Accept)
      | (Phase::WaitingToAccept, Request::HandshakeComplete) => {
        return Ok(SingleTransition {
          state,
          effect: None,
        });
      }
    };
    Ok(SingleTransition {
      state: next,
      effect: Some(ReturnCharge(pending.phase)),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use Phase::{HalfOpen, WaitingToAccept};
  use Request::{Accept, HandshakeComplete, Release};

  #[test]
  fn a_charge_returns_once_per_phase() -> Result<(), Never> {
    let listener = Listener(42);
    let half = || {
      SlotEntry::Occupied(Pending {
        listener,
        phase: HalfOpen,
      })
    };
    let ready = || {
      SlotEntry::Occupied(Pending {
        listener,
        phase: WaitingToAccept,
      })
    };
    let closed = || SlotEntry::Vacant(());
    let Ok(start) = Connection::initialize(&listener, None);
    assert_eq!(start.state, half());
    assert_eq!(start.effect, None);

    for (state, request, next, refund) in [
      (half(), HandshakeComplete, ready(), Some(HalfOpen)),
      (half(), Accept, half(), None),
      (half(), Release, closed(), Some(HalfOpen)),
      (ready(), HandshakeComplete, ready(), None),
      (ready(), Accept, closed(), Some(WaitingToAccept)),
      (ready(), Release, closed(), Some(WaitingToAccept)),
      (closed(), HandshakeComplete, closed(), None),
      (closed(), Accept, closed(), None),
      (closed(), Release, closed(), None),
    ] {
      let Ok(turn) = Connection::handle(state, request);
      assert_eq!(turn.state, next);
      assert_eq!(turn.effect, refund.map(ReturnCharge));
    }

    Ok(())
  }
}
