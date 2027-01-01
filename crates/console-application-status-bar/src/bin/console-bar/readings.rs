//! Status sources have independent workers and wake the bar when a sample arrives.
//! Timed reads are armed by completion so a slow source cannot keep polling the UI.
//! Turning off resource indicators lets an in-flight read finish before releasing its worker.
//!
//! Refresh owns outstanding reads. This machine owns only the next timed request.
//! A source change may request a coalesced read, even while timed polling is hidden.

use std::collections::BTreeSet;
use std::os::fd::BorrowedFd;

use console_core_never::Never;
use console_core_state_machine::deadline::{self, Deadline};
use console_core_state_machine::refresh::Activity;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, DurationArithmetic};
use console_operating_system::latch::Wakeups;
use console_operating_system_resource_usage::Usage;
use console_application_status_bar::notifications::{Waiting, notifications};
use console_application_status_bar::preferences::Visibility;
use console_application_status_bar::reading::{self, Reading, StatusItem};
use console_application_status_bar::resources::ResourceReadings;
use console_application_status_bar::showing::Filling;
use console_application_status_bar::state::{self, BarState, Paused, Playing};

use super::host::{Services, WorkerServices};
use super::surfaces::{Observer, Publish};
use super::{Woke, wakes, waking};
#[path = "readings/media.rs"]
mod media;
pub(super) use media::music;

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

type Timer = Deadline<Duration, RequestRead>;

struct Sampling;

#[derive(Clone, Copy, Debug)]
pub(super) enum Trigger {
  Changed,
  Poll,
  ReceiveOnly,
}

impl Trigger {
  fn for_source(woke: &BTreeSet<Woke>, source: &Woke) -> Result<Self, Never> {
    Ok(woke.get(source).map_or(Self::Poll, |_| Self::Changed))
  }
}

#[derive(Clone, Copy, Debug)]
enum Update {
  Wake(Trigger, Duration),
  Sample(Activity, Option<Duration>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RequestRead;

impl EffectDependencies for RequestRead {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

#[doc = "Owner = the reading feed owns its sampling deadline"]
#[doc = "Lifetime = 1 turn per feed event"]
#[doc = "Cost = 1 read request per wake"]
#[doc = "Failure = cancel scheduling while a read is in flight"]
#[doc = "Recovery = arm the next deadline from a new sample"]
#[doc = "Late events = ignore receive-only wakes and stopped timers"]
#[doc = "Authorize Initialize by feed driver -> none"]
#[doc = "Authorize Sample by sample reader -> none"]
#[doc = "Authorize Wake by feed poller -> RequestRead"]
impl SingleEffectMachine for Sampling {
  type Input = Activity;
  type State = Timer;
  type Request = Update;
  type Effect = RequestRead;

  fn initialize(
    input: &Activity,
    _: Option<Timer>,
  ) -> Result<SingleTransition<Timer, RequestRead>, Never> {
    Self::handle(Deadline::Idle, Update::Sample(*input, None))
  }

  fn handle(
    mut timer: Timer,
    request: Update,
  ) -> Result<SingleTransition<Timer, RequestRead>, Never> {
    let event = match request {
      Update::Sample(activity, at) => {
        let Ok(next) = sampled(activity, at);
        next
      }
      Update::Wake(Trigger::Poll, now) => deadline::Request::Poll(now),
      Update::Wake(Trigger::Changed, now) => {
        let Ok(_) = timer.observe(deadline::Request::Arm {
          at: now,
          work: RequestRead,
        });
        deadline::Request::Flush
      }
      Update::Wake(Trigger::ReceiveOnly, _) => {
        return Ok(SingleTransition {
          state: timer,
          effect: None,
        });
      }
    };

    Timer::handle(timer, event)
  }
}

fn sampled(
  activity: Activity,
  next: Option<Duration>,
) -> Result<deadline::Request<Duration, RequestRead>, Never> {
  Ok(match (activity, next) {
    (Activity::Stopped, _) => deadline::Request::Stop,
    (Activity::Idle, Some(at)) => deadline::Request::Arm {
      at,
      work: RequestRead,
    },
    (Activity::InFlight, _) | (Activity::Idle, None) => deadline::Request::Cancel,
  })
}

fn optional_worker<T: Send + 'static>(
  name: &'static str,
  services: &'static [Service],
  publish: Publish,
  mut read: impl FnMut() -> Result<T, Never> + Send + 'static,
  host: &mut impl WorkerServices,
) -> Result<Option<Observer<T>>, Never> {
  match Observer::start(name, services, publish, move || read().map(Some), host) {
    Ok(worker) => Ok(Some(worker)),
    Err(fault) => {
      console_core_logging::warn!("console-bar: starting {name}: {fault}");
      Ok(None)
    }
  }
}

struct Feed<T> {
  worker: Option<Observer<Sample<T>>>,
  sampling: Timer,
}

impl<T: Send + 'static> Feed<T> {
  fn start(
    name: &'static str,
    services: &'static [Service],
    read: impl FnMut() -> Result<Sample<T>, Never> + Send + 'static,
    host: &mut impl WorkerServices,
  ) -> Result<Self, Never> {
    let Ok(worker) = optional_worker(name, services, Publish::Each, read, host);

    let Ok(activity) = worker
      .as_ref()
      .map_or(Ok(Activity::Stopped), Observer::activity);
    let Ok(initial) = Sampling::initialize(&activity, None);

    Ok(Self {
      worker,
      sampling: initial.state,
    })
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
    trigger: Trigger,
    wakeups: &mut impl Wakeups,
  ) -> Result<Option<T>, Never> {
    let worker = match &mut self.worker {
      Some(worker) => worker,
      None => return Ok(None),
    };

    let Ok(request) = Sampling::apply_to(&mut self.sampling, Update::Wake(trigger, now));

    match request {
      Some(RequestRead) => {
        let Ok(()) = worker.refresh();
      }
      None => {}
    }

    let Ok(received) = worker.observed(wakeups);
    let Ok(activity) = worker.activity();
    self.sample(activity, received, now)
  }

  fn sample(
    &mut self,
    activity: Activity,
    received: Option<Sample<T>>,
    now: Duration,
  ) -> Result<Option<T>, Never> {
    let update = match (activity, &received) {
      (Activity::Stopped, _) => Update::Sample(Activity::Stopped, None),
      (_, Some(sample)) => {
        let next = sample.every.map(|interval| now.within_limits_add(interval));
        Update::Sample(activity, next)
      }
      (_, None) => return Ok(None),
    };
    let Ok(_) = Sampling::apply_to(&mut self.sampling, update);

    Ok(received.map(|sample| sample.value))
  }

  fn activity(&self) -> Result<Activity, Never> {
    match &self.worker {
      Some(worker) => worker.activity(),
      None => Ok(Activity::Stopped),
    }
  }
}

pub(super) struct Monitors {
  status: Vec<(Woke, Feed<Reading>)>,
  bell: media::Live,
  music: media::Live,
  progress: Feed<Filling>,
  resources: Option<Feed<ResourceReadings>>,
}

impl Monitors {
  pub(super) fn start(
    host: &mut impl Services,
    sources: &mut Vec<waking::Source>,
  ) -> std::io::Result<Self> {
    let mut status = Vec::new();

    for item in state::ALONG {
      let Ok(source) = wakes(item);
      let Ok(feed) = status_feed(item, host);
      status.push((source, feed));
    }

    let bell = media::Live::start(Woke::Notifications, sources, host)?;
    let music = media::Live::start(Woke::Player, sources, host)?;
    let Ok(mut updating) = host.readings();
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
      Visibility::Shown => {
        let Ok(deadline) = self.progress.sampling.due();
        deadline
      }
      Visibility::Hidden => None,
    };
    let resource_deadline = match resources {
      Visibility::Shown => {
        let Ok(deadline) = self
          .resources
          .as_ref()
          .map(|feed| feed.sampling.due())
          .transpose();
        deadline.flatten()
      }
      Visibility::Hidden => None,
    };

    Ok(
      self
        .status
        .iter()
        .flat_map(|(_, feed)| {
          let Ok(deadline) = feed.sampling.due();
          deadline
        })
        .chain(progress_deadline)
        .chain(resource_deadline)
        .copied()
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
      let Ok(trigger) = Trigger::for_source(woke, source);
      let Ok(sample) = feed.update(now, trigger, wakeups);

      match sample {
        Some(value) => *reading = value,
        None => {}
      }
    }

    let Ok(()) = self.bell.update(&mut held.bell, wakeups);
    self.music.update(&mut held.music, wakeups)
  }

  pub(super) fn progress(
    &mut self,
    now: Duration,
    changed: Trigger,
    visibility: Visibility,
    wakeups: &mut impl Wakeups,
  ) -> Result<Option<Filling>, Never> {
    let refresh = match (changed, visibility) {
      (Trigger::Poll, Visibility::Hidden) => Trigger::ReceiveOnly,
      (trigger, _) => trigger,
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
        let Ok(sample) = feed.update(now, Trigger::Poll, host.wakeups());

        let Ok(()) = Self::resources_for_feed(held, sample);
      }
      (Visibility::Hidden, Some(feed)) => {
        *held = ResourceReadings::default();
        let Ok(_discarded) = feed.update(now, Trigger::ReceiveOnly, host.wakeups());
        let Ok(activity) = feed.activity();

        let Ok(()) = self.resources_on_feed(activity);
      }
      (Visibility::Hidden, None) => {}
    }

    Ok(())
  }

  fn resources_for_feed(
    held: &mut ResourceReadings,
    sample: Option<ResourceReadings>,
  ) -> Result<(), Never> {
    match sample {
      Some(value) => *held = value,
      None => {}
    }

    Ok(())
  }

  fn resources_on_feed(&mut self, activity: Activity) -> Result<(), Never> {
    match activity {
      Activity::Idle | Activity::Stopped => self.resources = None,
      Activity::InFlight => {}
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
        StatusItem::Battery => reading::battery_charge(console_core_battery::Charge::default()),
        StatusItem::Bluetooth => reading::bluetooth(None),
        StatusItem::Network => reading::network(reading::Readings {
          devices: "",
          wifi: "",
        }),
        StatusItem::Sound => console_application_status_bar::retained::Volume::Unavailable.reading(),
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
  use console_core_arithmetic::WithinLimitsAdd;
  use std::error::Error;
  use std::sync::mpsc::sync_channel;

  use console_operating_system::latch::LocalWakeups;

  use super::*;
  use crate::host::LocalHost;

  const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);

  #[test]
  fn a_slow_read_leaves_other_feeds_live_and_coalesces_follow_up_work()
  -> Result<(), Box<dyn Error>> {
    let mut host = LocalHost::default();
    let (begin, begun) = sync_channel(1);
    let (release, resume) = sync_channel(1);
    let mut call = 0_u32;
    let Ok(mut network) = Feed::start(
      "test bar network",
      &[Service::Network],
      move || {
        call = call.within_limits_add(1);

        match call {
          1 => {
            let _test_may_have_ended = begin.try_send(());
            let _test_may_have_ended = resume.recv_timeout(SAMPLE_INTERVAL);
          }
          0 | 2.. => {}
        }

        Ok(Sample {
          value: call,
          every: Some(SAMPLE_INTERVAL),
        })
      },
      &mut host,
    );
    begun.recv_timeout(SAMPLE_INTERVAL)?;

    let now = Duration::from_secs(10);
    check_music_during_burst(&mut network, &mut host, now)?;
    release.try_send(())?;
    check_follow_up(&mut network, now)
  }

  fn check_follow_up(network: &mut Feed<u32>, now: Duration) -> Result<(), Box<dyn Error>> {
    wait_for_sample(network)?;
    assert_eq!(
      network.update(now, Trigger::Poll, &mut LocalWakeups),
      Ok(Some(1))
    );
    assert_eq!(network.sampling, Deadline::Idle);
    assert_eq!(network.activity(), Ok(Activity::InFlight));
    wait_for_sample(network)?;
    assert_eq!(
      network.update(now, Trigger::Poll, &mut LocalWakeups),
      Ok(Some(2))
    );
    assert_eq!(
      network.sampling,
      Deadline::Armed {
        at: now.within_limits_add(SAMPLE_INTERVAL),
        work: RequestRead
      }
    );

    Ok(())
  }

  fn check_music_during_burst(
    network: &mut Feed<u32>,
    host: &mut LocalHost,
    now: Duration,
  ) -> Result<(), Box<dyn Error>> {
    for _ in 0..8 {
      assert_eq!(
        network.update(now, Trigger::Changed, &mut LocalWakeups),
        Ok(None)
      );
    }

    assert_eq!(network.sampling, Deadline::Idle);

    let Ok(mut music) = Feed::start(
      "test bar music",
      &[Service::MediaPlayer],
      || {
        Ok(Sample {
          value: 10,
          every: None,
        })
      },
      host,
    );
    wait_for_sample(&music)?;
    assert_eq!(
      music.update(now, Trigger::Poll, &mut LocalWakeups),
      Ok(Some(10))
    );

    Ok(())
  }

  #[test]
  fn every_sampling_transition_matches_the_schedule() {
    use Deadline::{Idle, Stopped};
    use Trigger::{Changed, Poll, ReceiveOnly};
    use Update::{Sample, Wake};

    let due = Duration::from_secs(2);
    let later = Duration::from_secs(3);
    let scheduled = |at| Deadline::Armed {
      at,
      work: RequestRead,
    };
    let wait = (Idle, None);
    let armed = (scheduled(due), None);
    let rearm = (scheduled(later), None);
    let stop = (Stopped, None);
    let read = (Idle, Some(RequestRead));

    let states = [Idle, scheduled(due), Stopped];
    let rows = [
      (Wake(Changed, due), [&read, &read, &stop]),
      (Wake(ReceiveOnly, due), [&wait, &armed, &stop]),
      (Wake(Poll, Duration::ZERO), [&wait, &armed, &stop]),
      (Wake(Poll, due), [&wait, &read, &stop]),
      (Wake(Poll, later), [&wait, &read, &stop]),
      (Sample(Activity::Idle, Some(later)), [&rearm, &rearm, &stop]),
      (Sample(Activity::Idle, None), [&wait, &wait, &stop]),
      (
        Sample(Activity::InFlight, Some(later)),
        [&wait, &wait, &stop],
      ),
      (Sample(Activity::InFlight, None), [&wait, &wait, &stop]),
      (
        Sample(Activity::Stopped, Some(later)),
        [&stop, &stop, &stop],
      ),
      (Sample(Activity::Stopped, None), [&stop, &stop, &stop]),
    ];

    for (event, outcomes) in rows {
      for (initial, expected) in states.into_iter().zip(outcomes) {
        let Ok(next) = Sampling::handle(initial, event);
        assert_eq!(
          &(next.state, next.effect),
          expected,
          "{initial:?} + {event:?}"
        );
      }
    }
  }

  #[test]
  fn deadlines_fire_once_and_shutdown_discards_late_samples() {
    let at = Duration::from_secs(2);
    let mut timer = Deadline::Idle;
    let Ok(_) = Sampling::apply_to(&mut timer, Update::Sample(Activity::Idle, Some(at)));
    assert_eq!(
      Sampling::apply_to(&mut timer, Update::Wake(Trigger::Poll, Duration::ZERO)),
      Ok(None)
    );
    assert_eq!(
      Sampling::apply_to(&mut timer, Update::Wake(Trigger::ReceiveOnly, at)),
      Ok(None)
    );
    assert_eq!(
      Sampling::apply_to(&mut timer, Update::Wake(Trigger::Poll, at)),
      Ok(Some(RequestRead))
    );
    assert_eq!(
      Sampling::apply_to(&mut timer, Update::Wake(Trigger::Poll, at)),
      Ok(None)
    );
    let Ok(_) = Sampling::apply_to(&mut timer, Update::Sample(Activity::Stopped, None));
    let Ok(_) = Sampling::apply_to(&mut timer, Update::Sample(Activity::Idle, Some(at)));
    assert_eq!(
      Sampling::apply_to(&mut timer, Update::Wake(Trigger::Changed, at)),
      Ok(None)
    );
    assert_eq!(timer, Deadline::Stopped);
  }

  fn wait_for_sample(feed: &Feed<u32>) -> Result<(), Box<dyn Error>> {
    let Ok(descriptor) = feed.wake();
    let wake = descriptor.ok_or("the reading worker stopped")?;
    crate::wait_for_worker(wake, "the reading did not wake the bar")
  }
}
