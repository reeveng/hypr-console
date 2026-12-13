#![forbid(unsafe_code)]

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use console_browser_renderer::{Effect, LocalRenderer, Packet, RendererChannel};
use console_core_never::Never;
use console_core_web_engine::{Request, encoded_request};
use console_operating_system_process_supervision_local::{Forked, forked};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_setfl};
use rustix::net::{AddressFamily, SocketFlags, SocketType, socketpair};

use crate::downloads::{self, Staging};

pub(crate) enum PoolConnection {
  Open,
  Closed,
}

impl From<bool> for PoolConnection {
  fn from(closed: bool) -> Self {
    match closed {
      true => Self::Closed,
      false => Self::Open,
    }
  }
}

pub(crate) trait RendererProcesses: RendererChannel {
  fn channel(&mut self) -> io::Result<(OwnedFd, OwnedFd)>;

  fn spawn(&mut self, command: &mut Command) -> io::Result<Forked>;

  fn connection(&mut self, channel: &OwnedFd) -> io::Result<PoolConnection>;

  fn temporary_profile(&mut self) -> io::Result<PathBuf>;

  fn download_staging(&mut self) -> Result<Option<Staging>, Never>;
}

impl RendererProcesses for LocalRenderer {
  fn channel(&mut self) -> io::Result<(OwnedFd, OwnedFd)> {
    let (channel, peer) = socketpair(
      AddressFamily::UNIX,
      SocketType::SEQPACKET,
      SocketFlags::CLOEXEC,
      None,
    )?;
    fcntl_setfl(&channel, OFlags::NONBLOCK)?;
    Ok((channel, peer))
  }

  fn spawn(&mut self, command: &mut Command) -> io::Result<Forked> {
    Effect::run(forked(), command)
  }

  fn connection(&mut self, channel: &OwnedFd) -> io::Result<PoolConnection> {
    let mut watched = [PollFd::new(channel, PollFlags::RDHUP)];
    poll(&mut watched, Some(&Timespec::default()))?;
    let [ready] = watched;

    let closed = ready
      .revents()
      .intersects(PollFlags::HUP | PollFlags::RDHUP | PollFlags::ERR);

    Ok(PoolConnection::from(closed))
  }

  fn temporary_profile(&mut self) -> io::Result<PathBuf> {
    console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("browser-chromium"),
    )
    .map_err(io::Error::other)
  }

  fn download_staging(&mut self) -> Result<Option<Staging>, Never> {
    let root = downloads::LocalDownloads::run(downloads::folder());
    Ok(
      match root.and_then(|folder| downloads::LocalDownloads::run(Staging::new(&folder))) {
        Ok(staging) => Some(staging),
        Err(fault) => {
          console_core_logging::warn!("browser downloads are unavailable: {fault}");
          None
        }
      },
    )
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Renderer {
  #[default]
  WebKit,
  Chromium,
  Servo,
}

impl Renderer {
  #[cfg(test)]
  pub const ALL: [Self; 3] = [Self::WebKit, Self::Chromium, Self::Servo];

  pub fn label(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::WebKit => "WebKit",
      Self::Chromium => "Chromium",
      Self::Servo => "Servo",
    })
  }
}

impl std::fmt::Display for Renderer {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let Ok(label) = self.label();

    to.write_str(label)
  }
}

pub struct Worker {
  pub channel: OwnedFd,
  engine: Engine,
  _downloads: Option<Staging>,
}

enum Engine {
  Dedicated { _process: Forked },
  Shared(PoolId),
}

struct TemporaryProfile(PathBuf);

impl Drop for TemporaryProfile {
  fn drop(&mut self) {
    {
      match console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::remove_folder_tree(&self.0),
      ) {
        Err(fault) => {
          console_core_logging::warn!(
            "removing temporary Chromium directory {}: {fault}",
            self.0.display()
          );
        }
        ::core::result::Result::Ok(_) => {}
      };
    }
  }
}

#[derive(Default)]
pub(crate) struct PrivateChromium {
  pool: Option<Pool>,
  next_id: u64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct PoolId(u64);

struct Pool {
  id: PoolId,
  control: OwnedFd,
  _process: Forked,
  _profile: TemporaryProfile,
}

impl Pool {
  fn start(
    executable: &Path,
    id: PoolId,
    services: &mut impl RendererProcesses,
  ) -> io::Result<Self> {
    let temporary_profile = services.temporary_profile()?;
    let profile = TemporaryProfile(temporary_profile);
    let (control, peer) = services.channel()?;
    let Ok(mut command) = console_core_external_programs::command_for(executable);
    command
      .arg("--chromium-pool")
      .arg(&profile.0)
      .stdin(Stdio::from(peer));
    let process = services.spawn(&mut command)?;
    Ok(Self {
      id,
      control,
      _process: process,
      _profile: profile,
    })
  }

  fn tab(
    &self,
    downloads: Option<Staging>,
    services: &mut impl RendererProcesses,
  ) -> io::Result<Worker> {
    let (channel, peer) = services.channel()?;
    let directory = match downloads
      .as_ref()
      .and_then(|staging| staging.as_ref().to_str())
    {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => "",
    };
    console_browser_renderer::send(
      self.control.as_fd(),
      &format!("tab {directory}"),
      Some(&peer),
    )
    .run(services)?;
    Ok(Worker {
      channel,
      engine: Engine::Shared(self.id),
      _downloads: downloads,
    })
  }
}

impl PrivateChromium {
  #[must_use]
  pub(crate) fn tab<Services: RendererProcesses>(
    &mut self,
    executable: &Path,
  ) -> impl Effect<Worker, io::Error, Services> {
    move |services: &mut Services| self.open_tab(executable, services)
  }

  fn open_tab(
    &mut self,
    executable: &Path,
    services: &mut impl RendererProcesses,
  ) -> io::Result<Worker> {
    let available = match self.pool.as_ref() {
      Some(pool) => {
        let connection = services.connection(&pool.control)?;

        match connection {
          PoolConnection::Open => Some(pool),
          PoolConnection::Closed => None,
        }
      }
      None => None,
    };

    match available {
      Some(pool) => {
        let Ok(staging) = services.download_staging();

        match pool.tab(staging, services) {
          Ok(tab) => return Ok(tab),
          Err(fault) => match HostShutdown::from(matches!(
            fault.kind(),
            io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
          )) {
            HostShutdown::AlreadyStopped => {}
            HostShutdown::Failed => return Err(fault),
          },
        }
      }
      None => {}
    }

    let id = PoolId(self.next_id);
    let next_id = self
      .next_id
      .checked_add(1)
      .ok_or_else(|| io::Error::other("private Chromium pool numbers exhausted"))?;
    let pool = Pool::start(executable, id, services)?;
    let Ok(staging) = services.download_staging();
    let tab = pool.tab(staging, services)?;
    self.next_id = next_id;
    self.pool = Some(pool);
    Ok(tab)
  }

  pub(crate) fn retain<'a>(
    &mut self,
    mut workers: impl Iterator<Item = &'a Worker>,
  ) -> Result<(), Never> {
    let id = match self.pool.as_ref() {
      Some(pool) => pool.id,
      None => return Ok(()),
    };
    let active = workers.find_map(|worker| match worker.engine {
      Engine::Shared(used) => (used == id).then_some(()),
      Engine::Dedicated { .. } => None,
    });

    match LivePool::from(active.is_some()) {
      LivePool::Open => {}
      LivePool::Closed => self.pool = None,
    }

    Ok(())
  }
}

impl Worker {
  #[must_use]
  pub fn start<Services: RendererProcesses>(
    executable: &Path,
  ) -> impl Effect<Self, io::Error, Services> {
    move |services: &mut Services| {
      let (channel, peer) = services.channel()?;
      let Ok(mut command) = console_core_external_programs::command_for(executable);
      command.env("TZ", "UTC").stdin(Stdio::from(peer));
      let process = services.spawn(&mut command)?;

      Ok(Self {
        channel,
        engine: Engine::Dedicated { _process: process },
        _downloads: None,
      })
    }
  }

  #[must_use]
  pub fn request<Channel: RendererChannel>(
    &self,
    request: &Request,
  ) -> impl Effect<(), io::Error, Channel> {
    move |channel: &mut Channel| {
      let Ok(line) = encoded_request(request);
      console_browser_renderer::send(self.channel.as_fd(), &line, None).run(channel)
    }
  }

  #[must_use]
  pub fn receive<Channel: RendererChannel>(&self) -> impl Effect<Packet, io::Error, Channel> {
    console_browser_renderer::receive(self.channel.as_fd())
  }

  #[must_use]
  pub fn release_frame<Channel: RendererChannel>(&self) -> impl Effect<(), io::Error, Channel> {
    console_browser_renderer::send(
      self.channel.as_fd(),
      console_browser_renderer::RELEASED,
      None,
    )
  }
}

enum HostShutdown {
  AlreadyStopped,
  Failed,
}

impl From<bool> for HostShutdown {
  fn from(value: bool) -> Self {
    match value {
      true => Self::AlreadyStopped,
      false => Self::Failed,
    }
  }
}

enum LivePool {
  Open,
  Closed,
}

impl From<bool> for LivePool {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Open,
      false => Self::Closed,
    }
  }
}
