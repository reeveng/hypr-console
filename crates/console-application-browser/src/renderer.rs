//! A private tab owns its pool control channel until the tab closes.

#![forbid(unsafe_code)]

use console_core_atomic_writes::filesystem::TemporaryPath;
use console_core_iteration::reject::*;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use console_browser_renderer::privacy::Browsing;
use console_browser_renderer::{Effect, LocalRenderer, Packet, RendererChannel};
use console_core_never::Never;
use console_core_web_engine::{Request, encoded_request};
use console_operating_system::program_lifetime::{Forked, forked};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};

use console_core_temporary_directories::{LocalTemporaryDirectories, private_under};
use console_operating_system::{files::access, processes::sandbox::Isolation};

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
}

impl RendererProcesses for LocalRenderer {
  fn channel(&mut self) -> io::Result<(OwnedFd, OwnedFd)> {
    let (channel, peer) = console_operating_system::sockets::packet_channel()?;
    Ok((channel, peer))
  }

  fn spawn(&mut self, command: &mut Command) -> io::Result<Forked> {
    Effect::run(forked(), command)
  }

  fn connection(&mut self, channel: &OwnedFd) -> io::Result<PoolConnection> {
    let mut watched = [WatchSource::from((channel, Conditions::INPUT_CLOSED))];
    wait_sources(&mut watched, Some(&console_core_time::Duration::default()))?;
    let [ready] = watched;

    let closed = ready.observed
      & (Conditions::CLOSED | Conditions::INPUT_CLOSED | Conditions::FAILED)
      != Conditions::EMPTY;

    Ok(PoolConnection::from(closed))
  }

  fn temporary_profile(&mut self) -> io::Result<PathBuf> {
    console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("browser-chromium"),
    )
    .map_err(io::Error::other)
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
  pub const ALL: [Self; 3] = [Self::Chromium, Self::WebKit, Self::Servo];

  pub(crate) fn worker_name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Chromium => "console-browser-renderer-chromium",
      Self::WebKit => "console-browser-renderer-webkit",
      Self::Servo => "console-browser-renderer-servo",
    })
  }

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
  selections: TemporaryPath,
  engine: Engine,
}

enum Engine {
  Dedicated { _process: Forked },
  Shared(PoolId),
  Private { _host: Pool },
}

#[derive(Default)]
pub(crate) struct PrivateChromium {
  ids: console_operating_system::identifiers::SharedRegistry,
  pool: Option<Pool>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ChromiumPool {}

type PoolId = console_operating_system::identifiers::Uuid<ChromiumPool>;

struct Pool {
  id: PoolId,
  control: OwnedFd,
  _process: Forked,
  profile: TemporaryPath,
}

impl Pool {
  fn start(
    executable: &Path,
    id: PoolId,
    services: &mut impl RendererProcesses,
  ) -> io::Result<Self> {
    let temporary_profile = services.temporary_profile()?;
    let Ok(profile) = TemporaryPath::directory(temporary_profile, |_, fault| {
      console_core_logging::warn!("removing temporary Chromium profile: {fault}")
    });
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_private_directory(&profile.join("selected")),
    )?;
    let (control, peer) = services.channel()?;
    let Ok(mut command) = console_core_external_programs::command_for(executable);
    command
      .arg("--chromium-pool")
      .arg(&profile)
      .stdin(Stdio::from(peer));
    let process = services.spawn(&mut command)?;
    Ok(Self {
      id,
      control,
      _process: process,
      profile,
    })
  }

  fn tab(&self, mode: Browsing, services: &mut impl RendererProcesses) -> io::Result<Worker> {
    let (channel, peer) = services.channel()?;
    let selections = private_directory(&self.profile.join("selected"))?;
    let Ok(request) = mode.attach("");
    console_browser_renderer::send(self.control.as_fd(), &request, Some(&peer)).run(services)?;
    Ok(Worker {
      channel,
      engine: Engine::Shared(self.id),
      selections,
    })
  }
}

impl PrivateChromium {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn tab<Services: RendererProcesses>(
    &mut self,
    executable: &Path,
    mode: Browsing,
  ) -> impl Effect<Worker, io::Error, Services> {
    move |services: &mut Services| self.open_tab(executable, mode, services)
  }

  fn open_tab(
    &mut self,
    executable: &Path,
    mode: Browsing,
    services: &mut impl RendererProcesses,
  ) -> io::Result<Worker> {
    match mode {
      Browsing::Private => {
        let id = self.ids.identifier()?;
        let host = Pool::start(executable, id, services)?;
        let mut tab = host.tab(mode, services)?;
        tab.engine = Engine::Private { _host: host };
        return Ok(tab);
      }
      Browsing::Standard => {}
    }

    let reusable = self.reuse_tab(mode, services)?;

    match reusable {
      Some(tab) => Ok(tab),
      None => self.new_pool(executable, mode, services),
    }
  }

  fn reuse_tab(
    &self,
    mode: Browsing,
    services: &mut impl RendererProcesses,
  ) -> io::Result<Option<Worker>> {
    let pool = match self.pool.as_ref() {
      Some(pool) => pool,
      None => return Ok(None),
    };
    let connection = services.connection(&pool.control)?;

    match connection {
      PoolConnection::Closed => Ok(None),
      PoolConnection::Open => pool.attach(mode, services),
    }
  }

  fn new_pool(
    &mut self,
    executable: &Path,
    mode: Browsing,
    services: &mut impl RendererProcesses,
  ) -> io::Result<Worker> {
    let id = self.ids.identifier()?;
    let pool = Pool::start(executable, id, services)?;
    let tab = pool.tab(mode, services)?;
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
    let active = workers.find_map(|worker| {
      let Ok(shared) = worker.pool();
      shared.reject(|used| *used != id)
    });

    match LivePool::from(active.is_some()) {
      LivePool::Open => {}
      LivePool::Closed => self.pool = None,
    }

    Ok(())
  }
}

impl Pool {
  fn attach(
    &self,
    mode: Browsing,
    services: &mut impl RendererProcesses,
  ) -> io::Result<Option<Worker>> {
    match self.tab(mode, services) {
      Ok(tab) => Ok(Some(tab)),
      Err(fault) => match HostShutdown::from(matches!(
        fault.kind(),
        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
      )) {
        HostShutdown::AlreadyStopped => Ok(None),
        HostShutdown::Failed => Err(fault),
      },
    }
  }
}

fn selections_directory(path: PathBuf) -> Result<TemporaryPath, Never> {
  TemporaryPath::directory(path, |_, fault| {
    console_core_logging::warn!("cleaning up browser selection: {fault}");
  })
}

fn private_directory(parent: &Path) -> io::Result<TemporaryPath> {
  let directory = LocalTemporaryDirectories::run(private_under(parent, "selection"))
    .map_err(io::Error::other)?;
  let Ok(owned) = selections_directory(directory);
  Ok(owned)
}

struct SelectionName<'a>(&'a std::ffi::OsStr);

impl<'a> SelectionName<'a> {
  fn from_path(path: &'a Path) -> io::Result<Self> {
    path
      .file_name()
      .reject(|name| name.as_encoded_bytes().contains(&0))
      .map(Self)
      .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
  }
}

impl AsRef<Path> for SelectionName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

const WEBKIT_SANDBOX_DIRECTORIES: [&str; 5] = [
  "/sys/block",
  "/sys/bus",
  "/sys/class",
  "/sys/dev",
  "/sys/devices",
];

impl Worker {
  pub(crate) fn share(&self, path: &Path) -> io::Result<String> {
    let name = SelectionName::from_path(path)?;
    let directory = private_directory(&self.selections)?;
    let copy = directory.join(name);
    access::copy_selection(path, &copy).run(&mut ())?;
    let Ok(()) = directory.moved();
    let Ok(url) = console_core_file_uniform_resource_locators::url(&copy);
    Ok(url)
  }

  fn pool(&self) -> Result<Option<PoolId>, Never> {
    Ok(match self.engine {
      Engine::Shared(id) => Some(id),
      Engine::Dedicated { .. } | Engine::Private { .. } => None,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn start<Services: RendererProcesses>(
    executable: &Path,
  ) -> impl Effect<Self, io::Error, Services> {
    move |services: &mut Services| {
      let (channel, peer) = services.channel()?;
      let directory = services.temporary_profile()?;
      let Ok(selections) = selections_directory(directory);
      let Ok(mut command) = Isolation::Browser.command();

      for path in WEBKIT_SANDBOX_DIRECTORIES {
        command.args(["--dir", path]);
      }

      command
        .arg("--ro-bind")
        .arg(&selections)
        .arg(&selections)
        .arg("--ro-bind")
        .arg(executable)
        .arg("/renderer")
        .args(["--", "/renderer"])
        .stdin(Stdio::from(peer));
      let process = services.spawn(&mut command)?;

      Ok(Self {
        channel,
        engine: Engine::Dedicated { _process: process },
        selections,
      })
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn request<Channel: RendererChannel>(
    &self,
    request: &Request,
  ) -> impl Effect<(), io::Error, Channel> {
    move |channel: &mut Channel| {
      let Ok(line) = encoded_request(request);
      console_browser_renderer::send(self.channel.as_fd(), &line, None).run(channel)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn receive<Channel: RendererChannel>(&self) -> impl Effect<Packet, io::Error, Channel> {
    console_browser_renderer::receive(self.channel.as_fd())
  }

  #[must_use = "this effect does nothing until it is run"]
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
