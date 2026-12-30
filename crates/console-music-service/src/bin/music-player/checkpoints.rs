use super::{CHECKPOINT_SECONDS, Completion, SECOND};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service,
};

pub(super) struct Checkpoints;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Advance,
  Save,
  NotifyChange,
  Moved,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Advance => &[
        Service::MediaPlayer,
        Service::FileSystem,
        Service::Audio,
        Service::Clock,
      ],
      Self::Save => &[Service::FileSystem, Service::MediaPlayer],
      Self::NotifyChange | Self::Moved => &[Service::Events],
    })
  }
}

#[doc = "Owner = the player owns its checkpoint counter"]
#[doc = "Lifetime = 1 turn per playback observation"]
#[doc = "Cost = 2 effects per observation"]
#[doc = "Failure = the player handles save failure"]
#[doc = "Recovery = use the next playback observation"]
#[doc = "Late events = consume observations in playback order"]
#[doc = "Authorize Initialize by player -> none"]
#[doc = "Authorize Request by playback monitor -> Advance, Moved, NotifyChange, Save"]
impl MultiEffectMachine for Checkpoints {
  type State = u8;
  type Request = (Completion, [u8; 1]);
  type Effect = Work;
  type Input = ();

  fn initialize(
    _: &(),
    _: Option<u8>,
    _: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<u8, Never> {
    Ok(0)
  }

  fn handle(
    seconds: u8,
    request: Self::Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<u8, Never> {
    match request {
      (Completion::Ended, _) => {
        effects.offer_all([Work::Advance, Work::NotifyChange])?;
        Ok(0)
      }
      (Completion::Pending, [SECOND]) => second_played(seconds, effects),
      (Completion::Pending, _) => Ok(seconds),
    }
  }
}

fn second_played(seconds: u8, effects: &mut impl EffectCollector<Work>) -> Result<u8, Never> {
  let elapsed = seconds.within_limits_add(1);

  match elapsed.cmp(&CHECKPOINT_SECONDS) {
    std::cmp::Ordering::Less => {
      effects.offer(Work::Moved)?;
      Ok(elapsed)
    }
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
      effects.offer_all([Work::Save, Work::Moved])?;
      Ok(0)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsSubtract;

  #[test]
  fn completion_takes_priority_over_a_checkpoint() {
    let due = CHECKPOINT_SECONDS.within_limits_subtract(1);
    let Ok(saved) = Checkpoints::transition(due, (Completion::Pending, [SECOND]));
    assert_eq!(saved.effects, [Work::Save, Work::Moved]);
    let Ok(ended) = Checkpoints::transition(due, (Completion::Ended, [SECOND]));
    assert_eq!(ended.effects, [Work::Advance, Work::NotifyChange]);
    assert_eq!(ended.state, 0);
  }
}
