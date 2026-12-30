//! An opt-in exchange of one confirmed document with one designated peer.
//!
//! The trusted session owner validates a fresh authority and a canonical
//! receipt before calling [Transfer::approve]. Each authority is local to
//! its issuer. Only that issuer may bind a recovery provider and endpoint.
//! [Transfer::confirm] checks the reopened revision and payload together.
//! The caller can release storage before [Transfer::send_confirmed], or run
//! both steps together with [Transfer::send].
//!
//! Providers bound the payload and enforce deadlines. The owner serializes
//! calls with cancellation and revocation. A failed exchange might already
//! have reached its peer, so each approval authorizes at most one send.

use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition, identity::Tagged,
  portable::Effect,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
  Denied,
  Cancelled,
  Revoked,
  InvalidReceipt,
  Storage,
  Mismatch,
  Network,
  Expired,
  Spent,
  Unconfirmed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Document<Revision, Payload> {
  pub revision: Revision,
  pub payload: Payload,
}

#[doc = "Reopen the authoritative document and confirm its durability."]
pub trait Recovery<Revision, Payload> {
  fn reopen(&mut self) -> Result<Document<Revision, Payload>, Failure>;
}

#[doc = "One bounded exchange with the preselected peer. The provider owns"]
#[doc = "the endpoint and deadline. Refusal or timeout must never trigger a resend."]
pub trait Network<Payload> {
  fn echo(&mut self, payload: Payload) -> Result<Payload, Failure>;
}

#[must_use = "reopen the document with the assigned recovery provider"]
fn reopen<R, P, Source: Recovery<R, P>>() -> impl Effect<Document<R, P>, Failure, Source> {
  Source::reopen
}

#[must_use = "perform exactly one exchange on the supplied endpoint"]
fn echo<P, Peer: Network<P>>(payload: P) -> impl Effect<P, Failure, Peer> {
  move |network: &mut Peer| network.echo(payload)
}

#[doc = "An exclusive, non-cloneable approval for one document at one endpoint."]
pub struct Transfer<Authority, Revision, Payload>(Session<Authority, Revision, Payload>);

#[derive(Clone, Copy)]
struct Session<A, R, P> {
  grant: A,
  phase: Phase<R, P>,
}

#[derive(Clone, Copy)]
enum Phase<R, P> {
  Approved(Document<R, P>),
  Checking(Document<R, P>),
  Confirmed(P),
  Sending(P),
  Delivered,
  Failed(Failure),
}

enum Event<R, P> {
  Confirm,
  Reopened(Result<Document<R, P>, Failure>),
  Send,
  Echoed(Result<P, Failure>),
  Cancel,
  Revoke,
}

#[derive(Debug, PartialEq, Eq)]
enum Work<P> {
  Reopen,
  Echo(P),
}

impl<P> EffectDependencies for Work<P> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Reopen => &[Service::FileSystem],
      Self::Echo(_) => &[Service::Network],
    })
  }
}

impl<R: Copy + Eq, P: Copy + Eq> Document<R, P> {
  fn confirm(self, reopened: Self) -> Result<P, Failure> {
    let Ok(relation) = Identity::<Self>::SCHEMA.equivalent(&self, &reopened);

    match relation {
      Equivalence::Different => Err(Failure::Mismatch),
      Equivalence::Equal => Ok(reopened.payload),
    }
  }
}

impl<R: Copy + Eq, P: Copy + Eq> Phase<R, P> {
  fn echoed(expected: P, result: Result<P, Failure>) -> Result<Self, Never> {
    let reply = match result {
      Ok(payload) => payload,
      Err(failure) => return Ok(Self::Failed(failure)),
    };
    let Ok(relation) = Identity::<P>::SCHEMA.equivalent(&expected, &reply);

    Ok(match relation {
      Equivalence::Equal => Self::Delivered,
      Equivalence::Different => Self::Failed(Failure::Mismatch),
    })
  }

  fn advance(self, event: Event<R, P>) -> Result<(Self, Option<Work<P>>), Never> {
    use Phase::*;
    Ok(match (self, event) {
      (done @ (Delivered | Failed(_)), _) => (done, None),
      (_, Event::Cancel) => (Failed(Failure::Cancelled), None),
      (_, Event::Revoke) => (Failed(Failure::Revoked), None),
      (Approved(approval), Event::Confirm) => (Checking(approval), Some(Work::Reopen)),
      (Checking(approval), Event::Reopened(result)) => {
        let next = match result.and_then(|document| approval.confirm(document)) {
          Ok(payload) => Confirmed(payload),
          Err(failure) => Failed(failure),
        };
        (next, None)
      }
      (Confirmed(payload), Event::Send) => (Sending(payload), Some(Work::Echo(payload))),
      (Sending(payload), Event::Echoed(result)) => {
        let Ok(next) = Self::echoed(payload, result);
        (next, None)
      }
      (unchanged, _) => (unchanged, None),
    })
  }
}

impl<A: Copy + Eq, R, P> Session<A, R, P> {
  fn check(&self, grant: A) -> Result<(), Failure> {
    let Ok(relation) = Identity::<A>::SCHEMA.equivalent(&self.grant, &grant);

    match relation {
      Equivalence::Equal => Ok(()),
      Equivalence::Different => Err(Failure::Denied),
    }
  }
}

#[doc = "Owner = The approving session holds the sole export slot and its fresh grant."]
#[doc = "Lifetime = 1 transfer through cancellation, revocation or the provider deadline."]
#[doc = "Cost = 1 confirmed reopen and at most one bounded payload exchange, with no retry."]
#[doc = "Failure = Retire the approval on failed recovery, uncertain send or incorrect echo."]
#[doc = "Recovery = A new export requires fresh approval and another confirmed reopen."]
#[doc = "Late events = Only a matching grant in the expected phase may consume a reply."]
#[doc = "Authorize Initialize by the session owner -> none"]
#[doc = "Authorize Tagged by the matching session grant -> Reopen, Echo"]
impl<A: Copy + Eq, R: Copy + Eq, P: Copy + Eq> SingleEffectMachine for Session<A, R, P> {
  type Input = Tagged<A, Document<R, P>>;
  type State = Self;
  type Request = Tagged<A, Event<R, P>>;
  type Effect = Work<P>;

  fn initialize(
    approval: &Self::Input,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Work<P>>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self {
        grant: approval.id,
        phase: Phase::Approved(approval.value),
      },
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, event: Self::Request) -> Result<SingleTransition<Self, Work<P>>, Never> {
    match state.check(event.id) {
      Err(_not_the_owner) => {
        return Ok(SingleTransition {
          state,
          effect: None,
        });
      }
      Ok(()) => {}
    }

    let Ok((phase, effect)) = state.phase.advance(event.value);
    Ok(SingleTransition {
      state: Self {
        grant: state.grant,
        phase,
      },
      effect,
    })
  }
}

impl<A: Copy + Eq, R: Copy + Eq, P: Copy + Eq> Transfer<A, R, P> {
  #[doc = "The trusted owner supplies a fresh, validated grant and the approved receipt."]
  pub fn approve(grant: A, document: Document<R, P>) -> Result<Self, Never> {
    let approval = Tagged {
      id: grant,
      value: document,
    };
    let Ok(initial) = Session::initialize(&approval, None);
    Ok(Self(initial.state))
  }

  fn apply(&mut self, grant: A, event: Event<R, P>) -> Result<Option<Work<P>>, Failure> {
    self.0.check(grant)?;

    match self.0.phase {
      Phase::Delivered => return Err(Failure::Spent),
      Phase::Failed(fault) => return Err(fault),
      Phase::Approved(_) | Phase::Checking(_) | Phase::Confirmed(_) | Phase::Sending(_) => {}
    }

    let Ok(work) = self.0.observe(Tagged {
      id: grant,
      value: event,
    });
    Ok(work)
  }

  pub fn cancel(&mut self, grant: A) -> Result<(), Failure> {
    let _cancelled = self.apply(grant, Event::Cancel)?;
    Ok(())
  }

  pub fn revoke(&mut self, grant: A) -> Result<(), Failure> {
    let _revoked = self.apply(grant, Event::Revoke)?;
    Ok(())
  }

  #[must_use = "reopen the authorized slot and retain the confirmed payload"]
  pub fn confirm<Source: Recovery<R, P>>(
    &mut self,
    grant: A,
  ) -> impl Effect<(), Failure, Source> {
    move |volume: &mut Source| {
      let work = self.apply(grant, Event::Confirm)?;

      match work {
        Some(Work::Reopen) => {}
        None | Some(Work::Echo(_)) => return Err(Failure::Spent),
      }

      let result = reopen().run(volume);
      let _settled = self.apply(grant, Event::Reopened(result))?;

      match self.0.phase {
        Phase::Confirmed(_) => Ok(()),
        Phase::Failed(fault) => Err(fault),
        Phase::Approved(_) | Phase::Checking(_) | Phase::Sending(_) | Phase::Delivered => {
          Err(Failure::Unconfirmed)
        }
      }
    }
  }

  #[must_use = "consume the confirmed approval for one bounded echo"]
  pub fn send_confirmed<Peer: Network<P>>(&mut self, grant: A) -> impl Effect<P, Failure, Peer> {
    move |network: &mut Peer| {
      let work = self.apply(grant, Event::Send)?;
      let payload = match work {
        Some(Work::Echo(payload)) => payload,
        None | Some(Work::Reopen) => return Err(Failure::Unconfirmed),
      };
      let reply = echo(payload).run(network);
      let _settled = self.apply(grant, Event::Echoed(reply))?;

      match self.0.phase {
        Phase::Delivered => Ok(payload),
        Phase::Failed(fault) => Err(fault),
        Phase::Approved(_) | Phase::Checking(_) | Phase::Confirmed(_) | Phase::Sending(_) => {
          Err(Failure::Unconfirmed)
        }
      }
    }
  }

  #[must_use = "confirm against storage and send only the reopened payload"]
  pub fn send<Source: Recovery<R, P>, Peer: Network<P>>(
    &mut self,
    grant: A,
    volume: &mut Source,
  ) -> impl Effect<P, Failure, Peer> {
    move |network: &mut Peer| {
      self.confirm(grant).run(volume)?;
      self.send_confirmed(grant).run(network)
    }
  }
}

#[cfg(kani)]
#[path = "../../proofs/document_transfer.rs"]
mod laws;
#[cfg(test)]
mod tests;
