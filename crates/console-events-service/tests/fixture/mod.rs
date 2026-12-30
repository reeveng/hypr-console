//! A fake compositor and real relay in their own runtime directory.

use console_core_atomic_writes::filesystem::TemporaryPath;
use console_core_iteration::reject::*;
use console_core_time::Duration;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::thread::Builder;

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_events_client::ipc::{Client, Reply, Request, Trace, Workspace};
use console_operating_system::{latch, unix_stream};
use console_operating_system_descriptors::{Conditions, Readiness, WatchSource, wait_sources};
use console_program_lifetime::{Detached, Effect, LocalChildren, let_go, threads};
use console_waiting::{Outcome, Ready, Schedule, until};
use serde_json::json;

pub type Failure = Box<dyn std::error::Error>;
pub const TIMEOUT: Duration = Duration::from_secs(5);
const SEQUENTIALLY_CONSISTENT: Ordering = Ordering::SeqCst;
const SIGNATURE: &str = "benchmark";

pub struct Runtime {
  directory: TemporaryPath,
}

impl Runtime {
  pub fn named(name: &str) -> Result<Self, Failure> {
    let path = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh(name),
    )?;

    let Ok(directory) = TemporaryPath::directory(path, |_, fault| {
      eprintln!("removing event test directory: {fault}")
    });

    Ok(Self { directory })
  }

  pub fn directory(&self) -> Result<&Path, Never> {
    Ok(&self.directory)
  }
}

pub struct Process {
  child: Detached,
}

impl Process {
  pub fn start(command: &mut Command, socket: &Path) -> Result<Self, Failure> {
    let child = let_go().run(command)?;
    let started = Self { child };
    let Ok(schedule) = Schedule::asking_every(TIMEOUT, Duration::from_millis(5));
    let Ok(ready) = console_waiting::clock::LiveClock::run(until(schedule, || {
      let found = match console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::metadata(socket),
      ) {
        Ok(info) => Some(info).reject(|at| !at.file_type().is_socket()),
        Err(_not_yet_created) => None,
      };

      Ok(found.map_or(Ready::NotYet, |_| Ready::Yes))
    }));

    match ready {
      Outcome::Happened => Ok(started),
      Outcome::RanOut => Err(Failure::from(format!(
        "no listener at {}",
        socket.display()
      ))),
    }
  }

  pub fn pid(&self) -> Result<u32, Never> {
    self.child.id()
  }

  pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
    LocalChildren::run(self.child.try_wait())
  }
}

impl Drop for Process {
  fn drop(&mut self) {
    let child = match self.try_wait() {
      Ok(Some(_status)) => return,
      Ok(None) => &mut self.child,
      Err(_exit_could_not_be_confirmed) => &mut self.child,
    };

    let _already_ended_or_killed = LocalChildren::run(child.kill());
    let _reaped = LocalChildren::run(child.wait());
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the fixture driver sets a workspace ID observed by its fake compositor thread"
  )
)]
pub struct Fixture {
  pub socket: PathBuf,
  pub requests: PathBuf,
  events: UnixListener,
  front: Arc<AtomicI64>,
  _query_worker: File,
  pub process: Process,
  _runtime: Runtime,
}

impl Fixture {
  pub fn start(binary: &Path, name: &str) -> Result<Self, Failure> {
    let runtime = Runtime::named(name)?;
    let Ok(directory) = runtime.directory();
    let at = directory.join("hypr").join(SIGNATURE);
    let events = Self::start_events(&at)?;
    let requests = at.join(".socket.sock");
    let query = Self::query_socket(&requests)?;
    let socket = runtime.directory.join("console").join("events.sock");
    let process = Process::start(
      {
        let Ok(prepared_command) = console_core_external_programs::command_for(binary);
        prepared_command
      }
      .env("XDG_RUNTIME_DIR", &runtime.directory)
      .env("HYPRLAND_INSTANCE_SIGNATURE", SIGNATURE),
      &socket,
    )?;
    let (front, worker) = Self::start_queries(query)?;

    Ok(Self {
      socket,
      requests,
      events,
      front,
      process,
      _query_worker: worker,
      _runtime: runtime,
    })
  }

  fn query_socket(requests: &Path) -> Result<UnixListener, Failure> {
    let query = unix_stream::LocalSocket::run(unix_stream::bind(requests))?;
    query.set_nonblocking(true)?;
    Ok(query)
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the fixture and fake compositor share one atomic workspace ID"
    )
  )]
  fn start_queries(query: UnixListener) -> Result<(Arc<AtomicI64>, File), Failure> {
    let stop = latch::LocalWakeups::run(latch::pipe())?;
    let front = Arc::new(AtomicI64::new(1));
    let shared = Arc::clone(&front);
    let thread = threads::LocalThreads::run(threads::spawn(Builder::new(), move || {
      let served = serve_queries(&query, &stop.waiting, &shared);

      match served {
        Ok(()) => {}
        Err(fault) => console_core_logging::debug!("fixture compositor: {fault}"),
      }
    }))?;
    let Ok(()) = threads::let_go(thread);

    Ok((front, stop.saying))
  }

  fn start_events(at: &PathBuf) -> Result<UnixListener, Failure> {
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_folders(at),
    )?;
    let events = console_operating_system::unix_stream::LocalSocket::run(
      console_operating_system::unix_stream::bind(at.join(".socket2.sock")),
    )?;
    events.set_nonblocking(true)?;
    Ok(events)
  }

  pub fn source(&self) -> Result<UnixStream, Failure> {
    let mut watched = [WatchSource::from((&self.events, Conditions::READABLE))];
    let timeout = console_core_time::Duration::new(5, 0);
    let ready = wait_sources(&mut watched, Some(&timeout))?;

    match ready {
      0 => Err(Failure::from("compositor event socket timed out")),
      1.. => {
        let (stream, _address) =
          unix_stream::LocalSocket::run(unix_stream::accept(&self.events))?;
        stream.set_write_timeout(Some(TIMEOUT))?;

        Ok(stream)
      }
    }
  }

  pub fn change_front(&self, id: i64) -> Result<(), Never> {
    self.front.store(id, SEQUENTIALLY_CONSISTENT);

    Ok(())
  }

  pub fn watch(&self) -> Result<(Client, UnixStream, u64), Failure> {
    let (mut watch, initial) = self.watch_initial()?;
    let upstream = self.source()?;

    match initial {
      Reply::Workspace(Workspace::Stale) => {
        let generation = fresh(&mut watch, 1, 0)?;

        Ok((watch, upstream, generation))
      }
      Reply::Workspace(Workspace::Fresh { .. }) | Reply::Pong | Reply::Failure(_) => {
        Err(Failure::from("the fixture relay did not start stale"))
      }
    }
  }

  fn watch_initial(&self) -> Result<(Client, Reply), Failure> {
    let mut watch =
      console_events_client::ipc::LocalEvents::run(Client::at(&self.socket, Trace::Disabled))?;
    let initial = console_events_client::ipc::Effect::run(
      console_events_client::ipc::Client::call(Request::WatchWorkspace, TIMEOUT),
      &mut watch,
    )?;
    Ok((watch, initial))
  }
}

pub fn fresh(client: &mut Client, workspace: i64, previous: u64) -> Result<u64, Failure> {
  let deadline = {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    now
  }
  .checked_add(TIMEOUT)
  .ok_or("clock overflow")?;
  let update = console_events_client::ipc::Effect::run(
    console_events_client::ipc::Client::next_workspace(Some(deadline)),
    client,
  )?;

  match update {
    Workspace::Fresh {
      generation,
      revision: 1,
      snapshot,
    } => {
      let reached = snapshot.front.reject(|front| front.id != workspace);

      reached
        .and_then(|_| (generation > previous).then_some(generation))
        .ok_or_else(|| Failure::from("the workspace snapshot did not advance"))
    }
    Workspace::Fresh { .. } | Workspace::Stale => {
      Err(Failure::from("unexpected workspace generation"))
    }
  }
}

fn serve_queries(listener: &UnixListener, stop: &OwnedFd, front: &AtomicI64) -> io::Result<()> {
  let served = iterate((), |()| {
    let ready = query_turn(listener, stop, front);

    Ok(match ready {
      Ok(Ready::Yes) => Step::Again(()),
      Ok(Ready::NotYet) => Step::Halt(Ok(())),
      Err(fault) => Step::Halt(Err(fault)),
    })
  });

  match served {
    Ok(outcome) => outcome,
    Err(Endless) => Err(io::Error::from(io::ErrorKind::Other)),
  }
}

fn query_turn(listener: &UnixListener, stop: &OwnedFd, front: &AtomicI64) -> io::Result<Ready> {
  let mut watching = [
    WatchSource::from((stop, Conditions::READABLE)),
    WatchSource::from((listener, Conditions::READABLE)),
  ];
  wait_sources(&mut watching, None)?;
  let [stopped, _incoming] = watching;

  match Readiness::from(stopped.observed) {
    Readiness::Idle => {
      let (mut stream, _address) = unix_stream::LocalSocket::run(unix_stream::accept(listener))?;
      let id = front.load(SEQUENTIALLY_CONSISTENT);
      answer(&mut stream, id)?;

      Ok(Ready::Yes)
    }
    Readiness::Ready(_) => Ok(Ready::NotYet),
  }
}

const QUERIES: [&[u8]; 7] = [
  b"[[BATCH]]j/activeworkspace;j/workspaces;j/clients;j/monitors;j/activewindow;j/layers",
  b"j/activeworkspace",
  b"j/workspaces",
  b"j/clients",
  b"j/monitors",
  b"j/activewindow",
  b"j/layers",
];

fn answer(stream: &mut UnixStream, id: i64) -> io::Result<()> {
  stream.set_read_timeout(Some(TIMEOUT))?;
  stream.set_write_timeout(Some(TIMEOUT))?;
  answer_query(stream, id)
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the fixture gives each accepted stream a read deadline and rejects any prefix exceeding its query budget"
  )
)]
fn answer_query(stream: &mut UnixStream, id: i64) -> io::Result<()> {
  let front = json!({"id": id, "name": id.to_string(), "windows": 0});
  let workspaces = json!([&front]);
  let clients = json!([]);
  let monitors = json!([{"name": "eDP-1", "scale": 1.5}]);
  let batch =
    format!("{front}\n\n\n{workspaces}\n\n\n{clients}\n\n\n{monitors}\n\n\n{{}}\n\n\n{{}}");
  let replies = [
    batch,
    front.to_string(),
    workspaces.to_string(),
    clients.to_string(),
    monitors.to_string(),
    "{}".to_owned(),
    "{}".to_owned(),
  ];
  let mut called = Vec::new();
  let mut one = [0_u8; 1];

  for _byte in 0..128 {
    stream.read_exact(&mut one)?;
    called.extend(one);

    match QUERIES.iter().position(|line| *line == called) {
      Some(found) => {
        let reply = replies.get(found).ok_or(io::ErrorKind::InvalidData)?;

        return stream.write_all(reply.as_bytes());
      }
      None => {}
    }
  }

  Err(io::Error::from(io::ErrorKind::InvalidData))
}
