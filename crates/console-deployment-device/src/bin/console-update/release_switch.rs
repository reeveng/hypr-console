//! Activating a release can fail before or after the live checkout changes.
//! Once restoration is recorded, another invocation starts with restoration.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use super::UpdateError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
  Apply,
  Restore,
}

pub(super) enum State {
  Activating,
  Verifying(Verification),
  CheckingFailure(UpdateError),
  RecordingRestore(UpdateError),
  Restoring(Option<UpdateError>),
  Finalizing(Option<UpdateError>),
  Finished(Result<(), UpdateError>),
}

pub(super) enum Verification {
  Activation,
  Restoration(Option<UpdateError>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Finalize {
  Activated,
  Restored,
  FailedActivation,
}

pub(super) enum LiveRevision {
  Requested,
  FirstRelease,
  Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SwitchEffect {
  Activate,
  Verify,
  ReadLiveRevision,
  RecordRestore,
  Restore,
  Finalize(Finalize),
}

impl EffectDependencies for SwitchEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Activate | Self::ReadLiveRevision | Self::Restore | Self::Finalize(_) => {
        &[Service::Process, Service::FileSystem]
      }
      Self::Verify => &[Service::Process],
      Self::RecordRestore => &[Service::Process, Service::Console, Service::FileSystem],
    })
  }
}

pub(super) enum Report {
  Activated(Result<(), UpdateError>),
  Verified(Result<(), UpdateError>),
  Observed(LiveRevision),
  RestoreRecorded,
  Restored,
  Finalized,
  Failed(UpdateError),
}

pub(super) struct ReleaseSwitch;

#[doc = "Owner = the release switch owns activation and rollback"]
#[doc = "Lifetime = 1 turn per switch report"]
#[doc = "Cost = 1 switch operation per turn"]
#[doc = "Failure = inspect the live revision before restoring a failed activation"]
#[doc = "Recovery = verify the restored release before finalizing"]
#[doc = "Late events = match reports to the current switch phase"]
#[doc = "Authorize Initialize by authorized updater -> Activate, Restore"]
#[doc = "Authorize Activated by activation driver -> Verify, ReadLiveRevision"]
#[doc = "Authorize Failed by switch driver -> none"]
#[doc = "Authorize Finalized by release recorder -> none"]
#[doc = "Authorize Observed by live revision reader -> RecordRestore, Finalize"]
#[doc = "Authorize RestoreRecorded by rollback journal -> Restore"]
#[doc = "Authorize Restored by rollback driver -> Verify"]
#[doc = "Authorize Verified by release verifier -> Finalize, ReadLiveRevision"]
impl SingleEffectMachine for ReleaseSwitch {
  type Input = Direction;
  type State = State;
  type Request = Report;
  type Effect = SwitchEffect;

  fn initialize(
    direction: &Direction,
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, SwitchEffect>, Never> {
    let (next, effect) = match direction {
      Direction::Apply => (State::Activating, SwitchEffect::Activate),
      Direction::Restore => (State::Restoring(None), SwitchEffect::Restore),
    };
    Ok(SingleTransition {
      state: next,
      effect: Some(effect),
    })
  }

  fn handle(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, SwitchEffect>, Never> {
    match (state, report) {
      (State::Finished(result), _) => {
        let (next, effect) = (State::Finished(result), None);
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (_, Report::Failed(fault)) => {
        let (next, effect) = (State::Finished(Err(fault)), None);
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Activating, Report::Activated(Ok(()))) => {
        let (next, effect) = (
          State::Verifying(Verification::Activation),
          Some(SwitchEffect::Verify),
        );
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Verifying(Verification::Activation), Report::Verified(Ok(()))) => {
        let (next, effect) = (
          State::Finalizing(None),
          Some(SwitchEffect::Finalize(Finalize::Activated)),
        );
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued(split_rest.0, split_rest.1),
    }
  }
}

impl ReleaseSwitch {
  fn handle_continued(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, SwitchEffect>, Never> {
    match (state, report) {
      (State::Activating, Report::Activated(Err(fault)))
      | (State::Verifying(Verification::Activation), Report::Verified(Err(fault))) => {
        let (next, effect) = (
          State::CheckingFailure(fault),
          Some(SwitchEffect::ReadLiveRevision),
        );
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::CheckingFailure(fault), Report::Observed(LiveRevision::Requested)) => {
        let (next, effect) = (
          State::RecordingRestore(fault),
          Some(SwitchEffect::RecordRestore),
        );
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::CheckingFailure(fault), Report::Observed(LiveRevision::Other)) => {
        let (next, effect) = (
          State::Finalizing(Some(fault)),
          Some(SwitchEffect::Finalize(Finalize::FailedActivation)),
        );
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::CheckingFailure(fault), Report::Observed(LiveRevision::FirstRelease)) => {
        let (next, effect) = {
          let detail = format!("{fault}. Run sudo console-update to resume the first release.");
          (State::Finished(Err(UpdateError::from(detail))), None)
        };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued_2(split_rest.0, split_rest.1),
    }
  }

  fn handle_continued_2(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, SwitchEffect>, Never> {
    match (state, report) {
      (State::RecordingRestore(fault), Report::RestoreRecorded) => {
        let (next, effect) = { (State::Restoring(Some(fault)), Some(SwitchEffect::Restore)) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Restoring(original), Report::Restored) => {
        let (next, effect) = (
          State::Verifying(Verification::Restoration(original)),
          Some(SwitchEffect::Verify),
        );
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Verifying(Verification::Restoration(_)), Report::Verified(Err(fault))) => {
        let (next, effect) = { (State::Finished(Err(fault)), None) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Verifying(Verification::Restoration(original)), Report::Verified(Ok(()))) => {
        let (next, effect) = {
          let finalize = original
            .as_ref()
            .map_or(Finalize::Restored, |_| Finalize::FailedActivation);

          (
            State::Finalizing(original),
            Some(SwitchEffect::Finalize(finalize)),
          )
        };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued_3(split_rest.0, split_rest.1),
    }
  }

  fn handle_continued_3(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, SwitchEffect>, Never> {
    match (state, report) {
      (State::Finalizing(original), Report::Finalized) => {
        let (next, effect) = {
          let result = match original {
            Some(fault) => Err(fault),
            None => Ok(()),
          };
          (State::Finished(result), None)
        };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued_4(split_rest.0, split_rest.1),
    }
  }

  fn handle_continued_4(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, SwitchEffect>, Never> {
    match (state, report) {
      (unchanged, _) => {
        let (next, effect) = (unchanged, None);
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{PENDING, Switch, slot_path, switch_effect};

  #[test]
  fn reading_the_live_revision_needs_checkout_metadata_and_git() {
    let Ok(services) = SwitchEffect::ReadLiveRevision.services();
    assert_eq!(services, [Service::Process, Service::FileSystem]);
    let Ok(health) = SwitchEffect::Verify.services();
    assert_eq!(health, [Service::Process]);
  }

  #[test]
  fn a_failed_activation_records_restoration_before_restoring() {
    let Ok(first) = ReleaseSwitch::initialize(&Direction::Apply, None);
    assert_eq!(first.effect, Some(SwitchEffect::Activate));

    let Ok(verify) = ReleaseSwitch::handle(first.state, Report::Activated(Ok(())));
    assert_eq!(verify.effect, Some(SwitchEffect::Verify));
    let failure = UpdateError::from("health failed");
    let Ok(check) = ReleaseSwitch::handle(verify.state, Report::Verified(Err(failure)));
    assert_eq!(check.effect, Some(SwitchEffect::ReadLiveRevision));

    let Ok(record) =
      ReleaseSwitch::handle(check.state, Report::Observed(LiveRevision::Requested));
    assert_eq!(record.effect, Some(SwitchEffect::RecordRestore));

    let Ok(restore) = ReleaseSwitch::handle(record.state, Report::RestoreRecorded);
    assert_eq!(restore.effect, Some(SwitchEffect::Restore));

    let Ok(verify_restore) = ReleaseSwitch::handle(restore.state, Report::Restored);
    assert_eq!(verify_restore.effect, Some(SwitchEffect::Verify));
    let Ok(cleanup) = ReleaseSwitch::handle(verify_restore.state, Report::Verified(Ok(())));
    assert_eq!(
      cleanup.effect,
      Some(SwitchEffect::Finalize(Finalize::FailedActivation))
    );

    let Ok(done) = ReleaseSwitch::handle(cleanup.state, Report::Finalized);
    assert!(
      matches!(done.state, State::Finished(Err(fault)) if fault.to_string() == "health failed")
    );
  }

  #[test]
  fn resuming_a_recorded_restore_does_not_try_activation_again() -> Result<(), UpdateError> {
    let releases = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("console-update-restore"),
    )?;
    let mut change = Switch {
      slot: "release-1-2".to_string(),
      before: Some("a".repeat(40)),
      after: "b".repeat(40),
      direction: Direction::Apply,
    };
    let report = prepare_report(&releases, &mut change)?;
    assert!(matches!(report, Report::RestoreRecorded));

    let raw = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(releases.join(PENDING)),
    )?;
    let pending = Switch::read(&raw)?;
    let Ok(first) = ReleaseSwitch::initialize(&pending.direction, None);
    assert_eq!(first.effect, Some(SwitchEffect::Restore));

    let Ok(verify) = ReleaseSwitch::handle(first.state, Report::Restored);
    assert_eq!(verify.effect, Some(SwitchEffect::Verify));
    let Ok(cleanup) = ReleaseSwitch::handle(verify.state, Report::Verified(Ok(())));
    assert_eq!(
      cleanup.effect,
      Some(SwitchEffect::Finalize(Finalize::Restored))
    );

    let Ok(done) = ReleaseSwitch::handle(cleanup.state, Report::Finalized);
    assert!(matches!(done.state, State::Finished(Ok(()))));

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(releases),
    )?;

    Ok(())
  }

  #[cfg(test)]
  fn prepare_report(
    releases: &std::path::PathBuf,
    change: &mut Switch,
  ) -> Result<Report, UpdateError> {
    change.record(releases)?;
    let other = slot_path(releases, &change.slot)?;
    let report = switch_effect(
      &releases.join("live"),
      releases,
      &other,
      change,
      SwitchEffect::RecordRestore,
    )?;
    Ok(report)
  }

  #[test]
  fn a_failure_before_activation_only_cleans_up() {
    let Ok(first) = ReleaseSwitch::initialize(&Direction::Apply, None);
    let failure = UpdateError::from("engine failed");
    let Ok(check) = ReleaseSwitch::handle(first.state, Report::Activated(Err(failure)));
    let Ok(cleanup) = ReleaseSwitch::handle(check.state, Report::Observed(LiveRevision::Other));

    assert_eq!(
      cleanup.effect,
      Some(SwitchEffect::Finalize(Finalize::FailedActivation))
    );
  }

  #[test]
  fn a_failed_first_release_after_activation_stays_pending_for_a_retry() {
    let Ok(first) = ReleaseSwitch::initialize(&Direction::Apply, None);
    let Ok(verify) = ReleaseSwitch::handle(first.state, Report::Activated(Ok(())));
    let Ok(check) = ReleaseSwitch::handle(
      verify.state,
      Report::Verified(Err(UpdateError::from("health failed"))),
    );
    assert_eq!(check.effect, Some(SwitchEffect::ReadLiveRevision));

    let Ok(retry) =
      ReleaseSwitch::handle(check.state, Report::Observed(LiveRevision::FirstRelease));
    assert!(retry.effect.is_none());
    assert!(
      matches!(retry.state, State::Finished(Err(fault)) if fault.to_string().contains("resume the first release"))
    );
  }

  #[test]
  fn an_unhealthy_restore_leaves_the_pending_record_in_place() {
    let Ok(first) = ReleaseSwitch::initialize(&Direction::Restore, None);
    let Ok(verify) = ReleaseSwitch::handle(first.state, Report::Restored);
    let failure = UpdateError::from("restore failed");
    let Ok(failed) = ReleaseSwitch::handle(verify.state, Report::Verified(Err(failure)));

    assert!(failed.effect.is_none());
    assert!(
      matches!(failed.state, State::Finished(Err(fault)) if fault.to_string() == "restore failed")
    );
  }
}
