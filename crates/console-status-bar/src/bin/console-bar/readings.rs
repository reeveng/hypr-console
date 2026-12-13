//! Status sources have independent workers and wake the bar when a sample arrives.
//! Timed reads are armed by completion so a slow source cannot keep polling the UI.
//! Turning off resource indicators lets an in-flight read finish before releasing its worker.

use std::collections::BTreeSet;
use std::os::fd::BorrowedFd;

use console_core_never::Never;
use console_core_state_machine::Service;
use console_core_time::Duration;
use console_operating_system_linux::latch::Wakeups;
use console_operating_system_resource_usage::Usage;
use console_status_bar::notifications::{Waiting, notifications};
use console_status_bar::preferences::Visibility;
use console_status_bar::reading::{self, Reading, StatusItem};
use console_status_bar::resources::ResourceReadings;
use console_status_bar::showing::Filling;
use console_status_bar::state::{self, BarState, Paused, Playing};

use super::host::{Services, WorkerServices};
use super::surfaces::{Observer, Publish};
use super::{Membership, Woke, wakes};

const FOLLOWING: Duration = Duration::from_millis(200);
const RESOURCE_INTERVAL: Duration = Duration::from_secs(2);

pub(super) trait Readings: Send + 'static {
  fn status(&mut self, item: StatusItem) -> Result<Sample<Reading>, Never>;

  fn bell(&mut self) -> Result<Reading, Never>;

  fn music(&mut self) -> Result<Reading, Never>;

  fn progress(&mut self) -> Result<Filling, Never>;

  fn resources(&mut self) -> Result<Usage, Never>;
}

pub(super) struct Sample<T> {
  pub(super) value: T,
  pub(super) every: Option<Duration>,
}

struct Feed<T> {
  worker: Option<Observer<Sample<T>>>,
  due: Option<Duration>,
}

impl<T: Send + 'static> Feed<T> {
  fn start(
    name: &'static str,
    services: &'static [Service],
    mut read: impl FnMut() -> Result<Sample<T>, Never> + Send + 'static,
    host: &mut impl WorkerServices,
  ) -> Result<Self, Never> {
    let worker = match Observer::start(
      name,
      services,
      Publish::Each,
      move || read().map(Some),
      host,
    ) {
      Ok(worker) => Some(worker),
      Err(fault) => {
        console_core_logging::warn!("console-bar: starting {name}: {fault}");

        None
      }
    };

    Ok(Self { worker, due: None })
  }

  fn wake(&self) -> Result<Option<BorrowedFd<'_>>, Never> {
    match &self.worker {
      Some(worker) => worker.wake(),
      None => Ok(None),
    }
  }

  fn update(
    &mut self,
    now: Duration,
    refresh: Membership,
    wakeups: &mut impl Wakeups,
  ) -> Result<Option<T>, Never> {
    let worker = match &mut self.worker {
      Some(worker) => worker,
      None => return Ok(None),
    };

    match refresh {
      Membership::Included => {
        self.due = None;
        let Ok(()) = worker.refresh();
      }
      Membership::Excluded => {}
    }

    let Ok(received) = worker.observed(wakeups);

    Ok(match received {
      Some(sample) => {
        self.due = sample.every.map(|interval| now.saturating_add(interval));

        Some(sample.value)
      }
      None => None,
    })
  }
}

pub(super) struct Monitors {
  status: Vec<(Woke, Feed<Reading>)>,
  bell: Feed<Reading>,
  music: Feed<Reading>,
  progress: Feed<Filling>,
  resources: Option<Feed<ResourceReadings>>,
}

impl Monitors {
  pub(super) fn start(host: &mut impl Services) -> Result<Self, Never> {
    let mut status = Vec::new();

    for item in state::ALONG {
      let Ok(source) = wakes(item);
      let Ok(feed) = status_feed(item, host);
      status.push((source, feed));
    }

    let Ok(mut inbox) = host.readings();
    let Ok(mut player) = host.readings();
    let Ok(mut updating) = host.readings();
    let Ok(bell) = Feed::start(
      "bar notifications",
      &[Service::FileSystem, Service::Notifications],
      move || {
        let Ok(value) = inbox.bell();

        Ok(Sample { value, every: None })
      },
      host,
    );
    let Ok(music) = Feed::start(
      "bar music",
      &[Service::MediaPlayer],
      move || {
        let Ok(value) = player.music();

        Ok(Sample { value, every: None })
      },
      host,
    );
    let Ok(progress) = Feed::start(
      "bar update progress",
      &[Service::FileSystem],
      move || {
        let Ok(value) = updating.progress();
        let every = match value {
          Filling::At(_) => Some(FOLLOWING),
          Filling::None => None,
        };

        Ok(Sample { value, every })
      },
      host,
    );

    Ok(Self {
      status,
      bell,
      music,
      progress,
      resources: None,
    })
  }

  pub(super) fn wakes<'feed>(
    &'feed self,
    watched: &mut Vec<BorrowedFd<'feed>>,
  ) -> Result<(), Never> {
    let Ok(bell) = self.bell.wake();
    let Ok(music) = self.music.wake();
    let Ok(progress) = self.progress.wake();
    watched.extend([bell, music, progress].into_iter().flatten());

    match &self.resources {
      Some(feed) => {
        let Ok(wake) = feed.wake();
        watched.extend(wake);
      }
      None => {}
    }

    for (_, feed) in &self.status {
      let Ok(wake) = feed.wake();
      watched.extend(wake);
    }

    Ok(())
  }

  pub(super) fn due(
    &self,
    progress: Visibility,
    resources: Visibility,
  ) -> Result<Option<Duration>, Never> {
    let progress_deadline = match progress {
      Visibility::Shown => self.progress.due,
      Visibility::Hidden => None,
    };
    let resource_deadline = match resources {
      Visibility::Shown => self.resources.as_ref().and_then(|feed| feed.due),
      Visibility::Hidden => None,
    };

    Ok(
      self
        .status
        .iter()
        .filter_map(|(_, feed)| feed.due)
        .chain(progress_deadline)
        .chain(resource_deadline)
        .min(),
    )
  }

  pub(super) fn update(
    &mut self,
    now: Duration,
    woke: &BTreeSet<Woke>,
    held: &mut BarState,
    wakeups: &mut impl Wakeups,
  ) -> Result<(), Never> {
    for ((_, reading), (source, feed)) in held.readings.iter_mut().zip(&mut self.status) {
      let refresh = woke.contains(source) || feed.due.is_some_and(|due| due <= now);
      let Ok(sample) = feed.update(now, Membership::from(refresh), wakeups);

      match sample {
        Some(value) => *reading = value,
        None => {}
      }
    }

    let Ok(bell) = self.bell.update(
      now,
      Membership::from(woke.contains(&Woke::Notifications)),
      wakeups,
    );
    let Ok(music) =
      self
        .music
        .update(now, Membership::from(woke.contains(&Woke::Player)), wakeups);

    match bell {
      Some(value) => held.bell = value,
      None => {}
    }

    match music {
      Some(value) => held.music = value,
      None => {}
    }

    Ok(())
  }

  pub(super) fn progress(
    &mut self,
    now: Duration,
    changed: Membership,
    visibility: Visibility,
    wakeups: &mut impl Wakeups,
  ) -> Result<Option<Filling>, Never> {
    let refresh = match (changed, visibility) {
      (Membership::Included, _) => Membership::Included,
      (Membership::Excluded, Visibility::Shown) => {
        Membership::from(self.progress.due.is_some_and(|due| due <= now))
      }
      (Membership::Excluded, Visibility::Hidden) => Membership::Excluded,
    };

    self.progress.update(now, refresh, wakeups)
  }

  pub(super) fn resources(
    &mut self,
    now: Duration,
    visible: Visibility,
    held: &mut ResourceReadings,
    host: &mut impl Services,
  ) -> Result<(), Never> {
    match (visible, &mut self.resources) {
      (Visibility::Shown, None) => {
        let Ok(mut source) = host.readings();
        let Ok(feed) = Feed::start(
          "bar resource usage",
          &[Service::FileSystem],
          move || {
            let Ok(usage) = source.resources();
            let Ok(value) = ResourceReadings::of(usage);

            Ok(Sample {
              value,
              every: Some(RESOURCE_INTERVAL),
            })
          },
          host,
        );
        self.resources = Some(feed);
      }
      (Visibility::Shown, Some(feed)) => {
        let refresh = Membership::from(feed.due.is_some_and(|due| due <= now));
        let Ok(sample) = feed.update(now, refresh, host.wakeups());

        match sample {
          Some(value) => *held = value,
          None => {}
        }
      }
      (Visibility::Hidden, Some(feed)) => {
        *held = ResourceReadings::default();
        let Ok(_discarded) = feed.update(now, Membership::Excluded, host.wakeups());
        let Ok(wake) = feed.wake();

        match Membership::from(feed.due.is_some() || wake.is_none()) {
          Membership::Included => self.resources = None,
          Membership::Excluded => {}
        }
      }
      (Visibility::Hidden, None) => {}
    }

    Ok(())
  }
}

fn status_feed(item: StatusItem, host: &mut impl Services) -> Result<Feed<Reading>, Never> {
  let (name, services): (&str, &[Service]) = match item {
    StatusItem::Battery => (
      "bar battery",
      &[Service::Power, Service::FileSystem, Service::Process],
    ),
    StatusItem::Bluetooth => ("bar Bluetooth", &[Service::Bluetooth]),
    StatusItem::Network => ("bar network", &[Service::Network, Service::Process]),
    StatusItem::Sound => ("bar volume", &[Service::Audio, Service::Process]),
  };
  let Ok(mut source) = host.readings();

  Feed::start(name, services, move || source.status(item), host)
}

pub(super) fn initial(clock: String) -> Result<BarState, Never> {
  let readings = state::ALONG
    .into_iter()
    .map(|item| {
      let Ok(reading) = match item {
        StatusItem::Battery => reading::battery_charge(console_battery::Charge::default()),
        StatusItem::Bluetooth => reading::bluetooth(None),
        StatusItem::Network => reading::network(reading::Readings {
          devices: "",
          wifi: "",
        }),
        StatusItem::Sound => console_status_bar::retained::Volume::Unavailable.reading(),
      };

      (item, reading)
    })
    .collect();
  let Ok(bell) = notifications(Waiting::default());
  let Ok(music) = state::music(Paused::No, Playing::None);

  Ok(BarState {
    readings,
    bell,
    music,
    clock,
    workspaces: Vec::new(),
    front: None,
    panels: Default::default(),
    resources: ResourceReadings::default(),
  })
}

#[cfg(test)]
mod tests {
  use std::error::Error;
  use std::sync::mpsc::sync_channel;

  use console_operating_system_linux::latch::LocalWakeups;
  use rustix::event::{PollFd, PollFlags, Timespec, poll};

  use super::*;
  use crate::host::LocalHost;

  #[test]
  fn a_slow_read_leaves_other_feeds_live_and_coalesces_follow_up_work()
  -> Result<(), Box<dyn Error>> {
    let mut host = LocalHost::default();
    let bound = Duration::from_secs(2);
    let (begin, begun) = sync_channel(1);
    let (release, resume) = sync_channel(1);
    let mut call = 0_u32;
    let Ok(mut network) = Feed::start(
      "test bar network",
      &[Service::Network],
      move || {
        call = call.saturating_add(1);

        match call {
          1 => {
            let _test_may_have_ended = begin.try_send(());
            let _test_may_have_ended = resume.recv_timeout(bound);
          }
          0 | 2.. => {}
        }

        Ok(Sample {
          value: call,
          every: Some(bound),
        })
      },
      &mut host,
    );
    begun.recv_timeout(bound)?;

    let now = Duration::from_secs(10);

    for _ in 0..8 {
      assert_eq!(
        network.update(now, Membership::Included, &mut LocalWakeups),
        Ok(None)
      );
    }

    assert_eq!(network.due, None);

    let Ok(mut music) = Feed::start(
      "test bar music",
      &[Service::MediaPlayer],
      || {
        Ok(Sample {
          value: 10,
          every: None,
        })
      },
      &mut host,
    );
    wait_for_sample(&music)?;
    assert_eq!(
      music.update(now, Membership::Excluded, &mut LocalWakeups),
      Ok(Some(10))
    );

    release.try_send(())?;
    wait_for_sample(&network)?;
    assert_eq!(
      network.update(now, Membership::Excluded, &mut LocalWakeups),
      Ok(Some(1))
    );
    wait_for_sample(&network)?;
    assert_eq!(
      network.update(now, Membership::Excluded, &mut LocalWakeups),
      Ok(Some(2))
    );
    assert_eq!(network.due, Some(now.saturating_add(bound)));

    Ok(())
  }

  fn wait_for_sample(feed: &Feed<u32>) -> Result<(), Box<dyn Error>> {
    let Ok(descriptor) = feed.wake();
    let wake = descriptor.ok_or("the reading worker stopped")?;
    let mut watched = [PollFd::from_borrowed_fd(wake, PollFlags::IN)];
    let timeout = Timespec {
      tv_sec: 2,
      tv_nsec: 0,
    };

    match poll(&mut watched, Some(&timeout)) {
      Ok(1) => Ok(()),
      Ok(_) => Err(Box::from("the reading did not wake the bar")),
      Err(fault) => Err(Box::from(fault)),
    }
  }
}
