//! A pausable effect describes work by a value the scheduler knows how to save.
//! One key identifies the work across attempts. The scheduler checks the
//! invocation before delivering a reply to Job and persists the new intent
//! before performing the operation. Only the current attempt may finish a job.
//!
//! A system stop leaves intent intact. A user pause or cancellation is saved
//! before stopping the service, so even a power cut cannot undo it.

use console_core_effect::portable::Effect;
pub use console_core_state_machine::pausable::{
  Activity, Control, Intent, Operation, Request, StartDenied, Task,
};

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum Pausable<Work> {
  Schedule(Work),
  Recover,
  Manage { key: Key, control: Control },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BackgroundJob {}

pub type Key = console_core_universally_unique_identifiers::Uuid<BackgroundJob>;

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

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_state_machine::exploration::{
    Counts, Limits, SingleContract, Verdict, explore,
  };
  use console_core_state_machine::{SingleEffectMachine, SingleTransition};

  #[derive(Debug, PartialEq, Eq)]
  enum Violation {
    StartedBeforeRecovery,
    RestartedRemovedTask,
    IncorrectRecovery,
    FailedCancellation,
  }

  fn recovery_policy(
    event: Option<(&Intent, &Request)>,
    turn: &SingleTransition<Intent, Operation>,
  ) -> Result<(), Violation> {
    match event {
      None => (matches!((turn.state, &turn.effect), (Intent::Ready, None)))
        .then_some(())
        .ok_or(Violation::StartedBeforeRecovery),
      Some((Intent::Removed, _)) => {
        (matches!((turn.state, &turn.effect), (Intent::Removed, None)))
          .then_some(())
          .ok_or(Violation::RestartedRemovedTask)
      }
      Some((before, Request::Recover(activity))) => {
        recovery_policy_for_recover(turn, before, activity)
      }
      Some((_, Request::Manage(Control::Cancel))) => (matches!(
        (turn.state, &turn.effect),
        (Intent::Removed, Some(Operation::Stop))
      ))
      .then_some(())
      .ok_or(Violation::FailedCancellation),
      Some((_, _)) => Ok(()),
    }
  }

  fn recovery_policy_for_recover(
    turn: &SingleTransition<Intent, Operation>,
    before: &Intent,
    activity: &Activity,
  ) -> Result<(), Violation> {
    let expected = match (before, activity) {
      (Intent::Ready | Intent::Retry | Intent::LastAttempt, Activity::Idle) => {
        Some(Operation::Start)
      }
      _ => None,
    };
    ((&turn.state, &turn.effect) == (&(*before), &expected))
      .then_some(())
      .ok_or(Violation::IncorrectRecovery)
  }

  #[test]
  fn recovery_and_cancellation_hold_from_every_reachable_intent() {
    let model = SingleContract::<Task, _> {
      input: &(),
      check: recovery_policy,
    };
    let actions = [
      Request::Recover(Activity::Idle),
      Request::Recover(Activity::Running),
      Request::Manage(Control::Cancel),
      Request::Manage(Control::Pause),
      Request::Manage(Control::Resume),
      Request::Succeeded,
      Request::Interrupted,
      Request::RequiresAttention,
      Request::Failed,
    ];
    let limits = Limits {
      states: 6,
      transitions: 54,
    };
    let Ok(report) = explore(&model, &actions, limits);
    assert_eq!(
      report,
      Verdict::Proved(Counts {
        states: 6,
        transitions: 54
      })
    );
  }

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
