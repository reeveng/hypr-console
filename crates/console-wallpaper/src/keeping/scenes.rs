//! Track the last applied scene and the selection observed during a service call.
//! A failed command leaves the unit's state uncertain. Reconcile on the next
//! observation, or immediately if the selection changed while the command ran.

use std::cmp::Ordering;
use std::path::PathBuf;

use console_core_never::Never;
use console_core_state_machine::confirmed::{Confirmed, Outcome, Request, State};
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_program_contract::JobId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, console_core_words::Words)]
pub enum SceneAction {
  #[words(argument = "start")]
  Start,
  #[words(argument = "restart")]
  Restart,
  #[words(argument = "stop")]
  Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneOutcome {
  Applied,
  Failed,
}

impl SceneOutcome {
  fn confirmation(self) -> Result<Outcome, Never> {
    Ok(match self {
      Self::Applied => Outcome::Applied,
      Self::Failed => Outcome::Uncertain,
    })
  }
}

impl EffectDependencies for SceneAction {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Process])
  }
}

type Playback = Confirmed<JobId, Option<PathBuf>, SceneAction>;

#[derive(Debug, Clone)]
pub(super) struct Scenes {
  issued: u64,
  playback: State<JobId, Option<PathBuf>>,
  follow_up: Selection,
}

#[derive(Debug, Clone)]
enum Selection {
  Unchanged,
  Changed(Option<PathBuf>),
}

impl Default for Scenes {
  fn default() -> Self {
    Self {
      issued: 0,
      playback: State::Current(None),
      follow_up: Selection::Unchanged,
    }
  }
}

pub(super) enum SceneRequest {
  Select(Option<PathBuf>),
  Finished(JobId, SceneOutcome),
}

type Command = Tagged<JobId, SceneAction>;
type Turn = SingleTransition<Scenes, Command>;

#[doc = "Owner = the scene controller owns the active change and latest deferred selection"]
#[doc = "Lifetime = 1 turn per scene event"]
#[doc = "Cost = 1 tagged change in flight"]
#[doc = "Failure = treat failure as an unconfirmed scene"]
#[doc = "Recovery = offer the pending selection after settlement"]
#[doc = "Late events = match the playback job before consuming a pending change"]
#[doc = "Authorize Initialize by wallpaper session -> none"]
#[doc = "Authorize Finished by scene worker -> Tagged"]
#[doc = "Authorize Select by scene selector -> Tagged"]
impl SingleEffectMachine for Scenes {
  type Input = ();
  type State = Self;
  type Request = SceneRequest;
  type Effect = Command;

  fn initialize((): &(), _: Option<Self>) -> Result<Turn, Never> {
    Ok(Turn {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(mut state: Self, request: SceneRequest) -> Result<Turn, Never> {
    let Ok(effect) = match request {
      SceneRequest::Select(desired) => state.select(desired),
      SceneRequest::Finished(id, outcome) => state.finished(id, outcome),
    };

    Ok(Turn { state, effect })
  }
}

impl Scenes {
  fn select(&mut self, desired: Option<PathBuf>) -> Result<Option<Command>, Never> {
    let action = match (&self.playback, &desired) {
      (State::Applying { proposed, .. }, _) => {
        let Ok(()) = self.defer(proposed.cmp(&desired), desired);
        return Ok(None);
      }
      (State::Invalidated(_), _) => return Ok(None),
      (_, None) => SceneAction::Stop,
      (State::Current(None), Some(_)) => SceneAction::Start,
      (State::Unknown | State::Current(Some(_)), Some(_)) => SceneAction::Restart,
    };

    self.issue(desired, action)
  }

  fn defer(&mut self, change: Ordering, desired: Option<PathBuf>) -> Result<(), Never> {
    self.follow_up = match change {
      Ordering::Equal => Selection::Unchanged,
      Ordering::Less | Ordering::Greater => Selection::Changed(desired),
    };
    Ok(())
  }

  fn issue(
    &mut self,
    key: Option<PathBuf>,
    action: SceneAction,
  ) -> Result<Option<Command>, Never> {
    let next = match self.issued.checked_add(1) {
      Some(next) => next,
      None => return Ok(None),
    };
    let work = Tagged {
      id: JobId(next),
      value: action,
    };
    let Ok(start) = Playback::apply_to(&mut self.playback, Request::Offer { key, work });

    match start {
      Some(command) => self.issued = command.id.0,
      None => {}
    }

    Ok(start)
  }

  fn finished(&mut self, id: JobId, outcome: SceneOutcome) -> Result<Option<Command>, Never> {
    let Ok(result) = outcome.confirmation();
    let Ok(_) = Playback::apply_to(
      &mut self.playback,
      Request::Finished {
        id,
        outcome: result,
      },
    );

    let pending = match self.playback {
      State::Applying { .. } | State::Invalidated(_) => return Ok(None),
      State::Current(_) | State::Unknown => {
        std::mem::replace(&mut self.follow_up, Selection::Unchanged)
      }
    };

    match pending {
      Selection::Changed(next) => self.select(next),
      Selection::Unchanged => Ok(None),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use SceneAction::{Restart, Start, Stop};
  use SceneOutcome::{Applied, Failed};
  use SceneRequest::{Finished, Select};

  #[test]
  fn an_exhausted_scene_counter_never_reuses_a_command_id() {
    let mut scenes = Scenes {
      issued: u64::MAX,
      ..Scenes::default()
    };

    let Ok(command) = scenes.select(Some(PathBuf::from("new")));
    assert!(command.is_none());
    assert_eq!(scenes.playback, State::Current(None));
  }

  #[test]
  fn a_stale_completion_cannot_consume_a_pending_stop() {
    let mut scenes = Scenes::default();

    for (request, expected) in [
      (Select(Some(PathBuf::from("sea"))), Some((1, Start))),
      (Select(Some(PathBuf::from("forest"))), None),
      (Finished(JobId(1), Applied), Some((2, Restart))),
      (Select(None), None),
      (Finished(JobId(1), Failed), None),
      (Finished(JobId(2), Failed), Some((3, Stop))),
      (Finished(JobId(3), Applied), None),
      (Select(None), None),
    ] {
      let Ok(command) = Scenes::apply_to(&mut scenes, request);
      assert_eq!(command.map(|work| (work.id.0, work.value)), expected);
    }
  }

  #[test]
  fn returning_to_the_active_selection_cancels_the_follow_up() {
    let mut scenes = Scenes::default();
    let sea = || Select(Some(PathBuf::from("sea")));
    let Ok(first) = Scenes::apply_to(&mut scenes, sea());
    assert_eq!(
      first,
      Some(Tagged {
        id: JobId(1),
        value: Start
      })
    );

    for request in [Select(None), sea(), Finished(JobId(1), Applied), sea()] {
      assert_eq!(Scenes::apply_to(&mut scenes, request), Ok(None));
    }

    let Ok(next) = Scenes::apply_to(&mut scenes, Select(None));
    assert_eq!(
      next,
      Some(Tagged {
        id: JobId(2),
        value: Stop
      })
    );
  }
}
