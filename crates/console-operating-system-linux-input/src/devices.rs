//! Every event node, and the ones plugged in after the program started.
//!
//! At boot a pad can be enumerated after the unit that wants it, so
//! `/dev/input` is watched and a node that appears is opened; one that stops
//! answering is dropped. What waits is `poll` over all of them and over one
//! more descriptor the caller hands in, which is how the greeter hears the
//! login window and a press in the same wait. Nothing a person does arrives on
//! a schedule, so a wait with no patience lasts until something is pressed; a
//! caller drawing something that moves on its own -- the greeter's clock --
//! hands in how long until it moves, and a wait that runs out wakes with
//! nothing in it. A node that is a touchscreen is asked its axes when it is
//! opened, and a finger on it wakes the wait the way a press does.

use console_core_time::Duration;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};

use console_core_iteration::{Reject, Step};
use console_core_logging::warn;
use console_core_never::Never;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::WatchFlags;

use crate::EMPTY_BATCH;
use crate::device::{Device, INPUT};
use crate::directory::{InputDirectory, ReadMode};
use crate::hotplug::watch_directory;
use crate::kernel::AbsInfo;
use console_input_event_devices::presses::{ButtonPress, decode_presses};
use console_input_event_devices::touches::{ScreenTouch, Span, Touchscreen};
use console_input_event_devices::{AbsoluteAxisCode, KeyCode, PropType};

struct Node {
  path: PathBuf,
  file: File,
  screen: Option<Touchscreen>,
}

pub struct Devices {
  directory: InputDirectory,
  told: File,
  held: Vec<Node>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ready {
  Yes,
  No,
}

impl From<bool> for Ready {
  fn from(ready: bool) -> Self {
    match ready {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Woke {
  pub presses: Vec<ButtonPress>,
  pub touches: Vec<ScreenTouch>,
  pub also: Ready,
}

impl Devices {
  #[must_use = "this effect does nothing until it is run"]
  pub fn open<ServiceProvider: crate::Service>()
  -> impl crate::Effect<Devices, io::Error, ServiceProvider> {
    ServiceProvider::watch
  }

  pub(super) fn watch() -> io::Result<Devices> {
    let directory = InputDirectory::grant()?;
    let notification =
      watch_directory(Path::new(INPUT), WatchFlags::CREATE | WatchFlags::ATTRIB)?;
    let told = File::from(notification);

    let mut devices = Devices {
      directory,
      told,
      held: Vec::new(),
    };
    let Ok(()) = devices.open_all();

    Ok(devices)
  }

  fn open_all(&mut self) -> Result<(), Never> {
    let names = match self.directory.nodes() {
      Ok(names) => names,
      Err(why) => {
        warn!("cannot list {INPUT}: {why}");

        return Ok(());
      }
    };
    let known: HashSet<PathBuf> = self.held.iter().map(|device| device.path.clone()).collect();

    let candidates = names.into_iter().map(|name| {
      let path = Path::new(INPUT).join(&name);
      (name, path)
    });

    for (name, path) in candidates.reject(|(_, path)| known.contains(path)) {
      match self
        .directory
        .read_node(name.as_ref(), ReadMode::Nonblocking)
      {
        Ok(file) => {
          let Ok(screen) = screen(&path, &file);
          self.held.push(Node { path, file, screen });
        }
        Err(why) => warn!("cannot open {}: {why}", path.display()),
      }
    }

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "Devices::open creates the inotify descriptor with NONBLOCK, so draining an empty queue returns immediately"
    )
  )]
  fn drain(&mut self) -> Result<(), Never> {
    let _drained =
      console_core_iteration::iterate((&mut self.told, [0_u8; 4096]), |(told, mut buffer)| {
        Ok(match told.read(&mut buffer) {
          Ok(0) => Step::Halt(()),
          Err(_the_read_failed) => Step::Halt(()),
          Ok(_) => Step::Again((told, buffer)),
        })
      });

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wait(
    also: Option<BorrowedFd<'_>>,
    patience: Option<Duration>,
  ) -> impl crate::Effect<Woke, io::Error, Self> {
    move |devices: &mut Self| devices.wait_for_input(also, patience)
  }

  fn wait_for_input(
    &mut self,
    also: Option<BorrowedFd<'_>>,
    patience: Option<Duration>,
  ) -> io::Result<Woke> {
    let ended = console_core_iteration::iterate(self, |devices| {
      Ok(match devices.waited(also, patience) {
        Ok(Some(woke)) => Step::Halt(Ok(woke)),
        Ok(None) => Step::Again(devices),
        Err(fault) => Step::Halt(Err(fault)),
      })
    });

    match ended {
      Ok(woke) => woke,
      Err(endless) => Err(io::Error::other(endless)),
    }
  }

  fn waited(
    &mut self,
    also: Option<BorrowedFd<'_>>,
    patience: Option<Duration>,
  ) -> io::Result<Option<Woke>> {
    let (timed_out, plugged, also_ready, readable) = {
      let mut waiting = vec![PollFd::new(&self.told, PollFlags::IN)];
      waiting.extend(also.map(|fd| PollFd::from_borrowed_fd(fd, PollFlags::IN)));
      waiting.extend(
        self
          .held
          .iter()
          .map(|device| PollFd::new(&device.file, PollFlags::IN)),
      );
      let timeout = patience
        .map(|duration| {
          let milliseconds = duration
            .as_millis()
            .min(u128::from(i32::MAX.unsigned_abs()));
          let Ok(milliseconds_2) = console_core_number_conversion::fitted::<_, u64>(milliseconds);
          Timespec::try_from(Duration::from_millis(milliseconds_2))
        })
        .transpose()
        .map_err(io::Error::other)?;
      let timed_out = poll(&mut waiting, timeout.as_ref()).map(|ready| ready == 0)?;
      let mut waiting_2 = waiting.into_iter();
      let plugged = Ready::from(waiting_2.next().is_some_and(|fd| !fd.revents().is_empty()));
      let Ok(also_ready) = Self::waited_also_ready(also, &mut waiting_2);
      let readable = (0..)
        .zip(waiting_2)
        .flat_map(|(index, fd)| (!fd.revents().is_empty()).then_some(index))
        .collect();

      (timed_out, plugged, also_ready, readable)
    };

    match (timed_out, patience) {
      (true, Some(_)) => {
        return Ok(Some(Woke {
          presses: Vec::new(),
          touches: Vec::new(),
          also: Ready::No,
        }));
      }
      (false, _) | (true, None) => {}
    }

    self.waited_with_readable(plugged, also_ready, &readable)
  }

  fn waited_also_ready(
    also: Option<BorrowedFd<'_>>,
    waiting_2: &mut std::vec::IntoIter<PollFd<'_>>,
  ) -> core::result::Result<Ready, Never> {
    let also_poll = match also {
      Some(_descriptor) => waiting_2.next(),
      None => None,
    };
    Ok(Ready::from(
      also_poll.is_some_and(|fd| !fd.revents().is_empty()),
    ))
  }

  fn waited_with_readable(
    &mut self,
    plugged: Ready,
    also_ready: Ready,
    readable: &HashSet<u32>,
  ) -> io::Result<Option<Woke>> {
    let Ok((presses, touches)) = self.read(readable);

    match plugged {
      Ready::Yes => {
        let Ok(()) = self.drain();
        let Ok(()) = self.open_all();
      }
      Ready::No => {}
    }

    Ok(match (presses.is_empty(), touches.is_empty(), also_ready) {
      (true, true, Ready::No) => None,
      (false, _, _) | (_, false, _) | (true, true, Ready::Yes) => Some(Woke {
        presses,
        touches,
        also: also_ready,
      }),
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the hotplug reader opens every Node with O_NONBLOCK, so a readiness race cannot block read"
    )
  )]
  fn read(
    &mut self,
    readable: &HashSet<u32>,
  ) -> Result<(Vec<ButtonPress>, Vec<ScreenTouch>), Never> {
    let mut presses = Vec::new();
    let mut touches = Vec::new();
    let mut kept = Vec::new();
    let mut buffer = EMPTY_BATCH;

    for (at, mut device) in (0..).zip(std::mem::take(&mut self.held)) {
      match Ready::from(readable.contains(&at)) {
        Ready::Yes => {}
        Ready::No => {
          kept.push(device);
          continue;
        }
      }

      let report = match device.file.read(&mut buffer) {
        Ok(0) => continue,
        Ok(count) => buffer.get(..count),
        Err(why) => {
          let transient = [io::ErrorKind::WouldBlock, io::ErrorKind::Interrupted];

          match (!transient.contains(&why.kind())).then_some(why) {
            Some(fault) => warn!("{} went away: {fault}", device.path.display()),
            None => kept.push(device),
          }

          continue;
        }
      };
      let bytes = match report {
        Some(bytes) => bytes,
        None => {
          warn!(
            "{} returned more bytes than its input buffer",
            device.path.display()
          );
          continue;
        }
      };
      let Ok(heard) = decode_presses(bytes);
      presses.extend(heard);

      match device.screen.as_mut() {
        Some(screen) => {
          let Ok(felt) = screen.decode(bytes);
          touches.extend(felt);
        }
        None => {}
      }

      kept.push(device);
    }

    self.held = kept;

    Ok((presses, touches))
  }
}

fn screen(path: &Path, file: &File) -> Result<Option<Touchscreen>, Never> {
  match file
    .try_clone()
    .and_then(|copy| Device::describe(path, copy))
  {
    Ok(device) => touchscreen(&device),
    Err(why) => {
      warn!("cannot ask {} what it is: {why}", path.display());

      Ok(None)
    }
  }
}

fn touchscreen(device: &Device) -> Result<Option<Touchscreen>, Never> {
  let direct = device.properties.contains(&PropType::DIRECT);
  let touches = device.keys.contains(&KeyCode::BTN_TOUCH);

  match (direct, touches) {
    (true, true) => {}
    (false, _) | (true, false) => return Ok(None),
  }

  touchscreen_axes(device)
}

fn touchscreen_axes(device: &Device) -> Result<Option<Touchscreen>, Never> {
  let axes = match crate::run_shared(Device::absolute(), device) {
    Ok(axes) => axes,
    Err(_no_absolute_axes) => return Ok(None),
  };
  let span_of = |wanted: AbsoluteAxisCode| {
    axes
      .iter()
      .find(|(axis, _)| *axis == wanted)
      .map(|(_, info)| {
        let Ok(span) = span(info);

        span
      })
  };

  Ok(
    match (
      span_of(AbsoluteAxisCode::ABS_X),
      span_of(AbsoluteAxisCode::ABS_Y),
    ) {
      (Some(across), Some(down)) => {
        let Ok(screen) = Touchscreen::new(across, down);

        Some(screen)
      }
      (Some(_), None) | (None, _) => None,
    },
  )
}

fn span(info: &AbsInfo) -> Result<Span, Never> {
  Ok(Span {
    least: info.minimum,
    most: info.maximum,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use rustix::pipe::{PipeFlags, pipe_with};

  #[test]
  fn a_readiness_race_keeps_the_node_until_it_reaches_eof() -> io::Result<()> {
    let flags = PipeFlags::CLOEXEC | PipeFlags::NONBLOCK;
    let (notified, _notifying) = pipe_with(flags)?;
    let (read_end, write_end) = pipe_with(flags)?;
    let base = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("console-input-ready"),
    )
    .map_err(io::Error::other)?;
    let directory = InputDirectory::at(&base)?;
    let mut devices = Devices {
      directory,
      told: File::from(notified),
      held: vec![Node {
        path: PathBuf::from("event0"),
        file: File::from(read_end),
        screen: None,
      }],
    };
    let readable = HashSet::from([0]);

    let Ok((presses, touches)) = devices.read(&readable);
    assert!(presses.is_empty());
    assert!(touches.is_empty());
    assert_eq!(devices.held.len(), 1);

    drop(write_end);
    let Ok((after_presses, after_touches)) = devices.read(&readable);
    assert!(after_presses.is_empty());
    assert!(after_touches.is_empty());
    assert!(devices.held.is_empty());

    Ok(())
  }
}
