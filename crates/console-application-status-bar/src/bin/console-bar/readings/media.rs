//! Published observations replace the displayed value immediately. A query
//! belongs to startup or recovery. Drain its reply even if a newer publication
//! has already superseded it. The refresh machine coalesces overlapping queries.
use super::{
  Never, Observer, Paused, Playing, Publish, Reading, Readings, Service, Services, Waiting,
  Wakeups, Woke, notifications, state, waking,
};
use console_operating_system_workers::LatestReceiver;
use console_device_events_client::bus::{self, InboxUpdate, PlayerUpdate, Sound};
use console_device_events_client::subscription::Received;
use console_program_contract::EventGroup;
use std::{io, os::fd::BorrowedFd};

enum Update {
  Refresh,
  Current(Reading),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
  Query,
  Subscription,
}

pub(super) struct Live {
  pending: LatestReceiver<Update>,
  recovery: Option<Observer<Reading>>,
  source: Source,
}

impl Live {
  pub(super) fn start(
    from: Woke,
    sources: &mut Vec<waking::Source>,
    host: &mut impl Services,
  ) -> io::Result<Self> {
    let Ok(mut reader) = host.readings();
    let (source, pending, recovery) = match from {
      Woke::Notifications => {
        let (source, pending) = waking::observing(from, EventGroup::Notifications, inbox, host)?;
        let Ok(recovery) = super::optional_worker(
          "bar notifications",
          &[Service::FileSystem, Service::Notifications],
          Publish::Latest,
          move || reader.bell(),
          host,
        );
        (source, pending, recovery)
      }
      Woke::Player => {
        let (source, pending) = waking::observing(from, EventGroup::Player, player, host)?;
        let Ok(recovery) = super::optional_worker(
          "bar music",
          &[Service::MediaPlayer],
          Publish::Latest,
          move || reader.music(),
          host,
        );
        (source, pending, recovery)
      }
      _ => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
    };
    sources.push(source);
    Ok(Self {
      pending,
      recovery,
      source: Source::Query,
    })
  }

  pub(super) fn wake(&self) -> Result<Option<BorrowedFd<'_>>, Never> {
    self.recovery.as_ref().map_or(Ok(None), Observer::wake)
  }

  pub(super) fn update(
    &mut self,
    held: &mut Reading,
    wakeups: &mut impl Wakeups,
  ) -> Result<(), Never> {
    let Ok(next) = self.pending.take();
    match next {
      Some(Update::Current(value)) => {
        self.source = Source::Subscription;
        *held = value;
      }
      Some(Update::Refresh) => {
        self.source = Source::Query;
        if let Some(worker) = &mut self.recovery {
          let Ok(()) = worker.refresh();
        }
      }
      None => {}
    }
    let Some(worker) = &mut self.recovery else {
      return Ok(());
    };
    let Ok(reply) = worker.observed(wakeups);
    if let (Source::Query, Some(value)) = (self.source, reply) {
      *held = value;
    }
    Ok(())
  }
}

fn inbox(event: Received) -> Result<Option<Update>, Never> {
  let update = match event {
    Received::Connected => InboxUpdate::Refresh,
    Received::Event(change) => bus::inbox_update(&change.text)?,
  };
  Ok(match update {
    InboxUpdate::Summary(summary) => {
      Some(Update::Current(notifications(Waiting::from(summary))?))
    }
    InboxUpdate::Refresh => Some(Update::Refresh),
    InboxUpdate::Ignore => None,
  })
}

fn player(event: Received) -> Result<Option<Update>, Never> {
  let update = match event {
    Received::Connected => PlayerUpdate::Refresh,
    Received::Event(change) => bus::player_update(&change.text)?,
  };
  Ok(match update {
    PlayerUpdate::Playback(playing) => Some(Update::Current(music(playing.sound)?)),
    PlayerUpdate::Refresh => Some(Update::Refresh),
    PlayerUpdate::Position | PlayerUpdate::Ignore => None,
  })
}

pub(in super::super) fn music(sound: Sound) -> Result<Reading, Never> {
  match sound {
    Sound::Stopped => state::music(Paused::No, Playing::None),
    Sound::Playing => state::music(Paused::No, Playing::Some),
    Sound::Paused => state::music(Paused::Yes, Playing::Some),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_workers::LatestSender;
  use console_operating_system::latch::LocalWakeups;
  use console_program_contract::Change;

  #[test]
  fn worker_refusal_keeps_the_subscription_live() {
    let Ok((send, pending)) = LatestSender::pair();
    let mut feed = Live {
      pending,
      recovery: None,
      source: Source::Query,
    };
    assert!(matches!(feed.wake(), Ok(None)));
    let Ok(mut held) = music(Sound::Stopped);
    let Ok(()) = send.replace(Update::Refresh);
    let Ok(()) = feed.update(&mut held, &mut LocalWakeups);
    let Ok(current) = music(Sound::Playing);
    let Ok(()) = send.replace(Update::Current(current.clone()));
    let Ok(()) = feed.update(&mut held, &mut LocalWakeups);
    assert_eq!(held, current);
  }

  #[test]
  fn a_late_query_cannot_replace_a_newer_publication() -> Result<(), Box<dyn std::error::Error>> {
    let mut host = crate::host::LocalHost::default();
    let recovery = Observer::start(
      "test admission",
      &[Service::MediaPlayer],
      Publish::Latest,
      || music(Sound::Stopped).map(Some),
      &mut host,
    )?;
    let Ok((send, pending)) = LatestSender::pair();
    let mut feed = Live {
      pending,
      recovery: Some(recovery),
      source: Source::Query,
    };
    let Ok(wake) = feed.wake();
    crate::wait_for_worker(wake.ok_or("no worker")?, "no admission reply")?;
    let Ok(mut held) = music(Sound::Stopped);
    let Ok(current) = music(Sound::Playing);
    let Ok(()) = send.replace(Update::Current(current.clone()));
    let Ok(()) = feed.update(&mut held, &mut LocalWakeups);
    assert_eq!(held, current);
    let Ok(()) = send.replace(Update::Refresh);
    let Ok(()) = feed.update(&mut held, &mut LocalWakeups);
    if held == current {
      let Ok(wake) = feed.wake();
      crate::wait_for_worker(wake.ok_or("no worker")?, "no recovery reply")?;
      let Ok(()) = feed.update(&mut held, &mut LocalWakeups);
    }
    assert_eq!(Ok(held), music(Sound::Stopped));
    Ok(())
  }

  #[test]
  fn ordinary_updates_provide_readings_and_clock_ticks_are_ignored() {
    let Ok(text) = bus::Playback {
      sound: Sound::Paused,
      ..Default::default()
    }
    .encoded();
    let song = |text| {
      Received::Event(Change {
        event_group: EventGroup::Player,
        text,
      })
    };
    assert!(matches!(player(song(text)), Ok(Some(Update::Current(_)))));
    assert!(matches!(
      player(song(bus::POSITION_CHANGED.into())),
      Ok(None)
    ));
    let Ok(text) = bus::InboxSummary {
      waiting: 1,
      critical: true,
      quiet: false,
    }
    .encoded();
    assert!(matches!(
      inbox(Received::Event(Change {
        event_group: EventGroup::Notifications,
        text
      })),
      Ok(Some(Update::Current(_)))
    ));
    assert!(matches!(
      inbox(Received::Connected),
      Ok(Some(Update::Refresh))
    ));
    assert!(matches!(
      player(Received::Connected),
      Ok(Some(Update::Refresh))
    ));
  }
}
