//! Host providers used while the relay owns its listening socket.

use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;
use console_operating_system_waiting::clock::Instant;

use console_operating_system_atomic_writes::{LocalFiles, filesystem, filesystem::FileSystem};
use console_core_effect_hosted::{Clock, LiveClock};
use console_core_never::Never;
use console_core_time::{Duration, MonotonicClock};
use console_operating_system::descriptor_wait::{LocalPolling, Polling, Wake};
use console_operating_system::latch::{LocalWakeups, Wakeups};
use console_operating_system::unix_stream::{Connector, Listeners, LocalSocket};
use console_operating_system::{Effect, files, run_shared};
use console_operating_system_descriptors::WatchSource;
use console_operating_system_waiting::clock::SystemMonotonicClock;

pub trait Host: Polling {
  type Sockets: Connector + Listeners;
  type Files: FileSystem;
  type Wakeups: Wakeups;
  type Clock: Clock;
  type Monotonic: MonotonicClock<Instant = Instant>;

  fn sockets(&mut self) -> &mut Self::Sockets;

  fn files(&mut self) -> &mut Self::Files;

  fn wakeups(&mut self) -> &mut Self::Wakeups;

  fn clock(&mut self) -> Result<Self::Clock, Never>;

  fn monotonic(&self) -> &Self::Monotonic;

  fn open_lock(&mut self, path: &Path) -> io::Result<File>;

  fn claim_lock(&mut self, lock: &File) -> io::Result<()>;
}

pub struct LocalRelay {
  sockets: LocalSocket,
  files: LocalFiles,
  wakeups: LocalWakeups,
}

impl Default for LocalRelay {
  fn default() -> Self {
    Self {
      sockets: LocalSocket,
      files: LocalFiles,
      wakeups: LocalWakeups,
    }
  }
}

impl LocalRelay {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Polling for LocalRelay {
  fn wait(
    &mut self,
    descriptors: &mut [WatchSource<'_>],
    timeout: Option<Duration>,
  ) -> io::Result<Wake> {
    LocalPolling.wait(descriptors, timeout)
  }
}

impl Host for LocalRelay {
  type Sockets = LocalSocket;
  type Files = LocalFiles;
  type Wakeups = LocalWakeups;
  type Clock = LiveClock;
  type Monotonic = SystemMonotonicClock;

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn wakeups(&mut self) -> &mut Self::Wakeups {
    &mut self.wakeups
  }

  fn clock(&mut self) -> Result<Self::Clock, Never> {
    LiveClock::started()
  }

  fn monotonic(&self) -> &Self::Monotonic {
    &SystemMonotonicClock
  }

  fn open_lock(&mut self, path: &Path) -> io::Result<File> {
    files::open_nonblocking_lock_file(path).run(&mut self.files)
  }

  fn claim_lock(&mut self, lock: &File) -> io::Result<()> {
    match run_shared(filesystem::try_lock(), lock) {
      Ok(()) => Ok(()),
      Err(TryLockError::WouldBlock) => Err(io::Error::from(io::ErrorKind::AddrInUse)),
      Err(TryLockError::Error(fault)) => Err(fault),
    }
  }
}
