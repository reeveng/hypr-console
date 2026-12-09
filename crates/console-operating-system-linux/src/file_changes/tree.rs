//! Recursive watches recover their directory registrations after a lost queue or a move.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use console_core_directory_listing::Descend;
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_program_contract::FilePath;
use console_program_contract::file_changes::FileInvalidation;
use rustix::fs::FileType;
use rustix::fs::inotify::{ReadFlags, WatchFlags};
use rustix::io::Errno;
use std::io;

use crate::latch::{Ready, wait};
use crate::unix_stream::Transfer;

use super::{Notice, NoticeBuffer, Watcher, changed_path, next};

const MOST: u32 = 4096;

#[derive(Debug, PartialEq, Eq)]
pub enum Listening {
  Continue,
  Stop,
  Interrupted,
}

pub struct TreeWatch {
  folder: PathBuf,
  state: TreeState,
}

pub enum WatchRound {
  Retry,
  Finished,
  Interrupted,
}

impl TreeWatch {
  pub fn new(folder: PathBuf) -> Result<Self, Never> {
    let Ok(initial) = Tree::initialize(&(), None);

    Ok(Self {
      folder,
      state: initial.state,
    })
  }

  #[must_use]
  pub fn watch(
    stopped: BorrowedFd<'_>,
    tell: impl FnMut(FileInvalidation) -> io::Result<Listening>,
  ) -> impl crate::Effect<WatchRound, io::Error, Self> {
    move |tree: &mut Self| tree.watch_round(stopped, tell)
  }

  fn watch_round(
    &mut self,
    stopped: BorrowedFd<'_>,
    mut tell: impl FnMut(FileInvalidation) -> io::Result<Listening>,
  ) -> io::Result<WatchRound> {
    let (state, ended) = round(&self.folder, self.state, stopped, &mut tell)?;
    self.state = state;

    Ok(ended)
  }
}

#[derive(Clone, Copy)]
enum TreeState {
  Starting,
  Watching,
  Rearming,
}

enum TreeRequest {
  Registered,
  Overflow,
  TopologyChanged,
  Entry(PathBuf),
  Quiet,
}

enum TreeEffect {
  Publish(FileInvalidation),
}

impl EffectDependencies for TreeEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Events])
  }
}

struct Tree;

impl SingleEffectMachine for Tree {
  type Input = ();
  type State = TreeState;
  type Request = TreeRequest;
  type Effect = TreeEffect;

  fn initialize(
    _: &(),
    previous: Option<TreeState>,
  ) -> Result<SingleTransition<TreeState, TreeEffect>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(saved) => saved,
        None => TreeState::Starting,
      },
      effect: None,
    })
  }

  fn handle(
    state: TreeState,
    request: TreeRequest,
  ) -> Result<SingleTransition<TreeState, TreeEffect>, Never> {
    let (next, invalidation) = match request {
      TreeRequest::Overflow | TreeRequest::TopologyChanged => {
        (TreeState::Rearming, Some(FileInvalidation::Rescan))
      }
      TreeRequest::Registered => match state {
        TreeState::Rearming => (TreeState::Watching, Some(FileInvalidation::Rescan)),
        TreeState::Starting | TreeState::Watching => (TreeState::Watching, None),
      },
      TreeRequest::Entry(at) => (state, Some(FileInvalidation::Changed(FilePath::from(at)))),
      TreeRequest::Quiet => (state, None),
    };

    Ok(SingleTransition {
      state: next,
      effect: invalidation.map(TreeEffect::Publish),
    })
  }
}

fn deliver(
  effect: Option<TreeEffect>,
  tell: &mut impl FnMut(FileInvalidation) -> io::Result<Listening>,
) -> io::Result<Listening> {
  match effect {
    Some(TreeEffect::Publish(invalidation)) => tell(invalidation),
    None => Ok(Listening::Continue),
  }
}

fn round(
  folder: &Path,
  state: TreeState,
  stopped: BorrowedFd<'_>,
  tell: &mut impl FnMut(FileInvalidation) -> io::Result<Listening>,
) -> io::Result<(TreeState, WatchRound)> {
  let listening = match Watcher::open() {
    Ok(listening) => listening,
    Err(fault) => {
      console_core_logging::warn!("{} cannot be watched: {fault}", folder.display());

      return Ok((state, WatchRound::Retry));
    }
  };
  let mut watched = BTreeMap::new();
  let registration = added(&listening, folder, &mut watched, stopped)?;

  match registration {
    Transfer::Interrupted => return Ok((state, WatchRound::Interrupted)),
    Transfer::Complete(()) => {}
  }

  match watched.len() {
    0 => return Ok((TreeState::Rearming, WatchRound::Retry)),
    1.. => {}
  }

  let Ok(registered) = Tree::handle(state, TreeRequest::Registered);

  let action = deliver(registered.effect, tell)?;

  match action {
    Listening::Stop => return Ok((registered.state, WatchRound::Finished)),
    Listening::Interrupted => return Ok((registered.state, WatchRound::Interrupted)),
    Listening::Continue => {}
  }

  let mut room = [MaybeUninit::uninit(); 16 << 10];
  let Ok(started_reader) = listening.reader(&mut room);
  let watching = iterate(
    (started_reader, registered.state, watched, tell),
    |(mut reader, current, mut watches, publish)| {
      let (input, timeout) = match NoticeBuffer::from(reader.is_buffer_empty()) {
        NoticeBuffer::Empty => (Some(listening.0.as_fd()), None),
        NoticeBuffer::Buffered => (None, Some(Duration::ZERO)),
      };
      let ready = crate::latch::LocalWakeups::run(wait(stopped, input, timeout));

      match ready {
        Ok(Ready::Stopped) => return Ok(Step::Halt(Ok((current, WatchRound::Interrupted)))),
        Ok(Ready::Readable | Ready::Elapsed) => {}
        Err(fault) => return Ok(Step::Halt(Err(fault))),
      }

      let notice = match next(&mut reader) {
        Ok(notice) => notice,
        Err(Errno::INTR | Errno::AGAIN) => {
          return Ok(Step::Again((reader, current, watches, publish)));
        }
        Err(fault) => {
          console_core_logging::warn!("could not watch {}: {fault}", folder.display());

          return Ok(Step::Halt(Ok((TreeState::Rearming, WatchRound::Retry))));
        }
      };
      let request = match request(notice, &listening, &mut watches, stopped) {
        Ok(Transfer::Complete(request)) => request,
        Ok(Transfer::Interrupted) => {
          return Ok(Step::Halt(Ok((current, WatchRound::Interrupted))));
        }
        Err(fault) => return Ok(Step::Halt(Err(fault))),
      };
      let Ok(turn) = Tree::handle(current, request);

      match deliver(turn.effect, publish) {
        Ok(Listening::Stop) => return Ok(Step::Halt(Ok((turn.state, WatchRound::Finished)))),
        Ok(Listening::Continue) => {}
        Ok(Listening::Interrupted) => {
          return Ok(Step::Halt(Ok((turn.state, WatchRound::Interrupted))));
        }
        Err(fault) => return Ok(Step::Halt(Err(fault))),
      }

      Ok(match turn.state {
        TreeState::Rearming => Step::Halt(Ok((turn.state, WatchRound::Retry))),
        TreeState::Watching | TreeState::Starting => {
          Step::Again((reader, turn.state, watches, publish))
        }
      })
    },
  );

  match watching {
    Ok(round) => round,
    Err(Endless) => Ok((TreeState::Rearming, WatchRound::Retry)),
  }
}

fn request(
  notice: Notice,
  listening: &Watcher,
  watched: &mut BTreeMap<i32, PathBuf>,
  stopped: BorrowedFd<'_>,
) -> io::Result<Transfer<TreeRequest>> {
  let (directory, name, flags) = match notice {
    Notice::Overflow => return Ok(Transfer::Complete(TreeRequest::Overflow)),
    Notice::Ignored => return Ok(Transfer::Complete(TreeRequest::TopologyChanged)),
    Notice::Changed {
      directory,
      name,
      flags,
    } => (directory, name, flags),
  };
  let Ok(at) = match watched.get(&directory) {
    Some(within) => changed_path(within, name.as_deref()),
    None => return Ok(Transfer::Complete(TreeRequest::TopologyChanged)),
  };

  let request = match (
    flags.contains(ReadFlags::ISDIR),
    flags.intersects(ReadFlags::MOVE_SELF | ReadFlags::DELETE_SELF),
    flags.intersects(ReadFlags::DELETE | ReadFlags::MOVED_FROM),
    flags.contains(ReadFlags::CREATE),
    flags.contains(ReadFlags::MOVED_TO),
  ) {
    (_, true, _, _, _) | (true, _, true, _, _) => TreeRequest::TopologyChanged,
    (true, false, false, true, _) | (true, false, false, false, true) => {
      let added = added(listening, &at, watched, stopped)?;

      match added {
        Transfer::Complete(()) => TreeRequest::Entry(at),
        Transfer::Interrupted => return Ok(Transfer::Interrupted),
      }
    }
    (false, false, _, true, _) => TreeRequest::Quiet,
    (_, false, _, false, _) => TreeRequest::Entry(at),
  };

  Ok(Transfer::Complete(request))
}

fn added(
  listening: &Watcher,
  from: &Path,
  watched: &mut BTreeMap<i32, PathBuf>,
  stopped: BorrowedFd<'_>,
) -> io::Result<Transfer<()>> {
  let Ok(listing) = console_core_directory_listing::LocalDirectories::run(
    console_core_directory_listing::recursive(from, |path| {
      let Ok(shown) = shown(path);

      shown
    }),
  );
  let entries = std::iter::once(Ok(from.to_path_buf())).chain(listing);

  for entry in entries {
    match crate::latch::LocalWakeups::run(wait(stopped, None, Some(Duration::ZERO))) {
      Ok(Ready::Elapsed | Ready::Readable) => {}
      Ok(Ready::Stopped) => return Ok(Transfer::Interrupted),
      Err(fault) => return Err(fault),
    }

    let at = match entry {
      Ok(at) => at,
      Err(_unreadable) => continue,
    };
    let Ok(shown) = shown(&at);

    match (at == from, shown) {
      (true, _) => {}
      (false, Descend::Into) => {
        let kind = console_core_atomic_writes::LocalFiles::run(
          console_core_atomic_writes::filesystem::link_metadata(&at),
        )
        .map(|metadata| FileType::from_raw_mode(metadata.mode()));

        match kind {
          Ok(FileType::Directory) => {}
          Ok(
            FileType::RegularFile | FileType::Symlink | FileType::Fifo | FileType::Socket
            | FileType::CharacterDevice | FileType::BlockDevice | FileType::Unknown,
          ) => continue,
          Err(_unavailable) => continue,
        }
      }
      (false, Descend::Past) => continue,
    }

    let Ok(many) = fitted::<_, u32>(watched.len());

    match many.cmp(&MOST) {
      Ordering::Equal | Ordering::Greater => {
        console_core_logging::warn!(
          "{} has more than {MOST} folders under it, and what is deeper than that is not watched",
          from.display()
        );

        return Ok(Transfer::Complete(()));
      }
      Ordering::Less => {}
    }

    match listening.add(&at, WatchFlags::DONT_FOLLOW) {
      Ok(within) => {
        let _ = watched.insert(within, at);
      }
      Err(rustix::io::Errno::NOENT | rustix::io::Errno::NOTDIR) => {
        continue;
      }
      Err(fault) => {
        console_core_logging::warn!("could not watch {}: {fault}", at.display());
      }
    }
  }

  Ok(Transfer::Complete(()))
}

fn shown(path: &Path) -> Result<Descend, Never> {
  Ok(
    match path
      .file_name()
      .map(|name| name.as_encoded_bytes().first() == Some(&b'.'))
    {
      Some(true) => Descend::Past,
      Some(false) | None => Descend::Into,
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_atomic_replacement_names_the_destination() -> Result<(), Box<dyn std::error::Error>> {
    let root = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("tree-atomic-replacement"),
    )?;
    let folder = root.join("observed");
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_directory(&folder),
    )?;
    let staged = root.join("staged");
    let destination = folder.join("ready");
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &destination,
      b"old",
    ))?;
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &staged, b"new",
    ))?;
    let stop = crate::latch::LocalWakeups::run(crate::latch::pipe())?;
    let listening = Watcher::open()?;
    let mut watched = BTreeMap::new();
    let registered = added(&listening, &folder, &mut watched, stop.waiting.as_fd())?;
    assert!(matches!(registered, Transfer::Complete(())));

    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::filesystem::rename(
      staged,
      &destination,
    ))?;
    let mut room = [MaybeUninit::uninit(); 16 << 10];
    let Ok(mut reader) = listening.reader(&mut room);
    let notice = next(&mut reader)?;
    let transfer = request(notice, &listening, &mut watched, stop.waiting.as_fd())?;
    let at_destination = match transfer {
      Transfer::Complete(changed) => changed,
      Transfer::Interrupted => {
        return Err(Box::from(io::Error::from(io::ErrorKind::Interrupted)));
      }
    };
    let Ok(turn) = Tree::handle(TreeState::Watching, at_destination);
    assert!(matches!(
      turn.effect,
      Some(TreeEffect::Publish(FileInvalidation::Changed(path))) if path == FilePath::from(destination.as_path())
    ));

    Ok(())
  }

  #[test]
  fn an_overflow_invalidates_before_and_after_registering_again() {
    let Ok(started) = Tree::initialize(&(), None);
    let Ok(watching) = Tree::handle(started.state, TreeRequest::Registered);
    assert!(watching.effect.is_none());

    let Ok(lost) = Tree::handle(watching.state, TreeRequest::Overflow);
    assert!(matches!(
      lost.effect,
      Some(TreeEffect::Publish(FileInvalidation::Rescan))
    ));

    let Ok(restored) = Tree::handle(lost.state, TreeRequest::Registered);
    assert!(matches!(
      restored.effect,
      Some(TreeEffect::Publish(FileInvalidation::Rescan))
    ));
    assert!(matches!(restored.state, TreeState::Watching));
  }
}
