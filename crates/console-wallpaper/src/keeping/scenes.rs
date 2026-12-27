//! Track the last applied scene and the selection observed during a service call.
//! A failed command leaves the unit's state uncertain. Reconcile on the next
//! observation, or immediately if the selection changed while the command ran.

use console_core_arithmetic::WithinLimitsAdd;
use std::cmp::Ordering;
use std::path::PathBuf;

use console_core_never::Never;
use console_program_contract::{Effect, JobId};

use super::{Effects, WallpaperEffect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneAction {
  Start,
  Restart,
  Stop,
}

impl SceneAction {
  pub const fn argument(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Start => "start",
      Self::Restart => "restart",
      Self::Stop => "stop",
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneOutcome {
  Applied,
  Failed,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Scenes {
  issued: u64,
  state: State,
}

#[derive(Debug, Clone, Default)]
enum State {
  #[default]
  Idle,
  Playing(PathBuf),
  Uncertain,
  Applying {
    id: JobId,
    requested: Option<PathBuf>,
    desired: Option<PathBuf>,
  },
}

enum Plan {
  Leave,
  Issue(SceneAction),
}

impl Scenes {
  pub(super) fn observe(
    &mut self,
    desired: Option<PathBuf>,
    effects: &mut Effects,
  ) -> Result<(), Never> {
    let Ok(next) = plan(&mut self.state, &desired);

    match next {
      Plan::Leave => Ok(()),
      Plan::Issue(action) => self.issue(desired, action, effects),
    }
  }

  fn issue(
    &mut self,
    desired: Option<PathBuf>,
    action: SceneAction,
    effects: &mut Effects,
  ) -> Result<(), Never> {
    self.issued = self.issued.within_limits_add(1);
    let id = JobId(self.issued);
    self.state = State::Applying {
      id,
      requested: desired.clone(),
      desired,
    };

    effects.offer(Effect::Custom(WallpaperEffect::ChangeScene { id, action }))
  }

  pub(super) fn finished(
    &mut self,
    id: JobId,
    outcome: SceneOutcome,
    effects: &mut Effects,
  ) -> Result<(), Never> {
    let pair = taken(&mut self.state, id)?;

    match pair {
      Some((requested, desired)) => self.settle(outcome, requested, desired, effects),
      None => Ok(()),
    }
  }

  fn settle(
    &mut self,
    outcome: SceneOutcome,
    requested: Option<PathBuf>,
    desired: Option<PathBuf>,
    effects: &mut Effects,
  ) -> Result<(), Never> {
    let change = requested.cmp(&desired);
    let Ok(next) = settled(outcome, requested);
    self.state = next;

    match change {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => self.observe(desired, effects),
    }
  }

  pub(super) fn discard(&mut self) -> Result<(), Never> {
    self.state = State::Idle;

    Ok(())
  }
}

fn plan(state: &mut State, desired: &Option<PathBuf>) -> Result<Plan, Never> {
  match (state, desired.as_deref()) {
    (State::Idle, next) => Ok(next.map_or(Plan::Leave, |_| Plan::Issue(SceneAction::Start))),
    (State::Playing(_) | State::Uncertain, None) => Ok(Plan::Issue(SceneAction::Stop)),
    (State::Playing(current), Some(next)) => playing_plan(current, next),
    (State::Uncertain, Some(_)) => Ok(Plan::Issue(SceneAction::Restart)),
    (
      State::Applying {
        desired: latest, ..
      },
      _,
    ) => {
      *latest = desired.clone();

      Ok(Plan::Leave)
    }
  }
}

fn playing_plan(current: &PathBuf, next: &std::path::Path) -> Result<Plan, Never> {
  Ok(match current.as_path().cmp(next) {
    Ordering::Equal => Plan::Leave,
    Ordering::Less | Ordering::Greater => Plan::Issue(SceneAction::Restart),
  })
}

fn taken(
  state: &mut State,
  id: JobId,
) -> Result<Option<(Option<PathBuf>, Option<PathBuf>)>, Never> {
  Ok(match state {
    State::Applying {
      id: expected,
      requested,
      desired,
    } => match (*expected).cmp(&id) {
      Ordering::Equal => Some((requested.take(), desired.take())),
      Ordering::Less | Ordering::Greater => None,
    },
    State::Idle | State::Playing(_) | State::Uncertain => None,
  })
}

fn settled(outcome: SceneOutcome, requested: Option<PathBuf>) -> Result<State, Never> {
  Ok(match (outcome, requested) {
    (SceneOutcome::Applied, Some(path)) => State::Playing(path),
    (SceneOutcome::Applied, None) => State::Idle,
    (SceneOutcome::Failed, _) => State::Uncertain,
  })
}
