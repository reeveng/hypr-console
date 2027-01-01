//! Rootless Xwayland. Native clients and the X server share no inherited
//! display connection. Only the server receives the private shell global.

#![forbid(unsafe_code)]

use console_core_time::DurationArithmetic;
use console_operating_system_descriptors::{IoCondition, classify_io};
mod channel;
mod manager;
#[doc = "Uses no services."]
mod startup;
use console_core_effect_hosted::Clock;
use console_core_state_machine::SingleEffectMachine;
use startup::{Request, Startup, State, Work};

use console_compositor_core::{Activation, WindowMode, WindowState, window::Identity};
use console_compositor_wayland_desktop::desktop::{
  Desktop,
  xwayland::{self, Close},
};
use console_core_computer_concepts::Equality;
use console_core_geometry::Rectangle;
use console_core_never::Never;
use console_core_randomness::{Randomness, SystemRandomness};
use console_core_time::Duration;
use console_device_external_programs::command_for;
use console_operating_system::program_lifetime::{
  BoundToParent, LocalSignals, Shutdown, alongside,
};
use console_operating_system::wayland::server::{Display, DisplayHandle, backend::ClientData};
use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_program_lifetime::Effect;
use console_program_lifetime::threads::{self, LocalThreads};
use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;

struct PrivateClient;

impl ClientData for PrivateClient {}

struct Record(TemporaryPath);

impl Record {
  fn write(path: PathBuf, bytes: &[u8]) -> io::Result<Self> {
    LocalFiles::run(console_operating_system_atomic_writes::create_private(
      &path, bytes,
    ))
    .map_err(io::Error::other)?;
    let Ok(record) = TemporaryPath::file(path, |_, fault| {
      console_core_logging::warn!("removing Xwayland session record: {fault}")
    });

    Ok(Self(record))
  }

  #[doc = "FamilyLocal restricts authentication to this host while -displayfd allocates a display."]
  fn authorization(socket: &Path) -> io::Result<Self> {
    let mut cookie = [0; 16];
    SystemRandomness.fill(&mut cookie)?;
    let Ok(host) = console_operating_system::processes::host_name();
    let mut record = 256_u16.to_be_bytes().to_vec();

    for field in [host.as_slice(), b"", b"MIT-MAGIC-COOKIE-1", &cookie] {
      let size = u16::try_from(field.len()).map_err(io::Error::other)?;
      record.extend(size.to_be_bytes());
      record.extend(field);
    }

    Self::write(socket.with_extension("xauthority"), &record)
  }
}

struct Process(BoundToParent);

impl Drop for Process {
  fn drop(&mut self) {
    let _stopped = LocalSignals::run(self.0.shutdown(Shutdown {
      grace: Duration::from_millis(500),
      reap: Duration::from_secs(2),
    }));
  }
}

enum Observation {
  Ready,
  Associate {
    xid: u32,
    serial: u64,
    identity: Identity,
    mode: WindowMode,
    floating: Option<Rectangle<i32>>,
  },
  Identity(u32, Identity),
  Fullscreen(u32, WindowMode),
  Unmap(u32),
}

#[doc = "An XID can be recycled while commands for its old surface are queued."]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
  xid: u32,
  serial: u64,
}

enum Instruction {
  Configure(Target, WindowState),
  Focus(Option<Target>),
  Close(Target, Close),
}

enum Mapping {
  Awaiting {
    serial: u64,
    identity: Identity,
    mode: WindowMode,
    floating: Option<Rectangle<i32>>,
  },
  Attached {
    window: u64,
    target: Target,
    sent: Option<WindowState>,
  },
}

pub struct Server {
  _process: Process,
  auth: Record,
  pub number: u16,
  _published: Record,
  messages: channel::Channel<Instruction, Observation>,
  mappings: BTreeMap<u32, Mapping>,
  focused: Option<Target>,
}

impl Server {
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<'a, C: Clock>(
    socket: &'a Path,
    display: &'a mut Display<Desktop>,
    desktop: &'a mut Desktop,
  ) -> impl Effect<Self, io::Error, C> + 'a {
    move |clock: &mut C| Self::start_with(socket, display, desktop, clock)
  }

  fn start_with(
    socket: &Path,
    display: &mut Display<Desktop>,
    desktop: &mut Desktop,
    clock: &impl Clock,
  ) -> io::Result<Self> {
    let auth = Record::authorization(socket)?;
    let (server, peer) = UnixStream::pair()?;
    let (wm, x11) = UnixStream::pair()?;
    let (mut diagnostics, log) = UnixStream::pair()?;
    diagnostics.set_nonblocking(true)?;
    let Ok(mut command) = command_for("Xwayland");
    command
      .args([
        "-rootless",
        "-noreset",
        "-nolisten",
        "tcp",
        "-wm",
        "1",
        "-displayfd",
        "2",
        "-auth",
      ])
      .arg(&auth.0)
      .env("WAYLAND_SOCKET", "0")
      .env("WAYLAND_DISPLAY", socket)
      .env_remove("DISPLAY")
      .env_remove("NOTIFY_SOCKET")
      .stdin(Stdio::from(OwnedFd::from(peer)))
      .stdout(Stdio::from(OwnedFd::from(x11)))
      .stderr(Stdio::from(OwnedFd::from(log)));
    let child = alongside().run(&mut command)?;
    let process = Process(child);
    drop(command);
    let mut handle = display.handle();
    let client = handle.insert_client(server, std::sync::Arc::new(PrivateClient))?;
    let Ok(()) = xwayland::register(&handle, client.id());
    let (messages, worker) = channel::pair()?;
    let builder = std::thread::Builder::new().name(String::from("console-xwm"));
    let thread = LocalThreads::run(threads::spawn(builder, move || {
      match manager::run(wm, worker) {
        Ok(()) => {}
        Err(fault) => console_core_logging::debug!("X11 window manager stopped: {fault}"),
      }
    }))?;
    let Ok(()) = threads::let_go(thread);
    let number = initialize(display, desktop, &messages, &mut diagnostics, clock)?;
    let published = Record::write(
      socket.with_extension("xdisplay"),
      format!(":{number}").as_bytes(),
    )?;
    console_core_logging::debug!("rootless Xwayland ready on :{number}");
    Ok(Self {
      _process: process,
      auth,
      number,
      _published: published,
      messages,
      mappings: BTreeMap::new(),
      focused: None,
    })
  }

  pub fn authority(&self) -> Result<&Path, Never> {
    Ok(&self.auth.0)
  }

  pub fn source(&self) -> Result<BorrowedFd<'_>, Never> {
    Ok(self.messages.wake.as_fd())
  }

  pub fn receive(&mut self, desktop: &mut Desktop, display: &DisplayHandle) -> io::Result<()> {
    let pending = self.messages.drain()?;

    for message in pending {
      match message {
        Observation::Ready => {}
        Observation::Associate {
          xid,
          serial,
          identity,
          mode,
          floating,
        } => {
          let Ok(()) = self.remove(desktop, xid);
          let _previous = self.mappings.insert(
            xid,
            Mapping::Awaiting {
              serial,
              identity,
              mode,
              floating,
            },
          );
        }
        Observation::Identity(xid, identity) => match self.mappings.get_mut(&xid) {
          Some(Mapping::Attached { window, .. }) => {
            let Ok(()) = desktop.x11_properties(*window, &identity);
          }
          Some(Mapping::Awaiting {
            identity: previous, ..
          }) => *previous = identity,
          None => {}
        },
        Observation::Fullscreen(xid, mode) => match self.mappings.get_mut(&xid) {
          Some(Mapping::Attached { window, .. }) => {
            let _changed = desktop.window_mode(*window, mode);
          }
          Some(Mapping::Awaiting { mode: previous, .. }) => *previous = mode,
          None => {}
        },
        Observation::Unmap(xid) => {
          let Ok(()) = self.remove(desktop, xid);
        }
      }
    }

    self.receive_mapping(desktop, display)
  }

  fn receive_mapping(
    &mut self,
    desktop: &mut Desktop,
    display: &DisplayHandle,
  ) -> io::Result<()> {
    for (&xid, mapping) in &mut self.mappings {
      match mapping {
        Mapping::Awaiting {
          serial,
          identity,
          mode,
          floating,
        } => {
          let Ok(attached) =
            desktop.associate_x11(display, *serial, xid, identity, *mode, *floating);

          match attached {
            Some(window) => {
              *mapping = Mapping::Attached {
                window,
                target: Target {
                  xid,
                  serial: *serial,
                },
                sent: None,
              }
            }
            None => {}
          }
        }
        Mapping::Attached { .. } => {}
      }
    }

    Ok(())
  }

  fn remove(&mut self, desktop: &mut Desktop, xid: u32) -> Result<(), Never> {
    match self.mappings.remove(&xid) {
      Some(Mapping::Attached { window, .. }) => {
        let Ok(()) = desktop.unmap_x11(window);
      }
      Some(Mapping::Awaiting { .. }) | None => {}
    }

    Ok(())
  }

  pub fn publish(&mut self, desktop: &mut Desktop) -> io::Result<()> {
    let mut focus = None;
    let Ok(focused) = Self::publish_lock_status(desktop);

    for (&xid, mapping) in &mut self.mappings {
      let (window, target, sent) = match mapping {
        Mapping::Attached {
          window,
          target,
          sent,
        } => (window, target, sent),
        Mapping::Awaiting { .. } => continue,
      };
      let Ok(current) = desktop.x11_state(*window, xid);
      let (state, close) = match current {
        Some(values) => values,
        None => continue,
      };

      match close {
        Some(action) => self.messages.post(Instruction::Close(*target, action))?,
        None => {}
      }

      match Equality::from(*sent == Some(state)) {
        Equality::Equal => {}
        Equality::Unequal => {
          self.messages.post(Instruction::Configure(*target, state))?;
          *sent = Some(state);
        }
      }

      match (state.activation, Equality::from(focused == Some(*window))) {
        (Activation::Active, Equality::Equal) => focus = Some(*target),
        (Activation::Inactive, _) | (_, Equality::Unequal) => {}
      }
    }

    self.publish_focused(focus)?;

    Ok(())
  }

  fn publish_lock_status(desktop: &mut Desktop) -> Result<Option<u64>, Never> {
    match desktop.lock_status() {
      Ok(console_compositor_wayland_desktop::desktop::session_lock::LockStatus::Unlocked) => {
        desktop.focused_window()
      }
      Ok(console_compositor_wayland_desktop::desktop::session_lock::LockStatus::Locked) => {
        Ok(None)
      }
    }
  }

  fn publish_focused(&mut self, focus: Option<Target>) -> io::Result<()> {
    match Equality::from(self.focused == focus) {
      Equality::Equal => {}
      Equality::Unequal => {
        self.messages.post(Instruction::Focus(focus))?;
        self.focused = focus;
      }
    }

    Ok(())
  }
}

fn initialize(
  display: &mut Display<Desktop>,
  desktop: &mut Desktop,
  messages: &channel::Channel<Instruction, Observation>,
  log: &mut UnixStream,
  clock: &impl Clock,
) -> io::Result<u16> {
  let Ok(start) = clock.elapsed();
  let Ok(initial) = Startup::initialize(&(), None);
  let mut state = initial.state;
  let mut line = Vec::new();

  for _ in 0..1024 {
    let Ok(now) = clock.elapsed();
    let Ok(turn) = Startup::handle(state, Request::Time(now.within_limits_subtract(start)));
    let number_source = match turn.effect {
      Some(Work::PollBoth) => Some(log.as_fd()),
      Some(Work::PollManager) => None,
      None => break,
    };
    let mut fds: Vec<_> = [display.as_fd(), messages.wake.as_fd()]
      .into_iter()
      .chain(number_source)
      .map(|fd| WatchSource::from((fd, Conditions::READABLE)))
      .collect();
    let _events = wait_sources(
      &mut fds,
      Some(&console_core_time::Duration::new(0, 100_000_000)),
    )?;
    let Ok(woke) = clock.elapsed();
    let Ok(polled) = Startup::handle(
      turn.state,
      Request::Polled(woke.within_limits_subtract(start)),
    );
    state = polled.state;

    match state {
      State::TimedOut => break,
      State::Waiting(_) | State::Ready(_) | State::UnexpectedClient => {}
    }

    let number = initialize_dispatch_clients(display, desktop, log, &mut line, &turn)?;

    initialize_messages(messages, &mut state, number)?;

    match state {
      State::Ready(number_2) => return Ok(number_2),
      State::UnexpectedClient => {
        return Err(io::Error::other(
          "unexpected X client before session startup",
        ));
      }
      State::Waiting(_) => {}
      State::TimedOut => break,
    }
  }

  Err(io::Error::other("timed out waiting for Xwayland"))
}

fn initialize_messages(
  messages: &channel::Channel<Instruction, Observation>,
  state: &mut State,
  number: Option<u16>,
) -> io::Result<()> {
  match number {
    Some(id) => {
      let Ok(next) = Startup::handle(*state, Request::Number(id));
      *state = next.state;
    }
    None => {}
  }

  initialize_pending(messages, state)?;
  Ok(())
}

fn initialize_dispatch_clients(
  display: &mut Display<Desktop>,
  desktop: &mut Desktop,
  log: &mut UnixStream,
  line: &mut Vec<u8>,
  turn: &console_core_state_machine::SingleTransition<State, Work>,
) -> io::Result<Option<u16>> {
  let _requests = display.dispatch_clients(desktop)?;
  let Ok(()) = desktop.finish_color_information();
  display.flush_clients()?;

  Ok(match turn.effect {
    Some(Work::PollBoth) => read_display(log, line)?,
    Some(Work::PollManager) | None => None,
  })
}

fn initialize_pending(
  messages: &channel::Channel<Instruction, Observation>,
  state: &mut State,
) -> io::Result<()> {
  let pending = messages.drain()?;

  for message in pending {
    let reply = match message {
      Observation::Ready => Request::ManagerReady,
      Observation::Associate { .. }
      | Observation::Identity(..)
      | Observation::Fullscreen(..)
      | Observation::Unmap(..) => Request::Client,
    };
    let Ok(next) = Startup::handle(*state, reply);
    *state = next.state;
  }

  Ok(())
}

fn read_display(log: &UnixStream, line: &mut Vec<u8>) -> io::Result<Option<u16>> {
  let mut bytes = [0; 4096];
  let chunk = match classify_io(console_operating_system_descriptors::read_available(
    log, &mut bytes,
  )) {
    Ok(0) => return Err(io::Error::other("Xwayland exited during initialization")),
    Ok(size) => {
      let Ok(length) = console_core_number_conversion::index(size);
      bytes.into_iter().take(length)
    }
    Err((IoCondition::WouldBlock, _wouldblock)) => return Ok(None),
    Err((_condition, fault)) => return Err(io::Error::from(fault)),
  };

  for byte in chunk {
    match byte {
      b'\n' => {
        match std::str::from_utf8(line) {
          Ok(text) => match text.parse::<u16>() {
            Ok(id) => return Ok(Some(id)),
            Err(_diagnostic) => console_core_logging::debug!("Xwayland: {text}"),
          },
          Err(fault) => console_core_logging::debug!("Xwayland diagnostic encoding: {fault}"),
        }

        line.clear();
      }
      _ => match line.len() {
        0..4096 => line.push(byte),
        _ => {}
      },
    }
  }

  Ok(None)
}
