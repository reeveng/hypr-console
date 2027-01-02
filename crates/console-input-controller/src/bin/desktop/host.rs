//! Host services used by the desktop controller turn and its wait.

use console_operating_system_waiting::clock::Instant;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;

use console_operating_system::processor_boost::{BoostServices, LocalBoost};
use console_compositor::{LocalCompositor, socket::Connection};
use console_operating_system_atomic_writes::{LocalFiles, Reader, filesystem::FileSystem};
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_core_time::{Duration, MonotonicClock};
use console_input_controller::clock::{self, LocalTime};
use console_input_controller::mode::WakeState;
use console_operating_system::descriptor_wait::{LocalPolling, Polling, Wake};
use console_operating_system::file_changes::notifications;
use console_operating_system::input::{self, LocalInput};
use console_operating_system::latch::{self, Activity, LocalWakeups, Wakeups};
use console_operating_system::run_shared;
use console_operating_system::systemd;
use console_operating_system_descriptors::WatchSource;
use console_operating_system_waiting::clock::SystemMonotonicClock;

pub(super) trait Notifications: Polling {
  fn drain(&mut self, from: &OwnedFd) -> Result<Activity, Never>;
}

pub(super) trait Host: Notifications {
  type Input: input::Service;
  type Files: FileSystem + Reader;
  type Places: Locations;
  type Compositor: Connection;
  type Power: BoostServices;
  type Systemd: systemd::Service;
  type Wakeups: Wakeups;
  type ControllerTime: MonotonicClock<Instant = clock::Instant>;
  type Monotonic: MonotonicClock<Instant = Instant>;

  fn input(&mut self) -> &mut Self::Input;

  fn files(&mut self) -> &mut Self::Files;

  fn places(&mut self) -> &mut Self::Places;

  fn compositor(&mut self) -> &mut Self::Compositor;

  fn power(&mut self) -> &mut Self::Power;

  fn systemd(&mut self) -> &mut Self::Systemd;

  fn wakeups(&mut self) -> &mut Self::Wakeups;

  fn controller_time(&self) -> &Self::ControllerTime;

  fn monotonic(&self) -> &Self::Monotonic;

  fn awake(&mut self) -> Result<WakeState, Never>;

  fn changes(&mut self, bindings: Option<&Path>) -> Result<Option<OwnedFd>, Never>;
}

pub(super) struct LocalHost {
  input: LocalInput,
  files: LocalFiles,
  places: LocalPlaces,
  compositor: LocalCompositor,
  power: LocalBoost,
  systemd: systemd::LocalSystemd,
  wakeups: LocalWakeups,
}

impl Default for LocalHost {
  fn default() -> Self {
    Self {
      input: LocalInput,
      files: LocalFiles,
      places: LocalPlaces,
      compositor: LocalCompositor::default(),
      power: LocalBoost::default(),
      systemd: systemd::LocalSystemd::default(),
      wakeups: LocalWakeups,
    }
  }
}

impl Polling for LocalHost {
  fn wait(
    &mut self,
    descriptors: &mut [WatchSource<'_>],
    timeout: Option<Duration>,
  ) -> io::Result<Wake> {
    LocalPolling.wait(descriptors, timeout)
  }
}

impl Notifications for LocalHost {
  fn drain(&mut self, from: &OwnedFd) -> Result<Activity, Never> {
    run_shared(latch::drain_pending(), from)
  }
}

impl Host for LocalHost {
  type Input = LocalInput;
  type Files = LocalFiles;
  type Places = LocalPlaces;
  type Compositor = LocalCompositor;
  type Power = LocalBoost;
  type Systemd = systemd::LocalSystemd;
  type Wakeups = LocalWakeups;
  type ControllerTime = LocalTime;
  type Monotonic = SystemMonotonicClock;

  fn input(&mut self) -> &mut Self::Input {
    &mut self.input
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn compositor(&mut self) -> &mut Self::Compositor {
    &mut self.compositor
  }

  fn power(&mut self) -> &mut Self::Power {
    &mut self.power
  }

  fn systemd(&mut self) -> &mut Self::Systemd {
    &mut self.systemd
  }

  fn wakeups(&mut self) -> &mut Self::Wakeups {
    &mut self.wakeups
  }

  fn controller_time(&self) -> &Self::ControllerTime {
    &LocalTime
  }

  fn monotonic(&self) -> &Self::Monotonic {
    &SystemMonotonicClock
  }

  fn awake(&mut self) -> Result<WakeState, Never> {
    WakeState::detect()
  }

  fn changes(&mut self, bindings: Option<&Path>) -> Result<Option<OwnedFd>, Never> {
    let listening = match notifications::notifications() {
      Ok(listening) => listening,
      Err(fault) => {
        eprintln!(
          "controller-desktop: nothing plugged in will be looked for until something is pressed: {fault}"
        );

        return Ok(None);
      }
    };

    let input = input::device::INPUT;

    match notifications::watch_devices(&listening, Path::new(input)) {
      Ok(_watch) => {}
      Err(fault) => eprintln!("controller-desktop: {input}: {fault}"),
    }

    let folder = bindings.and_then(Path::parent);

    let Ok(()) = watch_bindings(&listening, folder);

    Ok(Some(OwnedFd::from(listening)))
  }
}

fn watch_bindings(listening: &std::fs::File, folder: Option<&Path>) -> Result<(), Never> {
  match folder.map(|directory| {
    (
      directory,
      notifications::watch_configuration(listening, directory),
    )
  }) {
    Some((_, Ok(_))) | None => Ok(()),
    Some((directory, Err(fault))) => {
      eprintln!(
        "controller-desktop: {}: {fault}; the bindings are read again at the next press",
        directory.display()
      );

      Ok(())
    }
  }
}
