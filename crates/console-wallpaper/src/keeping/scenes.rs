//! Track the last applied scene and the selection observed during a service call.
//! A failed command leaves the unit's state uncertain. Reconcile on the next
//! observation, or immediately if the selection changed while the command ran.

use console_core_arithmetic::WithinLimitsAdd;
use std::cmp::Ordering;
use std::path::PathBuf;

use console_core_never::Never;
use console_core_state_machine::confirmed::{Confirmed, Outcome, Request, State};
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine};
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

impl Scenes {
  pub(super) fn observe(
    &mut self,
    desired: Option<PathBuf>,
    effects: &mut Effects,
  ) -> Result<(), Never> {
    let action = match (&self.playback, &desired) {
      (State::Applying { proposed, .. }, _) => {
        return self.defer(proposed.cmp(&desired), desired);
      }
      (State::Invalidated(_), _) => return Ok(()),
      (_, None) => SceneAction::Stop,
      (State::Current(None), Some(_)) => SceneAction::Start,
      (State::Unknown | State::Current(Some(_)), Some(_)) => SceneAction::Restart,
    };

    self.issue(desired, action, effects)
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
    effects: &mut Effects,
  ) -> Result<(), Never> {
    let work = Tagged {
      id: JobId(self.issued.within_limits_add(1)),
      value: action,
    };
    let Ok(start) = Playback::apply_to(&mut self.playback, Request::Offer { key, work });

    match start {
      Some(Tagged { id, value }) => {
        self.issued = id.0;
        effects.offer(Effect::Custom(WallpaperEffect::ChangeScene {
          id,
          action: value,
        }))
      }
      None => Ok(()),
    }
  }

  pub(super) fn finished(
    &mut self,
    id: JobId,
    outcome: SceneOutcome,
    effects: &mut Effects,
  ) -> Result<(), Never> {
    let Ok(result) = outcome.confirmation();
    let Ok(_) = Playback::apply_to(
      &mut self.playback,
      Request::Finished {
        id,
        outcome: result,
      },
    );

    let pending = match self.playback {
      State::Applying { .. } | State::Invalidated(_) => return Ok(()),
      State::Current(_) | State::Unknown => {
        std::mem::replace(&mut self.follow_up, Selection::Unchanged)
      }
    };

    match pending {
      Selection::Changed(next) => self.observe(next, effects),
      Selection::Unchanged => Ok(()),
    }
  }

  pub(super) fn discard(&mut self) -> Result<(), Never> {
    self.playback = State::Current(None);
    self.follow_up = Selection::Unchanged;
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_stale_completion_cannot_consume_a_pending_stop() {
    let mut scenes = Scenes::default();
    let Ok(mut effects) = Effects::unbounded();
    let Ok(()) = scenes.observe(Some(PathBuf::from("sea")), &mut effects);
    let Ok(()) = scenes.observe(Some(PathBuf::from("forest")), &mut effects);
    let Ok(()) = scenes.finished(JobId(1), SceneOutcome::Applied, &mut effects);
    let Ok(()) = scenes.observe(None, &mut effects);
    let Ok(()) = scenes.finished(JobId(1), SceneOutcome::Failed, &mut effects);
    let Ok(issued) = effects.take_all();
    assert!(matches!(
      issued.as_slice(),
      [
        Effect::Custom(WallpaperEffect::ChangeScene {
          id: JobId(1),
          action: SceneAction::Start
        }),
        Effect::Custom(WallpaperEffect::ChangeScene {
          id: JobId(2),
          action: SceneAction::Restart
        }),
      ]
    ));

    let Ok(()) = scenes.finished(JobId(2), SceneOutcome::Failed, &mut effects);
    let Ok(after) = effects.take_all();
    assert!(matches!(
      after.as_slice(),
      [Effect::Custom(WallpaperEffect::ChangeScene {
        id: JobId(3),
        action: SceneAction::Stop
      }),]
    ));
  }
}
