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

#[doc = "Owner = The mount watcher owns the latest snapshot and one outstanding read."]
#[doc = "Lifetime = 1 watcher session until the stop notification."]
#[doc = "Cost = 1 read, wait or publication followed by a wait per observation."]
#[doc = "Failure = Keep the last snapshot on read failure and wait for another wakeup."]
#[doc = "Recovery = A mount change or interruption requests a fresh read."]
#[doc = "Late events = Stopped watchers ignore all observations and duplicate results cannot publish."]
#[doc = "Authorize Initialize by the Files window -> Read"]
#[doc = "Authorize Read by the mount reader -> Wait, PublishAndWait"]
#[doc = "Authorize Failed by the mount reader -> Wait"]
#[doc = "Authorize Woke by the event monitor -> Read"]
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
    let Ok((next, effect)) = step(state, observation);
    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

fn step(state: Monitor, observation: Observation) -> Result<(Monitor, Option<Work>), Never> {
  match state {
    Monitor::Stopped => stopped(observation),
    Monitor::Watching(cache) => watching(cache, observation),
  }
}

fn stopped(observation: Observation) -> Result<(Monitor, Option<Work>), Never> {
  match observation {
    Observation::Read(_) | Observation::Failed | Observation::Woke(_) => {
      Ok((Monitor::Stopped, None))
    }
  }
}

enum Shape {
  Reading,
  Settled,
}

fn shape(cache: &Snapshot) -> Result<Shape, Never> {
  Ok(match cache {
    Snapshot::Reading(_) => Shape::Reading,
    Snapshot::Ready(_) | Snapshot::Failed { .. } | Snapshot::Empty => Shape::Settled,
  })
}

fn watching(cache: Snapshot, observation: Observation) -> Result<(Monitor, Option<Work>), Never> {
  let Ok(kind) = shape(&cache);

  match (kind, observation) {
    (Shape::Reading, Observation::Read(mounted)) => accept(cache, mounted),
    (Shape::Reading, Observation::Failed) => fail(cache),
    (Shape::Settled, Observation::Woke(change)) => wake(cache, change),
    (Shape::Reading, Observation::Woke(_))
    | (Shape::Settled, Observation::Read(_) | Observation::Failed) => {
      Ok((Monitor::Watching(cache), None))
    }
  }
}

fn accept(mut cache: Snapshot, mounted: Vec<Mount>) -> Result<(Monitor, Option<Work>), Never> {
  let Ok(previous) = cache.snapshot();
  let change = MountChange::from(previous != Some(&mounted));
  let work = match change {
    MountChange::Unchanged => Work::Wait,
    MountChange::Modified => Work::PublishAndWait(mounted.clone()),
  };
  cache.resolve(Ok(mounted))?;

  Ok((Monitor::Watching(cache), Some(work)))
}

fn fail(mut cache: Snapshot) -> Result<(Monitor, Option<Work>), Never> {
  cache.resolve(Err(()))?;

  Ok((Monitor::Watching(cache), Some(Work::Wait)))
}

fn wake(mut cache: Snapshot, change: Change) -> Result<(Monitor, Option<Work>), Never> {
  match change {
    Change::Mounts | Change::Interrupted => {
      cache.begin()?;

      Ok((Monitor::Watching(cache), Some(Work::Read)))
    }
    Change::Stopped => Ok((Monitor::Stopped, None)),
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
