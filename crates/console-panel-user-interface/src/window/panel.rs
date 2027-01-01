//! Adapter for panels whose UI loop cannot wait on additional descriptors.
//! The same typed recovery item owns deadlines, writes and receipts here
//! and in document windows. This thread only delivers updates and wakeups.

use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_state_machine::RecoveryRecord;
use console_operating_system::descriptor_wait::{Conditions, LocalPolling, Polling, WatchSource};
use console_operating_system::latch::{self, LocalWakeups};
use console_operating_system::recovery::{Participant, Recovery, Review};
use console_operating_system::run_shared;
use console_operating_system_workers::{LatestReceiver, LatestSender};
use console_program_lifetime::threads::{Cause, Exit, Fiber, LocalThreads};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;

enum Change<T> {
  Store(T),
  Clear,
}

pub struct PanelCheckpoint<T> {
  signal: File,
  next: LatestSender<Change<T>>,
}

struct Updates<T> {
  next: LatestReceiver<Change<T>>,
  changes: OwnedFd,
  stop: OwnedFd,
  endpoint: Option<Participant>,
}

pub struct PanelLifetime(Fiber<File, (), io::Error>);

impl PanelLifetime {
  pub fn finish(self) -> Result<(), Never> {
    match self.0.interrupt() {
      Exit::Success(()) => {}
      Exit::Failure(fault) => console_core_logging::warn!("closing panel recovery: {fault}"),
    }

    Ok(())
  }
}

impl<T: RecoveryRecord + Clone + Send + 'static> PanelCheckpoint<T> {
  pub fn open<State>(
    restore: impl Fn(&T) -> io::Result<State>,
  ) -> io::Result<(Self, PanelLifetime, Option<State>)> {
    let Ok(item) = Recovery::<T>::open();
    let Ok(endpoint) = register();
    Self::start(item, endpoint, restore)
  }

  fn start<State>(
    mut item: Recovery<T>,
    endpoint: Option<Participant>,
    restore: impl Fn(&T) -> io::Result<State>,
  ) -> io::Result<(Self, PanelLifetime, Option<State>)> {
    let previous = restore_panel(&mut item, restore)?;
    let stop = LocalWakeups::run(latch::pipe())?;
    let changes = LocalWakeups::run(latch::pipe())?;
    let Ok((sender, next)) = LatestSender::pair();
    let front = Self {
      signal: changes.saying,
      next: sender,
    };
    let updates = Updates {
      next,
      endpoint,
      changes: changes.waiting,
      stop: stop.waiting,
    };
    let lifetime = updates.start(stop.saying, item)?;

    Ok((front, lifetime, previous))
  }

  pub fn changed(&self, value: Option<T>) -> Result<(), Never> {
    let change = match value {
      Some(record) => Change::Store(record),
      None => Change::Clear,
    };
    let Ok(()) = self.next.replace(change);

    match run_shared(latch::offer(), &self.signal) {
      Ok(latch::Notification::Active) => {}
      Ok(latch::Notification::Closed) => console_core_logging::warn!("panel recovery stopped"),
      Err(fault) => console_core_logging::warn!("waking panel recovery: {fault}"),
    }

    Ok(())
  }
}

fn restore_panel<T: RecoveryRecord + Clone, State>(
  item: &mut Recovery<T>,
  restore: impl Fn(&T) -> io::Result<State>,
) -> io::Result<Option<State>> {
  let previous = std::cell::Cell::new(None);
  let _record = item.restore(|record, _| {
    let state = restore(record)?;
    previous.set(Some(state));
    Ok(Review::Open)
  })?;

  Ok(previous.into_inner())
}

fn register() -> Result<Option<Participant>, Never> {
  Ok(match Participant::register() {
    Ok(endpoint) => Some(endpoint),
    Err(fault) => {
      console_core_logging::warn!("panel checkpoint registration: {fault}");
      None
    }
  })
}

impl<T: RecoveryRecord + Clone> Updates<T> {
  fn start(self, signal: File, item: Recovery<T>) -> io::Result<PanelLifetime>
  where
    T: Send + 'static,
  {
    let worker = LocalThreads::run(Fiber::start(signal, move || match self.drive(item) {
      Ok(()) => Exit::Success(()),
      Err(fault) => Exit::Failure(Cause::Fail(fault)),
    }))?;
    Ok(PanelLifetime(worker))
  }

  fn drive(mut self, item: Recovery<T>) -> io::Result<()> {
    let result = iterate((item, &mut self), |(mut current, updates)| {
      let turn = updates.wait(&mut current);

      Ok(match turn {
        Ok(Conditions::EMPTY) => Step::Again((current, updates)),
        Ok(_) => Step::Halt(current.flush().map(|_| ())),
        Err(fault) => Step::Halt(Err(fault)),
      })
    });

    result.map_err(io::Error::other)?
  }

  fn wait(&mut self, item: &mut Recovery<T>) -> io::Result<Conditions> {
    let Ok(delay) = item.delay();
    let mut sources = vec![
      WatchSource::from((&self.stop, Conditions::READABLE)),
      WatchSource::from((&self.changes, Conditions::READABLE)),
    ];
    sources.extend(
      self
        .endpoint
        .iter()
        .map(|participant| WatchSource::from((participant, Conditions::READABLE))),
    );
    let _wake = LocalPolling.wait(&mut sources, delay)?;
    let stop = sources.first().ok_or(io::ErrorKind::InvalidInput)?;
    let Ok(()) = LocalWakeups::run(latch::drain(&self.changes));
    let Ok(update) = self.next.take();
    let Ok(()) = apply_update(item, update);

    match item.turn(self.endpoint.as_ref()) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("panel checkpoint failed: {fault}"),
    }

    Ok(stop.observed)
  }
}

fn apply_update<T: RecoveryRecord + Clone>(
  item: &mut Recovery<T>,
  update: Option<Change<T>>,
) -> Result<(), Never> {
  let value = match update {
    None => return Ok(()),
    Some(Change::Store(record)) => Some(record),
    Some(Change::Clear) => None,
  };

  match item.update(value) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("updating panel recovery: {fault}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use console_core_state_machine::{Decoder, Encoder, ParseError, RecoveryRecord, Serializable};
  use super::*;
  use console_operating_system_atomic_writes::filesystem::TemporaryPath;
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  #[derive(Clone, PartialEq, Eq)]
  struct Entry {
    pub value: u32,
  }

  impl RecoveryRecord for Entry {
    const APPLICATION: &'static str = "panel-test";
    const VERSION: u8 = 1;
  }

  impl Serializable for Entry {
    fn encode(&self, out: &mut Encoder) -> Result<(), Never> {
      let Ok(()) = self.value.encode(out);
      Ok(())
    }

    fn decode(input: &mut Decoder<'_>) -> Result<Self, ParseError> {
      let value = Serializable::decode(input)?;
      Ok(Self { value })
    }
  }

  #[test]
  fn closing_immediately_after_edit_or_clear_drains_the_latest_value()
  -> Result<(), Box<dyn std::error::Error>> {
    let path = LocalTemporaryDirectories::run(private("panel-recovery"))?;
    let Ok(root) = TemporaryPath::directory(path, |_, fault| {
      console_core_logging::warn!("cleaning panel recovery test: {fault}")
    });
    let reopen = || {
      let Ok(item) = Recovery::<Entry>::under(&root);
      PanelCheckpoint::start(item, None, |entry| Ok(entry.value))
    };
    let (writer, lifetime, previous) = reopen()?;
    assert_eq!(previous, None);

    for value in 1..=16 {
      let Ok(()) = writer.changed(Some(Entry { value }));
    }

    let Ok(()) = lifetime.finish();
    let (restored, next, saved) = reopen()?;
    assert_eq!(saved, Some(16));
    let Ok(()) = restored.changed(None);
    let Ok(()) = next.finish();
    let (_, last, cleared) = reopen()?;
    assert_eq!(cleared, None);
    let Ok(()) = last.finish();
    Ok(())
  }
}
