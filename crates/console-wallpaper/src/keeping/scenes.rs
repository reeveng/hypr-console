//! Track the last applied scene and the selection observed during a service call.
//! A failed command leaves the unit's state uncertain. Reconcile on the next
//! observation, or immediately if the selection changed while the command ran.

use crate::covered::Covered;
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
  #[words(argument = "pause")]
  Pause,
  #[words(argument = "resume")]
  Resume,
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
  Stopped,
  Running(PathBuf),
  Paused(PathBuf),
}

impl Target {
  fn requested(selection: Option<PathBuf>, covered: Covered) -> Result<Self, Never> {
    Ok(match (selection, covered) {
      (None, Covered::Yes | Covered::No) => Self::Stopped,
      (Some(path), Covered::No) => Self::Running(path),
      (Some(path), Covered::Yes) => Self::Paused(path),
    })
  }
}

impl Target {
  fn start(&self, path: &std::path::Path) -> Result<SceneAction, Never> {
    Ok(match self {
      Self::Stopped => SceneAction::Start,
      Self::Running(_) => SceneAction::Restart,
      Self::Paused(old) => match old.as_path().cmp(path) {
        Ordering::Equal => SceneAction::Resume,
        Ordering::Less | Ordering::Greater => SceneAction::Restart,
      },
    })
  }

  fn pause(&self, path: &std::path::Path) -> Result<SceneAction, Never> {
    Ok(match self {
      Self::Stopped => SceneAction::Stop,
      Self::Running(old) | Self::Paused(old) => match old.as_path().cmp(path) {
        Ordering::Equal => SceneAction::Pause,
        Ordering::Less | Ordering::Greater => SceneAction::Stop,
      },
    })
  }

  fn action(&self, current: Option<&Self>) -> Result<SceneAction, Never> {
    match (self, current) {
      (Self::Stopped, _) | (Self::Paused(_), None) => Ok(SceneAction::Stop),
      (Self::Paused(path), Some(known)) => known.pause(path),
      (Self::Running(_), None) => Ok(SceneAction::Restart),
      (Self::Running(path), Some(known)) => known.start(path),
    }
  }
}

type Playback = Confirmed<JobId, Target, SceneAction>;

#[derive(Debug, Clone)]
pub(super) struct Scenes {
  issued: u64,
  playback: State<JobId, Target>,
  follow_up: Selection,
}

#[derive(Debug, Clone)]
enum Selection {
  Unchanged,
  Changed(Target),
}

impl Default for Scenes {
  fn default() -> Self {
    Self {
      issued: 0,
      playback: State::Current(Target::Stopped),
      follow_up: Selection::Unchanged,
    }
  }
}

pub(super) enum SceneRequest {
  Select(Option<PathBuf>, Covered),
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
      SceneRequest::Select(path, covered) => {
        let Ok(desired) = Target::requested(path, covered);
        state.select(desired)
      }
      SceneRequest::Finished(id, outcome) => state.finished(id, outcome),
    };

    Ok(Turn { state, effect })
  }
}

impl Scenes {
  pub(super) fn check(&self, previous: Covered) -> Result<super::WallpaperEffect, Never> {
    Ok(match self.playback {
      State::Unknown => super::WallpaperEffect::Observe,
      State::Current(_) | State::Applying { .. } | State::Invalidated(_) => {
        super::WallpaperEffect::CheckCoverage(previous)
      }
    })
  }

  #[doc = "A controller restart can bring its bound scene up alongside it. Confirm the first hidden selection with a stop before relying on the stopped state."]
  fn select(&mut self, desired: Target) -> Result<Option<Command>, Never> {
    match (self.issued, &desired) {
      (0, Target::Paused(_)) => self.playback = State::Unknown,
      _ => {}
    }

    let current = match &self.playback {
      State::Applying { .. } => {
        self.follow_up = Selection::Changed(desired);
        return Ok(None);
      }
      State::Invalidated(_) => return Ok(None),
      State::Unknown => None,
      State::Current(current) => Some(current),
    };

    let Ok(action) = desired.action(current);
    let key = match action {
      SceneAction::Stop => Target::Stopped,
      SceneAction::Start | SceneAction::Pause | SceneAction::Resume | SceneAction::Restart => {
        desired
      }
    };
    self.issue(key, action)
  }

  fn issue(&mut self, key: Target, action: SceneAction) -> Result<Option<Command>, Never> {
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
    let fallback = match (&self.playback, outcome) {
      (
        State::Applying {
          proposed: Target::Paused(_),
          ..
        },
        SceneOutcome::Failed,
      ) => Selection::Changed(Target::Stopped),
      _ => Selection::Unchanged,
    };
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

    match (pending, fallback) {
      (Selection::Changed(next), _) | (Selection::Unchanged, Selection::Changed(next)) => {
        self.select(next)
      }
      (Selection::Unchanged, Selection::Unchanged) => Ok(None),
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

    let Ok(command) = scenes.select(Target::Running(PathBuf::from("new")));
    assert!(command.is_none());
    assert_eq!(scenes.playback, State::Current(Target::Stopped));
  }

  #[test]
  fn a_stale_completion_cannot_consume_a_pending_stop() {
    let mut scenes = Scenes::default();

    for (request, expected) in [
      (
        Select(Some(PathBuf::from("sea")), Covered::No),
        Some((1, Start)),
      ),
      (Select(Some(PathBuf::from("forest")), Covered::No), None),
      (Finished(JobId(1), Applied), Some((2, Restart))),
      (Select(None, Covered::No), None),
      (Finished(JobId(1), Failed), None),
      (Finished(JobId(2), Failed), Some((3, Stop))),
      (Finished(JobId(3), Applied), None),
      (Select(None, Covered::No), None),
    ] {
      let Ok(command) = Scenes::apply_to(&mut scenes, request);
      assert_eq!(command.map(|work| (work.id.0, work.value)), expected);
    }
  }

  #[test]
  fn returning_to_the_active_selection_cancels_the_follow_up() {
    let mut scenes = Scenes::default();
    let sea = || Select(Some(PathBuf::from("sea")), Covered::No);
    let Ok(first) = Scenes::apply_to(&mut scenes, sea());
    assert_eq!(
      first,
      Some(Tagged {
        id: JobId(1),
        value: Start
      })
    );

    for request in [
      Select(None, Covered::No),
      sea(),
      Finished(JobId(1), Applied),
      sea(),
    ] {
      assert_eq!(Scenes::apply_to(&mut scenes, request), Ok(None));
    }

    let Ok(next) = Scenes::apply_to(&mut scenes, Select(None, Covered::No));
    assert_eq!(
      next,
      Some(Tagged {
        id: JobId(2),
        value: Stop
      })
    );
  }

  #[test]
  fn coverage_is_coalesced_and_never_launches_a_hidden_scene() {
    use SceneAction::{Pause, Resume};
    let mut scenes = Scenes::default();
    let sea = |covered| Select(Some(PathBuf::from("sea")), covered);

    for (request, expected) in [
      (sea(Covered::No), Some((1, Start))),
      (sea(Covered::Yes), None),
      (Finished(JobId(1), Applied), Some((2, Pause))),
      (sea(Covered::No), None),
      (Finished(JobId(1), Failed), None),
      (Finished(JobId(2), Applied), Some((3, Resume))),
      (Finished(JobId(3), Applied), None),
      (sea(Covered::No), None),
      (sea(Covered::Yes), Some((4, Pause))),
      (Finished(JobId(4), Applied), None),
      (sea(Covered::Yes), None),
      (
        Select(Some(PathBuf::from("new")), Covered::Yes),
        Some((5, Stop)),
      ),
      (Finished(JobId(5), Applied), None),
      (sea(Covered::Yes), None),
      (sea(Covered::No), Some((6, Start))),
      (Finished(JobId(6), Applied), None),
      (sea(Covered::Yes), Some((7, Pause))),
      (Finished(JobId(7), Failed), Some((8, Stop))),
      (Finished(JobId(8), Applied), None),
      (sea(Covered::No), Some((9, Start))),
    ] {
      let Ok(command) = Scenes::apply_to(&mut scenes, request);
      assert_eq!(command.map(|work| (work.id.0, work.value)), expected);
    }
  }
}
