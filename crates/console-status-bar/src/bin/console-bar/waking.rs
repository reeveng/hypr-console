use std::collections::BTreeSet;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use console_core_never::Never;
use console_events::again::{self, Worthwhile};
use console_events::subscription::{Delivery, Subscriptions};
use console_operating_system_linux::latch;
use console_program_contract::EventGroup;
use rustix::io::Errno;

use super::Woke;

pub(super) struct Source {
  from: Woke,
  reading: OwnedFd,
  _subscription: Subscriptions,
}

impl AsFd for Source {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.reading.as_fd()
  }
}

pub(super) fn subscribed(
  from: Woke,
  group: &EventGroup,
  worth: Worthwhile,
) -> io::Result<Source> {
  let pipe = latch::LocalWakeups::run(latch::pipe())?;
  let writer = pipe.saying;
  let Ok(subscription) = again::about_with(group, worth, move || match pulse(&writer) {
    Ok(()) => Delivery::Sent,
    Err(Errno::PIPE) => Delivery::Closed,
    Err(fault) => {
      console_core_logging::warn!("console-bar: could not signal a changed reading: {fault}");
      Delivery::Closed
    }
  });

  Ok(Source {
    from,
    reading: pipe.waiting,
    _subscription: subscription,
  })
}

pub(super) fn pulse(output: &File) -> rustix::io::Result<()> {
  for _ in 0..16 {
    match rustix::io::write(output, &[1]) {
      Ok(1) | Err(Errno::AGAIN) => return Ok(()),
      Ok(_short) => return Err(Errno::IO),
      Err(Errno::INTR) => continue,
      Err(fault) => return Err(fault),
    }
  }

  Err(Errno::INTR)
}

enum Reading {
  Different,
  Idle,
  Ended,
}

fn reading(one: &Source) -> Result<Reading, Never> {
  let mut incoming = [0; 4096];
  let mut pending = Reading::Idle;

  for _ in 0..16 {
    match rustix::io::read(&one.reading, &mut incoming) {
      Ok(0) => match pending {
        Reading::Different => return Ok(Reading::Different),
        Reading::Idle | Reading::Ended => return Ok(Reading::Ended),
      },
      Ok(_bytes) => pending = Reading::Different,
      Err(Errno::AGAIN) => return Ok(pending),
      Err(Errno::INTR) => continue,
      Err(fault) => {
        eprintln!("console-bar: {:?} wake source failed: {fault}", one.from);

        return Ok(Reading::Ended);
      }
    }
  }

  Ok(pending)
}

pub(super) fn take_woken(sources: &mut Vec<Source>) -> Result<BTreeSet<Woke>, Never> {
  let mut seen = BTreeSet::new();

  let mut ended = BTreeSet::new();

  for source in sources.iter() {
    let Ok(observed) = reading(source);

    match observed {
      Reading::Different => {
        seen.insert(source.from);
      }
      Reading::Idle => {}
      Reading::Ended => {
        ended.insert(source.from);
      }
    }
  }

  sources.retain(|source| !ended.contains(&source.from));

  Ok(seen)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_events::subscription::{LocalSubscriptions, connect_at};
  use std::path::Path;

  fn source(from: Woke, reading: OwnedFd) -> Result<Source, Never> {
    let Ok(subscriber) = LocalSubscriptions::run(connect_at(Path::new("unused"), &[]));
    let Ok((subscription, _events)) = subscriber.split();

    Ok(Source {
      from,
      reading,
      _subscription: subscription,
    })
  }

  #[test]
  fn a_full_wake_pipe_keeps_the_pending_signal_and_accepts_the_next_one()
  -> Result<(), Box<dyn std::error::Error>> {
    let pipe = latch::LocalWakeups::run(latch::pipe())?;
    let _capacity = rustix::pipe::fcntl_setpipe_size(&pipe.saying, 4096)?;
    let _filled = rustix::io::write(&pipe.saying, &[1; 4096])?;
    let Ok(sound) = source(Woke::Sound, pipe.waiting);
    let mut sources = vec![sound];

    pulse(&pipe.saying)?;
    let Ok(full) = take_woken(&mut sources);
    assert_eq!(full, BTreeSet::from([Woke::Sound]));
    pulse(&pipe.saying)?;
    let Ok(next) = take_woken(&mut sources);
    assert_eq!(next, BTreeSet::from([Woke::Sound]));

    Ok(())
  }

  #[test]
  fn repeated_wakes_coalesce_without_losing_another_source()
  -> Result<(), Box<dyn std::error::Error>> {
    let sound = latch::LocalWakeups::run(latch::pipe())?;
    let network = latch::LocalWakeups::run(latch::pipe())?;
    let Ok(sound_ready) = source(Woke::Sound, sound.waiting);
    let Ok(network_ready) = source(Woke::Network, network.waiting);
    let mut sources = vec![sound_ready, network_ready];
    let _sound = rustix::io::write(&sound.saying, &[1; 64])?;
    let _network = rustix::io::write(&network.saying, &[1])?;

    let Ok(seen) = take_woken(&mut sources);
    assert_eq!(seen, BTreeSet::from([Woke::Sound, Woke::Network]));

    drop(sound.saying);
    let Ok(quiet) = take_woken(&mut sources);
    assert!(quiet.is_empty());
    assert_eq!(sources.len(), 1);
    let _once_more = rustix::io::write(&network.saying, &[1])?;
    let Ok(later) = take_woken(&mut sources);
    assert_eq!(later, BTreeSet::from([Woke::Network]));

    Ok(())
  }
}
