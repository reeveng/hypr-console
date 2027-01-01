//! A readiness stream for shell clients to refresh their typed queries.

use std::cmp::Ordering;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use console_compositor_core::session::Protection;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_operating_system::unix_stream::{self, Listeners, Mode};
use console_operating_system::{Effect, run_shared};
use console_operating_system_atomic_writes::filesystem::FileSystem;

use crate::host::BoundPath;
use console_compositor_wayland_desktop::desktop::{Desktop, LayerSnapshot, WorkspaceSnapshot};

const CLIENT_LIMIT: u32 = 32;
const ACCEPT_LIMIT: u8 = 8;
const SHELL_CHANGED_V1: &[u8] = &[1];

#[derive(Eq, PartialEq)]
struct ShellState {
  workspaces: Vec<WorkspaceSnapshot>,
  layers: Vec<LayerSnapshot>,
  outputs: Vec<console_compositor_wayland_desktop::desktop::output::OutputSnapshot>,
  properties: u64,
  protection: Protection,
}

pub struct Events<Files: FileSystem> {
  listener: UnixListener,
  _path: BoundPath<Files>,
  subscribers: Subscribers,
}

#[derive(Default)]
enum Subscribers {
  #[default]
  Empty,
  Active(WatchList),
}

struct WatchList {
  snapshot: ShellState,
  peers: Vec<UnixStream>,
}

#[derive(PartialEq, Eq)]
enum Connection {
  Open,
  Closed,
}

pub fn path(control: &Path) -> Result<PathBuf, Never> {
  Ok(control.with_extension("events"))
}

impl<Files: FileSystem> Events<Files> {
  pub fn bind(at: PathBuf, files: Files, listeners: &mut impl Listeners) -> io::Result<Self> {
    let listener = unix_stream::bind(&at).run(listeners)?;
    let Ok(bound) = BoundPath::new(at, files);
    unix_stream::listener_mode(&listener, Mode::Nonblocking).run(listeners)?;

    Ok(Self {
      listener,
      _path: bound,
      subscribers: Subscribers::Empty,
    })
  }

  pub fn publish(&mut self, desktop: &Desktop) -> Result<(), Never> {
    let Ok(updated) = std::mem::take(&mut self.subscribers).publish(desktop);
    self.subscribers = updated;

    Ok(())
  }

  pub fn accept(&mut self, desktop: &Desktop, listeners: &mut impl Listeners) -> io::Result<()> {
    for _slot in 0..ACCEPT_LIMIT {
      let (stream, _peer) = match unix_stream::accept(&self.listener).run(listeners) {
        Ok(peer) => peer,
        Err(fault) => match (
          fault.kind().cmp(&io::ErrorKind::WouldBlock),
          fault.kind().cmp(&io::ErrorKind::Interrupted),
        ) {
          (Ordering::Equal, _) => return Ok(()),
          (_, Ordering::Equal) => continue,
          (Ordering::Less | Ordering::Greater, Ordering::Less | Ordering::Greater) => {
            return Err(fault);
          }
        },
      };
      let Ok(remaining) = self.accept_slot();

      match remaining.cmp(&CLIENT_LIMIT) {
        Ordering::Less => {}
        Ordering::Equal | Ordering::Greater => continue,
      }

      run_shared(unix_stream::stream_mode(Mode::Nonblocking), &stream)?;
      let Ok(connection) = notify(&stream);

      match connection {
        Connection::Open => {
          let Ok(()) = self.subscribers.add(stream, desktop);
        }
        Connection::Closed => {}
      }
    }

    Ok(())
  }

  fn accept_slot(&mut self) -> Result<u32, Never> {
    let Ok(size) = self.subscribers.count();

    match size.cmp(&CLIENT_LIMIT) {
      Ordering::Less => {}
      Ordering::Equal | Ordering::Greater => {
        let Ok(pruned) = std::mem::take(&mut self.subscribers).prune();
        self.subscribers = pruned;
      }
    }

    self.subscribers.count()
  }
}

impl Subscribers {
  fn count(&self) -> Result<u32, Never> {
    match self {
      Self::Empty => Ok(0),
      Self::Active(watches) => fitted(watches.peers.len()),
    }
  }

  fn publish(self, desktop: &Desktop) -> Result<Self, Never> {
    let mut list = match self {
      Self::Empty => return Ok(Self::Empty),
      Self::Active(list) => list,
    };
    let Ok(snapshot) = ShellState::read(desktop);

    match Equality::from(list.snapshot == snapshot) {
      Equality::Equal => Ok(Self::Active(list)),
      Equality::Unequal => {
        list.snapshot = snapshot;
        list.retain(notify)
      }
    }
  }

  fn prune(self) -> Result<Self, Never> {
    match self {
      Self::Empty => Ok(Self::Empty),
      Self::Active(list) => list.retain(open),
    }
  }

  fn add(&mut self, stream: UnixStream, desktop: &Desktop) -> Result<(), Never> {
    match self {
      Self::Empty => {
        let Ok(snapshot) = ShellState::read(desktop);
        *self = Self::Active(WatchList {
          snapshot,
          peers: vec![stream],
        });
      }
      Self::Active(list) => list.peers.push(stream),
    }

    Ok(())
  }
}

impl WatchList {
  fn retain(
    mut self,
    check: fn(&UnixStream) -> Result<Connection, Never>,
  ) -> Result<Subscribers, Never> {
    self
      .peers
      .retain(|stream| check(stream) == Ok(Connection::Open));

    Ok(match self.peers.as_slice() {
      [] => Subscribers::Empty,
      [_, ..] => Subscribers::Active(self),
    })
  }
}

impl ShellState {
  fn read(desktop: &Desktop) -> Result<Self, Never> {
    let Ok(workspaces) = desktop.workspace_snapshots();
    let Ok(layers) = desktop.layer_snapshots();
    let Ok(protection) = desktop.session_protection();

    let Ok(outputs) = desktop.output_snapshots();
    let Ok(properties) = desktop.property_revision();
    Ok(Self {
      outputs,
      properties,
      workspaces,
      layers,
      protection,
    })
  }
}

impl<Files: FileSystem> AsFd for Events<Files> {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.listener.as_fd()
  }
}

fn open(stream: &UnixStream) -> Result<Connection, Never> {
  let mut incoming = [0; 1];

  Ok(
    match run_shared(unix_stream::read_available(&mut incoming), stream) {
      Ok(_closed_or_unexpected_input) => Connection::Closed,
      Err(fault) => match Equality::from(matches!(
        fault.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted,
      )) {
        Equality::Equal => Connection::Open,
        Equality::Unequal => Connection::Closed,
      },
    },
  )
}

fn notify(stream: &UnixStream) -> Result<Connection, Never> {
  Ok(
    match run_shared(unix_stream::write_available(SHELL_CHANGED_V1), stream) {
      Ok(()) => Connection::Open,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
        Ordering::Equal => Connection::Open,
        Ordering::Less | Ordering::Greater => Connection::Closed,
      },
    },
  )
}
