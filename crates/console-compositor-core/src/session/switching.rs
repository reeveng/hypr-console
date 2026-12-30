//! One switch request runs to completion before another starts. The session
//! must first confirm that no lock is pending. A compositor that supports a
//! guarded stop decides at the moment it acts. A query-only provider must
//! explicitly report that the session is unlocked.
//!
//! The provider chooses the endpoint type. The machine passes that endpoint
//! back unchanged for the stop. Only the provider opens a connection.

use super::{GuardedStop, Protection};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use core::marker::PhantomData;

pub struct SwitchRequest<Endpoint>(PhantomData<Endpoint>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Strategy {
  QueryProtection,
  GuardedStop,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Switching {
  CheckingSession(Strategy),
  CheckingProtection,
  FindingControl,
  Stopping,
  Granted,
  Declined,
}

pub enum Reply<Endpoint> {
  SessionReady,
  SessionBlocked,
  Protection(Protection),
  Control(Option<Endpoint>),
  Stopped(GuardedStop),
  Failed,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Check<Endpoint> {
  SessionLock,
  Protection,
  Control,
  StopWhenUnlocked(Endpoint),
}

impl<Endpoint> EffectDependencies for Check<Endpoint> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::SessionLock | Self::Control => &[Service::Session],
      Self::Protection | Self::StopWhenUnlocked(_) => &[Service::Compositor],
    })
  }
}

type Turn<Endpoint> = SingleTransition<Switching, Check<Endpoint>>;

#[doc = "Owner = session switch coordinator"]
#[doc = "Lifetime = 1 switch attempt"]
#[doc = "Cost = 1 protection or control operation per reply"]
#[doc = "Failure = Decline the switch on failure"]
#[doc = "Recovery = Restart with a session lock check"]
#[doc = "Late events = Terminal decisions ignore further replies"]
#[doc = "Authorize Initialize by session host -> SessionLock"]
#[doc = "Authorize Control by endpoint provider -> StopWhenUnlocked"]
#[doc = "Authorize Failed by driver -> none"]
#[doc = "Authorize Protection by compositor -> none"]
#[doc = "Authorize SessionBlocked by session guard -> none"]
#[doc = "Authorize SessionReady by session guard -> Protection, Control"]
#[doc = "Authorize Stopped by compositor -> none"]
impl<Endpoint> SingleEffectMachine for SwitchRequest<Endpoint> {
  type Input = Strategy;
  type State = Switching;
  type Request = Reply<Endpoint>;
  type Effect = Check<Endpoint>;

  fn initialize(strategy: &Strategy, _: Option<Switching>) -> Result<Turn<Endpoint>, Never> {
    Switching::CheckingSession(*strategy).request(Check::SessionLock)
  }

  fn handle(current: Switching, reply: Reply<Endpoint>) -> Result<Turn<Endpoint>, Never> {
    match current {
      Switching::CheckingSession(strategy) => strategy.after_session(reply),
      Switching::CheckingProtection => current.protection(reply),
      Switching::FindingControl => current.control(reply),
      Switching::Stopping => current.stop(reply),
      Switching::Granted | Switching::Declined => current.silent(),
    }
  }
}

impl Strategy {
  fn after_session<E>(self, reply: Reply<E>) -> Result<Turn<E>, Never> {
    match reply {
      Reply::SessionReady => match self {
        Self::QueryProtection => Switching::CheckingProtection.request(Check::Protection),
        Self::GuardedStop => Switching::FindingControl.request(Check::Control),
      },
      Reply::SessionBlocked | Reply::Failed => Switching::Declined.silent(),
      Reply::Protection(_) | Reply::Control(_) | Reply::Stopped(_) => {
        Switching::CheckingSession(self).silent()
      }
    }
  }
}

impl Switching {
  fn protection<E>(self, reply: Reply<E>) -> Result<Turn<E>, Never> {
    match reply {
      Reply::Protection(Protection::Unlocked) => Self::Granted.silent(),
      Reply::Protection(Protection::Securing | Protection::Locked) | Reply::Failed => {
        Self::Declined.silent()
      }
      Reply::SessionReady | Reply::SessionBlocked | Reply::Control(_) | Reply::Stopped(_) => {
        self.silent()
      }
    }
  }

  fn control<E>(self, reply: Reply<E>) -> Result<Turn<E>, Never> {
    match reply {
      Reply::Control(Some(at)) => Self::Stopping.request(Check::StopWhenUnlocked(at)),
      Reply::Control(None) | Reply::Failed => Self::Declined.silent(),
      Reply::SessionReady | Reply::SessionBlocked | Reply::Protection(_) | Reply::Stopped(_) => {
        self.silent()
      }
    }
  }

  fn stop<E>(self, reply: Reply<E>) -> Result<Turn<E>, Never> {
    match reply {
      Reply::Stopped(GuardedStop::Accepted) => Self::Granted.silent(),
      Reply::Stopped(GuardedStop::RefusedWhileSecuring | GuardedStop::RefusedWhileLocked)
      | Reply::Failed => Self::Declined.silent(),
      Reply::SessionReady | Reply::SessionBlocked | Reply::Protection(_) | Reply::Control(_) => {
        self.silent()
      }
    }
  }

  fn request<E>(self, work: Check<E>) -> Result<Turn<E>, Never> {
    Ok(SingleTransition {
      state: self,
      effect: Some(work),
    })
  }

  fn silent<E>(self) -> Result<Turn<E>, Never> {
    Ok(SingleTransition {
      state: self,
      effect: None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use Switching::*;
  use console_core_iteration::Reject;

  type Request = SwitchRequest<u32>;

  #[doc = "Each row lists all transitions that change state. Every other starting"]
  #[doc = "state must be silent, including both terminal states."]
  fn row(
    reply: impl Fn() -> Reply<u32>,
    changes: &[(Switching, Switching, Option<Check<u32>>)],
  ) -> Result<(), Never> {
    for before in [
      CheckingSession(Strategy::QueryProtection),
      CheckingSession(Strategy::GuardedStop),
      CheckingProtection,
      FindingControl,
      Stopping,
      Granted,
      Declined,
    ] {
      let Ok(turn) = Request::handle(before, reply());
      let mut matches = changes.iter().reject(|(from, ..)| *from != before);
      let expected = match matches.next() {
        Some((_, after, effect)) => (*after, effect.as_ref()),
        None => (before, None),
      };

      assert!(matches.next().is_none());
      assert_eq!((turn.state, turn.effect.as_ref()), expected, "{before:?}");
    }

    Ok(())
  }

  #[test]
  fn every_reply_requires_its_own_pending_check() {
    let query = CheckingSession(Strategy::QueryProtection);
    let guarded = CheckingSession(Strategy::GuardedStop);

    for strategy in [Strategy::QueryProtection, Strategy::GuardedStop] {
      let Ok(turn) = Request::initialize(&strategy, None);
      assert_eq!(turn.state, CheckingSession(strategy));
      assert_eq!(turn.effect, Some(Check::SessionLock));
    }

    let Ok(()) = row(
      || Reply::SessionReady,
      &[
        (query, CheckingProtection, Some(Check::Protection)),
        (guarded, FindingControl, Some(Check::Control)),
      ],
    );
    let Ok(()) = row(
      || Reply::SessionBlocked,
      &[(query, Declined, None), (guarded, Declined, None)],
    );
    let Ok(()) = row(
      || Reply::Protection(Protection::Unlocked),
      &[(CheckingProtection, Granted, None)],
    );

    for protected in [Protection::Securing, Protection::Locked] {
      let Ok(()) = row(
        || Reply::Protection(protected),
        &[(CheckingProtection, Declined, None)],
      );
    }

    let Ok(()) = row(|| Reply::Control(None), &[(FindingControl, Declined, None)]);
    let Ok(()) = row(
      || Reply::Control(Some(42)),
      &[(FindingControl, Stopping, Some(Check::StopWhenUnlocked(42)))],
    );
    let Ok(()) = row(
      || Reply::Stopped(GuardedStop::Accepted),
      &[(Stopping, Granted, None)],
    );

    for refusal in [
      GuardedStop::RefusedWhileSecuring,
      GuardedStop::RefusedWhileLocked,
    ] {
      let Ok(()) = row(|| Reply::Stopped(refusal), &[(Stopping, Declined, None)]);
    }

    let Ok(()) = row(
      || Reply::Failed,
      &[
        (query, Declined, None),
        (guarded, Declined, None),
        (CheckingProtection, Declined, None),
        (FindingControl, Declined, None),
        (Stopping, Declined, None),
      ],
    );
  }
}
