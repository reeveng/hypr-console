use super::{Change, Mount, MountChange};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

type Snapshot = console_core_state_machine::observation::Observation<Vec<Mount>, ()>;

pub(super) enum Monitor {
  Watching(Snapshot),
  Stopped,
}

pub(super) enum Observation {
  Read(Vec<Mount>),
  Failed,
  Woke(Change),
}

pub(super) enum Work {
  Read,
  Wait,
  PublishAndWait(Vec<Mount>),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Read => &[Service::FileSystem],
      Self::Wait => &[Service::Events],
      Self::PublishAndWait(_) => &[Service::Events, Service::Panels],
    })
  }
}

impl SingleEffectMachine for Monitor {
  type Input = ();
  type State = Self;
  type Request = Observation;
  type Effect = Work;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Work>, Never> {
    Ok(SingleTransition {
      state: Self::Watching(Snapshot::Reading(None)),
      effect: Some(Work::Read),
    })
  }

  fn handle(
    state: Self,
    observation: Observation,
  ) -> Result<SingleTransition<Self, Work>, Never> {
    let (next, effect) = match (state, observation) {
      (Self::Watching(mut cache @ Snapshot::Reading(_)), Observation::Read(mounted)) => {
        let Ok(previous) = cache.snapshot();
        let change = MountChange::from(previous != Some(&mounted));
        let work = match change {
          MountChange::Unchanged => Work::Wait,
          MountChange::Modified => Work::PublishAndWait(mounted.clone()),
        };
        cache.resolve(Ok(mounted))?;
        (Self::Watching(cache), Some(work))
      }
      (Self::Watching(mut cache @ Snapshot::Reading(_)), Observation::Failed) => {
        cache.resolve(Err(()))?;
        (Self::Watching(cache), Some(Work::Wait))
      }
      (
        Self::Watching(
          mut cache @ (Snapshot::Ready(_) | Snapshot::Failed { .. } | Snapshot::Empty),
        ),
        Observation::Woke(Change::Mounts | Change::Interrupted),
      ) => {
        cache.begin()?;
        (Self::Watching(cache), Some(Work::Read))
      }
      (_, Observation::Woke(Change::Stopped)) => (Self::Stopped, None),
      (current, _) => (current, None),
    };
    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn failed_reads_keep_the_last_snapshot_and_stop_is_terminal() {
    let Ok(start) = Monitor::initialize(&(), None);
    let Ok(initial) = Monitor::handle(start.state, Observation::Read(Vec::new()));
    assert!(matches!(initial.effect, Some(Work::PublishAndWait(_))));
    let Ok(changed) = Monitor::handle(initial.state, Observation::Woke(Change::Mounts));
    let Ok(failed) = Monitor::handle(changed.state, Observation::Failed);
    let Ok(retry) = Monitor::handle(failed.state, Observation::Woke(Change::Interrupted));
    let Ok(unchanged) = Monitor::handle(retry.state, Observation::Read(Vec::new()));
    assert!(matches!(unchanged.effect, Some(Work::Wait)));
    let Ok(stop) = Monitor::handle(unchanged.state, Observation::Woke(Change::Stopped));
    let Ok(late) = Monitor::handle(stop.state, Observation::Woke(Change::Mounts));
    assert!(matches!(late.state, Monitor::Stopped));
    assert!(late.effect.is_none());
  }
}
