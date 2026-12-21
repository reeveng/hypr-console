//! A pausable effect describes work by a value the scheduler knows how to save.
//! One key identifies the work across attempts. The scheduler checks the
//! invocation before delivering a reply to Job and persists the new intent
//! before performing the operation. Only the current attempt may finish a job.
//!
//! A system stop leaves intent intact. A user pause or cancellation is saved
//! before stopping the service, so even a power cut cannot undo it.

use crate::portable::Effect;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum Pausable<Work> {
  Schedule(Work),
  Recover,
  Manage { key: Key, control: Control },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
  Pause,
  Resume,
  Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  Idle,
  Running,
}

pub trait Scheduler<Work> {
  type Error;

  fn recover(&mut self) -> Result<(), Self::Error>;

  fn schedule(&mut self, work: &Work) -> Result<(), Self::Error>;

  fn manage(&mut self, key: Key, control: Control) -> Result<(), Self::Error>;
}

impl<Work, Host: Scheduler<Work>> Effect<(), Host::Error, Host> for &Pausable<Work> {
  fn run(self, host: &mut Host) -> Result<(), Host::Error> {
    match self {
      Pausable::Recover => host.recover(),
      Pausable::Schedule(work) => host.schedule(work),
      Pausable::Manage { key, control } => host.manage(*key, *control),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Intent {
  Ready,
  Retry,
  LastAttempt,
  Paused,
  Failed,
  Removed,
}

pub enum Request {
  Recover(Activity),
  Manage(Control),
  Succeeded,
  Interrupted,
  RequiresAttention,
  Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Operation {
  Start,
  Stop,
}

impl EffectDependencies for Operation {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem, Service::Process])
  }
}

pub struct Task;

type Turn = SingleTransition<Intent, Operation>;

impl SingleEffectMachine for Task {
  type Input = ();
  type State = Intent;
  type Request = Request;
  type Effect = Operation;

  fn initialize((): &(), previous: Option<Intent>) -> Result<Turn, Never> {
    Ok(Turn {
      state: match previous {
        Some(intent) => intent,
        None => Intent::Ready,
      },
      effect: None,
    })
  }

  fn handle(state: Intent, request: Request) -> Result<Turn, Never> {
    use Intent::{Failed, LastAttempt, Paused, Ready, Removed, Retry};

    let (next, effect) = match (state, request) {
      (Removed, _) | (_, Request::Succeeded) => (Removed, None),
      (_, Request::Manage(Control::Cancel)) => (Removed, Some(Operation::Stop)),
      (Ready | Retry | LastAttempt, Request::Manage(Control::Pause)) => {
        (Paused, Some(Operation::Stop))
      }
      (Paused | Failed | Retry | LastAttempt, Request::Manage(Control::Resume)) => {
        (Ready, Some(Operation::Start))
      }
      (Ready | Retry | LastAttempt, Request::Recover(Activity::Idle)) => {
        (state, Some(Operation::Start))
      }
      (Ready | Retry | LastAttempt, Request::RequiresAttention) => (Failed, None),
      (Paused | Failed, Request::RequiresAttention) => (state, None),
      (Ready, Request::Failed) => (Retry, None),
      (Retry, Request::Failed) => (LastAttempt, None),
      (LastAttempt, Request::Failed) => (Failed, None),
      (
        Paused | Failed,
        Request::Failed | Request::Manage(Control::Pause) | Request::Recover(_),
      )
      | (Ready, Request::Manage(Control::Resume))
      | (Ready | Retry | LastAttempt, Request::Recover(Activity::Running))
      | (_, Request::Interrupted) => (state, None),
    };

    Ok(Turn {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn repeated_failure_waits_for_explicit_retry_and_success_retires_the_job() {
    let Ok(one) = Task::handle(Intent::Ready, Request::Failed);
    let Ok(two) = Task::handle(one.state, Request::Failed);
    let Ok(three) = Task::handle(two.state, Request::Failed);
    let Ok(login) = Task::handle(three.state, Request::Recover(Activity::Idle));
    assert_eq!(login.state, Intent::Failed);
    assert_eq!(login.effect, None);
    let Ok(retry) = Task::handle(login.state, Request::Manage(Control::Resume));
    assert_eq!(retry.effect, Some(Operation::Start));
    let Ok(done) = Task::handle(retry.state, Request::Succeeded);
    let Ok(next) = Task::handle(done.state, Request::Recover(Activity::Idle));
    assert_eq!(next.state, Intent::Removed);
    assert_eq!(next.effect, None);
  }

  #[test]
  fn recovery_respects_user_intent_and_never_duplicates_a_live_attempt() {
    let Ok(killed) = Task::handle(Intent::Ready, Request::Interrupted);
    let Ok(reboot) = Task::handle(killed.state, Request::Recover(Activity::Idle));
    assert_eq!(reboot.effect, Some(Operation::Start));
    let Ok(wake) = Task::handle(reboot.state, Request::Recover(Activity::Running));
    assert_eq!(wake.effect, None);
    let Ok(paused) = Task::handle(wake.state, Request::Manage(Control::Pause));
    assert_eq!(paused.effect, Some(Operation::Stop));
    let Ok(stopped) = Task::handle(paused.state, Request::Interrupted);
    let Ok(login) = Task::handle(stopped.state, Request::Recover(Activity::Idle));
    assert_eq!(login.state, Intent::Paused);
    assert_eq!(login.effect, None);
    let Ok(resumed) = Task::handle(login.state, Request::Manage(Control::Resume));
    assert_eq!(resumed.effect, Some(Operation::Start));
    let Ok(cancelled) = Task::handle(resumed.state, Request::Manage(Control::Cancel));
    let Ok(late) = Task::handle(cancelled.state, Request::Failed);
    assert_eq!(late.state, Intent::Removed);
    assert_eq!(late.effect, None);
  }
}
