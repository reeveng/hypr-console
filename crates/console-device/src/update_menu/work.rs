use console_core_computer_concepts::Equality;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};

use console_concurrency::{HostWorkers, Workers};
use console_core_internal_programs::InternalProgram;
use console_core_internal_programs::LocalInternalPrograms;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_operating_system::program_lifetime::{ProcessIdentity, forked};
use console_operating_system::program_runtime::commands::finished;
use console_panel_user_interface::frames::{self, Notice};
use console_program_contract::ExitStatus;
use console_program_lifetime::Insistence;

use super::{AVAILABLE_UPDATE, PreviousRelease, UpdateError, previous, rollback_command};

#[derive(Clone)]
pub(super) enum CheckResult {
  NotChecked,
  Current,
  Available(String),
  Failed(String),
}

#[derive(Clone)]
pub(super) enum Check {
  Ready { attempt: u64, result: CheckResult },
  Checking(u64),
}

#[derive(Clone)]
pub(super) enum Rollback {
  Checking,
  Available(PreviousRelease),
  Resume(String),
  Absent,
  Pending,
  Unavailable,
}

#[derive(Clone)]
pub(super) struct View {
  pub check: Check,
  pub rollback: Rollback,
}

enum Request {
  Check(u64),
  Checked(u64, CheckResult),
  Previous(Rollback),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
  ReadPrevious,
  Check(u64),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::ReadPrevious => &[Service::Process],
      Self::Check(_) => &[Service::Process, Service::Network, Service::FileSystem],
    })
  }
}

struct Menu;

#[doc = "Owner = the update menu owns its current check attempt"]
#[doc = "Lifetime = 1 turn per menu request"]
#[doc = "Cost = 1 update check at a time"]
#[doc = "Failure = show the check failure for the current attempt"]
#[doc = "Recovery = allow another check after settlement"]
#[doc = "Late events = accept only the attempt currently being checked"]
#[doc = "Authorize Initialize by menu owner -> ReadPrevious"]
#[doc = "Authorize Check by menu user -> Check"]
#[doc = "Authorize Checked by check worker -> none"]
#[doc = "Authorize Previous by release reader -> none"]
impl SingleEffectMachine for Menu {
  type Input = ();
  type State = View;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<View>,
  ) -> Result<SingleTransition<View, Effect>, Never> {
    Ok(SingleTransition {
      state: View {
        check: Check::Ready {
          attempt: 0,
          result: CheckResult::NotChecked,
        },
        rollback: Rollback::Checking,
      },
      effect: Some(Effect::ReadPrevious),
    })
  }

  fn handle(state: View, request: Request) -> Result<SingleTransition<View, Effect>, Never> {
    let mut next = state;
    let effect = match request {
      Request::Check(seen) => {
        let Ok(selected) = Self::handle_seen(&mut next, seen);
        selected
      }
      Request::Checked(finished, result) => {
        let Ok(()) = next.check.complete(finished, result);
        None
      }
      Request::Previous(status) => {
        next.rollback = status;

        None
      }
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

impl Check {
  fn complete(&mut self, attempt: u64, result: CheckResult) -> Result<(), Never> {
    match self {
      Self::Checking(pending) => match Equality::from(*pending == attempt) {
        Equality::Equal => *self = Self::Ready { attempt, result },
        Equality::Unequal => {}
      },
      Self::Ready { .. } => {}
    }

    Ok(())
  }
}

impl Menu {
  fn handle_seen(next: &mut View, seen: u64) -> Result<Option<Effect>, Never> {
    Ok(match next.check {
      Check::Ready { attempt, .. } => {
        match (Equality::from(attempt == seen), attempt.checked_add(1)) {
          (Equality::Equal, Some(started)) => {
            next.check = Check::Checking(started);

            Some(Effect::Check(started))
          }
          (Equality::Unequal, _) | (Equality::Equal, None) => None,
        }
      }
      Check::Checking(_) => None,
    })
  }
}

struct Driver {
  state: View,
  initial: Option<Effect>,
  presses: Receiver<u64>,
  children: Vec<ProcessIdentity>,
}

impl Driver {
  fn request(&mut self, request: Request) -> Result<Option<Effect>, Never> {
    let Ok(next) = Menu::handle(self.state.clone(), request);
    self.state = next.state;

    Ok(next.effect)
  }

  fn check_requested(&mut self) -> Result<Option<Effect>, Never> {
    match self.presses.try_recv() {
      Ok(attempt) => self.request(Request::Check(attempt)),
      Err(TryRecvError::Empty | TryRecvError::Disconnected) => Ok(None),
    }
  }
}

#[derive(Clone)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "successive panel row readers and the two independent effects exchange small snapshots under this lock; the drawing thread only sends presses through the bounded channel"
  )
)]
pub(super) struct Work {
  driver: Arc<Mutex<Option<Driver>>>,
}

impl Work {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "row readers and effect workers need the same update menu state until their individual work ends"
    )
  )]
  pub(super) fn new() -> Result<(Self, SyncSender<u64>, View), Never> {
    let Ok(initial) = Menu::initialize(&(), None);
    let (checking, presses) = sync_channel(1);
    let first = initial.state.clone();
    let work = Self {
      driver: Arc::new(Mutex::new(Some(Driver {
        state: initial.state,
        initial: initial.effect,
        presses,
        children: Vec::new(),
      }))),
    };

    Ok((work, checking, first))
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "only short state transitions hold this lock; row reads and process workers do their external work after releasing it"
    )
  )]
  fn driver(&self) -> Result<MutexGuard<'_, Option<Driver>>, Never> {
    Ok(match self.driver.lock() {
      Ok(driver) => driver,
      Err(fault) => {
        console_core_logging::warn!("Console Updates: could not read update work: {fault}");
        let mut recovered = console_core_synchronization::nonpoison::unpoison(Err(fault));
        *recovered = None;

        recovered
      }
    })
  }

  pub(super) fn view(&self) -> Result<Option<View>, Never> {
    let (snapshot, initial, requested) = {
      let Ok(mut held) = self.driver();
      let driver = match held.as_mut() {
        Some(working) => working,
        None => return Ok(None),
      };
      let Ok(requested) = driver.check_requested();

      (driver.state.clone(), driver.initial.take(), requested)
    };
    let Ok(()) = self.start(initial);
    let Ok(()) = self.start(requested);

    Ok(Some(snapshot))
  }

  fn start(&self, pending: Option<Effect>) -> Result<(), Never> {
    let effect = match pending {
      Some(effect) => effect,
      None => return Ok(()),
    };
    let work = self.clone();
    let started = HostWorkers::run(move |workers: &mut HostWorkers| {
      workers.start("console-update-check".to_owned(), move || {
        let Ok(reply) = work.perform(effect);
        let Ok(()) = work.report(reply);
      })
    });

    match started {
      Ok(worker) => {
        drop(worker);
        Ok(())
      }
      Err(fault) => {
        let message = format!("Could not start an update worker: {fault}");
        console_core_logging::warn!("Console Updates: {message}");

        self.start_for_fault(effect, message)
      }
    }
  }

  fn start_for_fault(&self, effect: Effect, message: String) -> Result<(), Never> {
    self.report(match effect {
      Effect::ReadPrevious => Request::Previous(Rollback::Unavailable),
      Effect::Check(attempt) => Request::Checked(attempt, CheckResult::Failed(message)),
    })
  }

  fn report(&self, reply: Request) -> Result<(), Never> {
    {
      let Ok(mut held) = self.driver();

      match held.as_mut() {
        Some(driver) => {
          let Ok(_no_new_work) = driver.request(reply);
        }
        None => return Ok(()),
      }
    }

    frames::tell(Notice::Rows)
  }

  pub(super) fn close(&self) -> Result<(), Never> {
    let open = {
      let Ok(mut held) = self.driver();

      held.take()
    };

    match open {
      Some(driver) => {
        for child in driver.children {
          let Ok(_ended_or_signaled) =
            console_operating_system::program_lifetime::LocalSignals::run(
              child.interrupt(Insistence::Insist),
            );
        }
      }
      None => {}
    }

    Ok(())
  }

  fn perform(&self, effect: Effect) -> Result<Request, Never> {
    Ok(match effect {
      Effect::ReadPrevious => {
        let Ok(mut command) = rollback_command();
        let status = self.capture(&mut command).and_then(|said| previous(&said));
        Request::Previous(match status {
          Ok(found) => found,
          Err(fault) => {
            console_core_logging::warn!(
              "Console Updates: could not check the previous release: {fault}"
            );
            Rollback::Unavailable
          }
        })
      }
      Effect::Check(attempt) => {
        let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Update.command());
        command.arg(AVAILABLE_UPDATE);
        let Ok(result) = Self::check_result(self.capture(&mut command));
        Request::Checked(attempt, result)
      }
    })
  }

  fn check_result(reply: Result<String, UpdateError>) -> Result<CheckResult, Never> {
    Ok(match reply {
      Ok(tag) => match tag.as_str() {
        "" => CheckResult::Current,
        _tag => CheckResult::Available(tag),
      },
      Err(fault) => CheckResult::Failed(fault.to_string()),
    })
  }

  fn children(&self, update: impl FnOnce(&mut Vec<ProcessIdentity>)) -> Result<(), UpdateError> {
    let Ok(mut held) = self.driver();
    let driver = held.as_mut().ok_or("the updates panel closed")?;
    update(&mut driver.children);
    Ok(())
  }

  fn capture(&self, command: &mut Command) -> Result<String, UpdateError> {
    let process = console_operating_system::Effect::run(
      forked(),
      command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped()),
    )?;
    let Ok(identity) = process.identity();

    self.children(|children| children.push(identity))?;
    let completed = finished(process, None);
    self.children(|children| children.retain(|child| *child != identity))?;
    let reply = completed?;

    Self::output(command, reply.status, (&reply.output, &reply.error_output))
  }

  fn output(
    command: &Command,
    status: ExitStatus,
    (output, error_output): (&str, &str),
  ) -> Result<String, UpdateError> {
    match status {
      ExitStatus::Success => Ok(output.trim().to_owned()),
      ExitStatus::Failure(_) | ExitStatus::Interrupt => match error_output.trim() {
        "" => Err(UpdateError::from(format!(
          "{command:?} ended before returning its result"
        ))),
        detail => Err(UpdateError::from(detail)),
      },
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn check_ids_are_never_reused_after_exhaustion() {
    let Ok(mut view) = Menu::initialize(&(), None);
    view.state.check = Check::Ready {
      attempt: u64::MAX,
      result: CheckResult::NotChecked,
    };

    let Ok(turn) = Menu::handle(view.state, Request::Check(u64::MAX));
    assert_eq!(turn.effect, None);
    assert!(matches!(
      turn.state.check,
      Check::Ready {
        attempt: u64::MAX,
        ..
      }
    ));
  }

  #[test]
  fn checking_for_updates_can_finish_before_the_previous_release_lookup() {
    let Ok(opened) = Menu::initialize(&(), None);
    assert_eq!(opened.effect, Some(Effect::ReadPrevious));
    assert!(matches!(opened.state.rollback, Rollback::Checking));

    let Ok(checking) = Menu::handle(opened.state, Request::Check(0));
    assert_eq!(checking.effect, Some(Effect::Check(1)));
    assert!(matches!(checking.state.check, Check::Checking(1)));

    let Ok(checked) = Menu::handle(
      checking.state,
      Request::Checked(1, CheckResult::Available("console-v1.2.3".to_owned())),
    );
    assert!(matches!(checked.state.rollback, Rollback::Checking));

    let Ok(loaded) = Menu::handle(checked.state, Request::Previous(Rollback::Absent));
    assert!(matches!(loaded.state.rollback, Rollback::Absent));
    assert!(matches!(
      loaded.state.check,
      Check::Ready { attempt: 1, result: CheckResult::Available(tag) } if tag == "console-v1.2.3"
    ));
  }

  #[test]
  fn duplicate_presses_and_old_replies_cannot_replace_the_current_check() {
    let Ok(opened) = Menu::initialize(&(), None);
    let Ok(checking) = Menu::handle(opened.state, Request::Check(0));
    let Ok(duplicate) = Menu::handle(checking.state, Request::Check(0));
    assert_eq!(duplicate.effect, None);

    let reason = "Could not resolve api.github.com.";
    let Ok(failed) = Menu::handle(
      duplicate.state,
      Request::Checked(1, CheckResult::Failed(reason.to_owned())),
    );
    let Ok(stale_press) = Menu::handle(failed.state, Request::Check(0));
    assert_eq!(stale_press.effect, None);
    assert!(matches!(
      &stale_press.state.check,
      Check::Ready { attempt: 1, result: CheckResult::Failed(fault) } if fault == reason
    ));

    let Ok(retried) = Menu::handle(stale_press.state, Request::Check(1));
    assert_eq!(retried.effect, Some(Effect::Check(2)));
    let Ok(stale_reply) = Menu::handle(retried.state, Request::Checked(1, CheckResult::Current));
    assert!(matches!(stale_reply.state.check, Check::Checking(2)));

    let Ok(checked) = Menu::handle(stale_reply.state, Request::Checked(2, CheckResult::Current));
    assert!(matches!(
      checked.state.check,
      Check::Ready {
        attempt: 2,
        result: CheckResult::Current
      }
    ));
  }
}
