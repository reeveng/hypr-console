//! Track the last applied scene and the selection observed during a service call.
//! A failed command leaves the unit's state uncertain. Reconcile on the next
//! observation, or immediately if the selection changed while the command ran.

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

impl Scenes {
  pub(super) fn observe(
    &mut self,
    desired: Option<PathBuf>,
    effects: &mut Effects,
  ) -> Result<(), Never> {
    let action = match (&mut self.state, desired.as_deref()) {
      (State::Idle, None) => return Ok(()),
      (State::Idle, Some(_)) => SceneAction::Start,
      (State::Playing(_) | State::Uncertain, None) => SceneAction::Stop,
      (State::Playing(current), Some(next)) => match current.as_path().cmp(next) {
        Ordering::Equal => return Ok(()),
        Ordering::Less | Ordering::Greater => SceneAction::Restart,
      },
      (State::Uncertain, Some(_)) => SceneAction::Restart,
      (
        State::Applying {
          desired: latest, ..
        },
        _,
      ) => {
        *latest = desired;
        return Ok(());
      }
    };

    self.issued = self.issued.saturating_add(1);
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
    let (requested, desired) = match &mut self.state {
      State::Applying {
        id: expected,
        requested,
        desired,
      } => match (*expected).cmp(&id) {
        Ordering::Equal => (requested.take(), desired.take()),
        Ordering::Less | Ordering::Greater => return Ok(()),
      },
      State::Idle | State::Playing(_) | State::Uncertain => return Ok(()),
    };
    let change = requested.cmp(&desired);
    self.state = match (outcome, requested) {
      (SceneOutcome::Applied, Some(path)) => State::Playing(path),
      (SceneOutcome::Applied, None) => State::Idle,
      (SceneOutcome::Failed, _) => State::Uncertain,
    };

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
