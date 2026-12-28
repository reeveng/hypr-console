//! Host services used by compositor startup and by its event loop.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};

#[cfg(feature = "kms")]
use crate::desktop::output::OutputSettings;
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_atomic_writes::{Effect, LocalFiles, Reader, filesystem};
use console_core_effect::{Clock, Exit, Fiber, LiveClock};
use console_core_external_programs::command_for;
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_time::{Duration, MonotonicClock};
use console_input_keymaps::Group;
use console_operating_system::descriptor_wait::{LocalPolling, Polling};
use console_operating_system::file_changes::{Directories, LocalWatches};
use console_operating_system::input::{self, LocalInput};
use console_operating_system::program_runtime::commands::reap_in_background;
use console_operating_system::shared_memory::LocalMemory;
use console_operating_system::timer::{LinuxMonotonic, LocalTimers, Timers};
use console_operating_system::unix_datagram::{Datagrams, LocalDatagrams};
use console_operating_system::unix_stream::{Listeners, LocalSocket};
use console_operating_system::wayland::server::protocol::wl_seat;
use console_operating_system::wayland::surface::SurfaceError;
use console_operating_system_file_watching::DirectoryWatches;
use console_program_lifetime::let_go;
use console_program_lifetime::threads::LocalThreads;

use crate::configuration::{MAX_PENDING_SCRIPTS, Script};
use crate::native::Native;
#[cfg(feature = "kms")]
use crate::native_kms::NativeKms;
use crate::presentation::Nested;
use crate::seat::Seat;

pub trait Services {
  type Listeners: Listeners;
  type Datagrams: Datagrams;
  type Timers: Timers;
  type Polling: Polling;
  type Input: input::Service;
  type Files: FileSystem + Reader;
  type Watches: DirectoryWatches<Watch = Directories>;
  type Clock: Clock;
  type CaptureClock: MonotonicClock<Instant = Duration>;

  fn listeners(&mut self) -> &mut Self::Listeners;

  fn datagrams(&mut self) -> &mut Self::Datagrams;

  fn timers(&mut self) -> &mut Self::Timers;

  fn polling(&mut self) -> &mut Self::Polling;

  fn input_polling(&mut self) -> (&mut Self::Input, &mut Self::Polling);

  fn files(&mut self) -> Result<Self::Files, Never>;

  fn watches(&mut self) -> &mut Self::Watches;

  fn queue_script(
    &mut self,
    script: &Script,
    display: &Path,
    xwayland: Option<&crate::xwayland::Server>,
  ) -> io::Result<()>;

  fn finish_scripts(&mut self) -> Result<(), Never>;

  fn clock(&mut self) -> Result<Self::Clock, Never>;

  fn capture_clock(&self) -> &Self::CaptureClock;

  fn graphics_buffer_importer(
    &mut self,
  ) -> Result<Option<Box<dyn crate::graphics_buffers::Importer>>, Never> {
    Ok(None)
  }

  fn open_nested(&mut self) -> Result<Nested, SurfaceError>;

  fn open_native(&mut self, framebuffer: &Path) -> io::Result<Native>;

  #[cfg(feature = "kms")]
  fn open_kms(&mut self, card: PathBuf, settings: &OutputSettings) -> io::Result<NativeKms>;

  fn physical_seat(
    &mut self,
    position: Point<i32>,
    available: wl_seat::Capability,
  ) -> io::Result<Seat>;
}

pub struct LocalHost {
  listeners: LocalSocket,
  datagrams: LocalDatagrams,
  timers: LocalTimers,
  polling: LocalPolling,
  input: LocalInput,
  watches: LocalWatches,
  scripts: Option<ScriptWorker>,
}

struct ScriptWorker {
  #[doc = "Drop the submitting sender before the fiber closes its sender and joins."]
  submit: SyncSender<Command>,
  _worker: Fiber<SyncSender<Command>, (), Never>,
}

impl ScriptWorker {
  #[cfg_attr(
    dylint_lib = "explicit055_no_unbounded_loop",
    expect(
      explicit055_no_unbounded_loop,
      reason = "the compositor owns both senders and drops them before joining this worker, which drains its bounded queue"
    )
  )]
  fn start() -> io::Result<Self> {
    let Ok(capacity) = index(MAX_PENDING_SCRIPTS);
    let (submit, pending) = sync_channel::<Command>(capacity);
    let work = Fiber::start(submit.clone(), move || {
      for mut command in pending {
        match let_go().run(&mut command) {
          Ok(child) => {
            let Ok(()) = reap_in_background(child);
          }
          Err(fault) => console_core_logging::warn!(
            "compositor: could not launch {:?}: {fault}",
            command.get_program()
          ),
        }
      }

      Exit::Success(())
    });
    let worker = LocalThreads::run(work)?;

    Ok(Self {
      submit,
      _worker: worker,
    })
  }
}

impl LocalHost {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| {
      Ok(Self {
        listeners: LocalSocket,
        datagrams: LocalDatagrams,
        timers: LocalTimers,
        polling: LocalPolling,
        input: LocalInput,
        watches: LocalWatches,
        scripts: None,
      })
    }
  }
}

impl Services for LocalHost {
  type Listeners = LocalSocket;
  type Datagrams = LocalDatagrams;
  type Timers = LocalTimers;
  type Polling = LocalPolling;
  type Input = LocalInput;
  type Files = LocalFiles;
  type Watches = LocalWatches;
  type Clock = LiveClock;
  type CaptureClock = LinuxMonotonic;

  fn listeners(&mut self) -> &mut Self::Listeners {
    &mut self.listeners
  }

  fn datagrams(&mut self) -> &mut Self::Datagrams {
    &mut self.datagrams
  }

  fn timers(&mut self) -> &mut Self::Timers {
    &mut self.timers
  }

  fn polling(&mut self) -> &mut Self::Polling {
    &mut self.polling
  }

  fn input_polling(&mut self) -> (&mut Self::Input, &mut Self::Polling) {
    (&mut self.input, &mut self.polling)
  }

  fn files(&mut self) -> Result<Self::Files, Never> {
    Ok(LocalFiles)
  }

  fn watches(&mut self) -> &mut Self::Watches {
    &mut self.watches
  }

  fn queue_script(
    &mut self,
    script: &Script,
    display: &Path,
    xwayland: Option<&crate::xwayland::Server>,
  ) -> io::Result<()> {
    let worker = match &mut self.scripts {
      Some(worker) => worker,
      empty @ None => {
        let started = ScriptWorker::start()?;
        empty.insert(started)
      }
    };
    let Ok(mut command) = command_for(&script.program);
    let Ok(control_path) = crate::control::path(display);
    command
      .args(&script.args)
      .env("WAYLAND_DISPLAY", display)
      .env(crate::control::CONTROL_ENV, control_path)
      .env_remove("WAYLAND_SOCKET")
      .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
      .stdin(std::process::Stdio::null());

    match xwayland {
      Some(server) => {
        let Ok(authority) = server.authority();
        command
          .env("DISPLAY", format!(":{}", server.number))
          .env("XAUTHORITY", authority);
      }
      None => {
        command.env_remove("DISPLAY").env_remove("XAUTHORITY");
      }
    }

    match worker.submit.try_send(command) {
      Ok(()) => Ok(()),
      Err(TrySendError::Full(_)) => Err(io::Error::from(io::ErrorKind::WouldBlock)),
      Err(TrySendError::Disconnected(_)) => {
        self.scripts = None;
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
      }
    }
  }

  fn finish_scripts(&mut self) -> Result<(), Never> {
    drop(self.scripts.take());

    Ok(())
  }

  fn clock(&mut self) -> Result<Self::Clock, Never> {
    LiveClock::started()
  }

  fn capture_clock(&self) -> &Self::CaptureClock {
    &LinuxMonotonic
  }

  fn open_nested(&mut self) -> Result<Nested, SurfaceError> {
    let Ok(open) = Nested::open();

    console_operating_system::wayland::LocalWayland::run(open)
  }

  fn open_native(&mut self, framebuffer: &Path) -> io::Result<Native> {
    Native::open(framebuffer, &mut self.input)
  }

  #[cfg(feature = "kms")]
  fn open_kms(&mut self, card: PathBuf, settings: &OutputSettings) -> io::Result<NativeKms> {
    NativeKms::open(card, settings, &mut self.input)
  }

  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    expect(
      explicit026_env_read_once,
      reason = "the compositor reads these XKB defaults once when it creates a physical seat"
    )
  )]
  fn physical_seat(
    &mut self,
    position: Point<i32>,
    available: wl_seat::Capability,
  ) -> io::Result<Seat> {
    let layout = match std::env::var("XKB_DEFAULT_LAYOUT") {
      Ok(layout) => layout,
      Err(std::env::VarError::NotPresent | std::env::VarError::NotUnicode(_)) => "us".to_owned(),
    };
    let variant = match std::env::var("XKB_DEFAULT_VARIANT") {
      Ok(variant) => variant,
      Err(std::env::VarError::NotPresent | std::env::VarError::NotUnicode(_)) => String::new(),
    };
    let group = Group {
      layout: &layout,
      variant: &variant,
    };

    let Ok(open) = Seat::open(position, available, group);

    open.run(&mut (LocalFiles, LocalMemory))
  }
}

pub struct BoundPath<Files: FileSystem> {
  path: PathBuf,
  files: Files,
}

impl<Files: FileSystem> BoundPath<Files> {
  #[must_use]
  pub fn new(path: PathBuf, files: Files) -> Result<Self, Never> {
    Ok(Self { path, files })
  }
}

impl<Files: FileSystem> Drop for BoundPath<Files> {
  fn drop(&mut self) {
    match filesystem::remove_file(&self.path).run(&mut self.files) {
      Ok(()) => {}
      Err(fault) => console_core_logging::debug!("compositor: could not remove socket: {fault}"),
    }
  }
}
