//! A private tab owns its pool control channel until the tab closes.

#![forbid(unsafe_code)]

use console_core_schema::{Equivalence, Identity, Schema};
use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use console_browser_renderer::privacy::Browsing;
use console_browser_renderer::{LocalRenderer, Packet, RendererChannel};
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_web_engine::{Request, encoded_request};
use console_operating_system::program_lifetime::{Forked, forked};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};

use console_operating_system::{files::access, processes::sandbox::Isolation};
use console_operating_system_temporary_directories::{
  LocalTemporaryDirectories, TemporaryDirectories, private_under,
};

pub(crate) enum PoolConnection {
  Open,
  Closed,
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

    let closed =
      ready.observed & (Conditions::CLOSED | Conditions::INPUT_CLOSED | Conditions::FAILED);
    let Ok(relation) = Identity::SCHEMA.equivalent(&closed, &Conditions::EMPTY);

    Ok(match relation {
      Equivalence::Equal => PoolConnection::Open,
      Equivalence::Different => PoolConnection::Closed,
    })
  }

  fn temporary_profile(&mut self) -> io::Result<PathBuf> {
    console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("browser-chromium"),
    )
    .map_err(io::Error::other)
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, console_core_words::Words)]
#[schema(label)]
pub enum Renderer {
  #[default]
  #[words(worker_name = "console-browser-renderer-webkit", label = "WebKit")]
  WebKit,
  #[words(worker_name = "console-browser-renderer-chromium", label = "Chromium")]
  Chromium,
  #[words(worker_name = "console-browser-renderer-servo", label = "Servo")]
  Servo,
}

impl Renderer {
  pub const ALL: [Self; 3] = [Self::Chromium, Self::WebKit, Self::Servo];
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
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_private_directory(
        &profile.join("selected"),
      ),
    )?;
    let (control, peer) = services.channel()?;
    let Ok(mut command) = console_device_external_programs::command_for(executable);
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
    let selections =
      LocalTemporaryDirectories::run(private_directory(&self.profile.join("selected")))?;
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
      Browsing::Private => return self.private_tab(executable, services),
      Browsing::Standard => {}
    }

    let reusable = self.reuse_tab(mode, services)?;

    match reusable {
      Some(tab) => Ok(tab),
      None => self.new_pool(executable, mode, services),
    }
  }

  fn private_tab(
    &mut self,
    executable: &Path,
    services: &mut impl RendererProcesses,
  ) -> io::Result<Worker> {
    let id = self.ids.identifier()?;
    let host = Pool::start(executable, id, services)?;
    let mut tab = host.tab(Browsing::Private, services)?;
    tab.engine = Engine::Private { _host: host };
    Ok(tab)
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
      let Ok(matched) = Identity::SCHEMA.when_equivalent(&shared, &Some(id), || ());
      matched
    });

    match active {
      Some(()) => {}
      None => self.pool = None,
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
      Err(fault) => {
        let Ok(stopped) = Identity::<io::ErrorKind>::SCHEMA
          .first_by_key(
            &[io::ErrorKind::BrokenPipe, io::ErrorKind::ConnectionReset],
            &fault.kind(),
            |kind| kind,
          )
          .run(&mut ());

        match stopped {
          Some(_) => Ok(None),
          None => Err(fault),
        }
      }
    }
  }
}

fn selections_directory(path: PathBuf) -> Result<TemporaryPath, Never> {
  TemporaryPath::directory(path, |_, fault| {
    console_core_logging::warn!("cleaning up browser selection: {fault}");
  })
}

#[must_use = "this effect does nothing until it is run"]
fn private_directory<D: TemporaryDirectories>(
  parent: &Path,
) -> impl Effect<TemporaryPath, io::Error, D> {
  private_under(parent, "selection")
    .map_error(io::Error::other)
    .map(|path| {
      let Ok(owned) = selections_directory(path);
      owned
    })
}

struct SelectionName<'a>(&'a std::ffi::OsStr);

impl<'a> SelectionName<'a> {
  fn from_path(path: &'a Path) -> io::Result<Self> {
    path
      .file_name()
      .and_then(|name| {
        let bytes = name.as_encoded_bytes();
        let Ok(nul) = Identity::<u8>::SCHEMA
          .first_by_key(bytes, &0, |byte| byte)
          .run(&mut ());

        match nul {
          Some(_) => None,
          None => Some(name),
        }
      })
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

#[doc = "Owns the copy until the upload command is sent. The worker's selections directory owns it afterwards."]
pub(crate) struct Staged {
  directory: TemporaryPath,
  location: String,
}

impl Staged {
  pub(crate) fn deliver(self, send: impl FnOnce(String) -> io::Result<()>) -> io::Result<()> {
    send(self.location)?;
    let Ok(()) = self.directory.moved();
    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
fn stage_selection<'a, D: TemporaryDirectories>(
  parent: &'a Path,
  path: &'a Path,
) -> impl Effect<Staged, io::Error, D> + 'a {
  move |directories: &mut D| {
    let name = SelectionName::from_path(path)?;
    let directory = private_directory(parent).run(directories)?;
    let copy = directory.join(name);
    access::copy_selection(path, &copy).run(&mut ())?;
    let Ok(location) = console_operating_system_file_uniform_resource_locators::url(&copy);
    Ok(Staged {
      directory,
      location,
    })
  }
}

impl Worker {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn stage<'a, D: TemporaryDirectories>(
    &'a self,
    path: &'a Path,
  ) -> impl Effect<Staged, io::Error, D> + 'a {
    stage_selection(&self.selections, path)
  }

  pub(crate) fn share(&self, path: &Path) -> io::Result<String> {
    let staged = LocalTemporaryDirectories::run(self.stage(path))?;
    let Ok(()) = staged.directory.moved();
    Ok(staged.location)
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

#[cfg(test)]
mod selection_tests {
  use super::*;
  use console_operating_system_atomic_writes::{LocalFiles, filesystem, whole};
  use console_operating_system_temporary_directories::private;

  fn fixture() -> io::Result<TemporaryPath> {
    let path =
      LocalTemporaryDirectories::run(private("browser-upload")).map_err(io::Error::other)?;
    let Ok(root) = selections_directory(path);
    LocalFiles::run(whole(&root.join("report.txt"), b"chosen")).map_err(io::Error::other)?;
    Ok(root)
  }

  fn empty(selections: &Path) -> io::Result<()> {
    let entries = LocalFiles::run(filesystem::read_directory(selections))?;
    assert_eq!(entries.count(), 0);
    Ok(())
  }

  #[test]
  fn refusal_cleans_the_staging_directory() -> io::Result<()> {
    let root = fixture()?;
    let selections = LocalTemporaryDirectories::run(private_directory(&root))?;
    let hidden = root.join(".secret");
    LocalFiles::run(whole(&hidden, b"private")).map_err(io::Error::other)?;
    let refused = LocalTemporaryDirectories::run(stage_selection(&selections, &hidden));
    assert_eq!(
      refused.map(|_| ()).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::PermissionDenied)
    );
    empty(&selections)
  }

  #[test]
  fn a_failed_send_releases_the_copy() -> io::Result<()> {
    let root = fixture()?;
    let source = root.join("report.txt");
    let selections = LocalTemporaryDirectories::run(private_directory(&root))?;
    let work = stage_selection(&selections, &source);
    empty(&selections)?;
    let rejected = LocalTemporaryDirectories::run(work)?;
    let sent = rejected.deliver(|_| Err(io::Error::from(io::ErrorKind::BrokenPipe)));
    assert_eq!(
      sent.map_err(|fault| fault.kind()),
      Err(io::ErrorKind::BrokenPipe)
    );
    empty(&selections)
  }

  fn handed_off(copy: Staged) -> io::Result<PathBuf> {
    let Ok(decoded) =
      console_operating_system_file_uniform_resource_locators::path(&copy.location);
    let path = decoded.ok_or_else(|| io::Error::other("missing local selection"))?;
    copy.deliver(|_| Ok(()))?;
    Ok(path)
  }

  #[test]
  fn a_successful_handoff_retains_an_independent_copy() -> io::Result<()> {
    let root = fixture()?;
    let source = root.join("report.txt");
    let accepted = LocalTemporaryDirectories::run(stage_selection(&root, &source))?;
    let copy = handed_off(accepted)?;
    LocalFiles::run(whole(&source, b"changed")).map_err(io::Error::other)?;
    let content = LocalFiles::run(filesystem::read(&copy))?;
    assert_eq!(content, b"chosen");
    Ok(())
  }
}
