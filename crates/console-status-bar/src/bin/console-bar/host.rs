use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Instant;

use console_application_music::player::{self, Sound};
use console_battery::alert_settings::levels;
use console_battery_alert_settings::LocalAlertSettings;
use console_bus::connection::{Connector, LocalBus};
use console_compositor::{LocalCompositor, socket::Connection};
use console_concurrency::{HostWorkers, Workers};
use console_core_atomic_writes::{LocalFiles, Reader};
use console_core_color::palette::{ThemeSettings, WearingError};
use console_core_effect::LiveClock;
use console_core_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_never::Never;
use console_core_places::{LocalPlaces, Locations};
use console_core_time::MonotonicClock;
use console_draw_painting::text::{FontCatalog, LocalFontEnvironment};
use console_draw_surface::{Connections, LocalWayland};
use console_events::ipc::{self, LocalEvents, Watch};
use console_events::subscription::{CallbackService, LocalSubscriptions};
use console_onscreen::focus;
use console_operating_system_battery::{Battery, charge};
use console_operating_system_battery_local::LocalBattery;
use console_operating_system_file_watching_local::{Directories, LocalWatches};
use console_operating_system_linux::Effect;
use console_operating_system_linux::latch::{LocalWakeups, Wakeups};
use console_operating_system_linux::program_runtime::commands::pressed_here;
use console_operating_system_process_supervision_local::{LocalSignals, ProcessSignals};
use console_panel_user_interface::ui::theme::{LocalPalette, current_settings, spent_with};
use console_program_lifetime::threads::{LocalThreads, ThreadService};
use console_program_lifetime::{Detached, LocalChildren, Still};
use console_status_bar::applets::{self, Applet};
use console_status_bar::clock::{ClockServices, LocalClock};
use console_status_bar::notifications::{Waiting, notifications};
use console_status_bar::preferences::{self, Preferences};
use console_status_bar::reading::{Reading, StatusItem};
use console_status_bar::showing::{Filling, Wearing};
use console_status_bar::state::{self, Paused, Playing};
use console_waiting::clock::SystemMonotonicClock;
use rustix::process::Pid;

use super::{Content, ContentFiles};

pub(super) trait WorkerServices {
  type Wakeups: Wakeups + Send + 'static;
  type Workers: Workers<StartError = io::Error>;
  type Threads: ThreadService;

  fn wakeups(&mut self) -> &mut Self::Wakeups;

  fn workers(&mut self) -> &mut Self::Workers;

  fn threads(&mut self) -> &mut Self::Threads;

  fn fonts(&mut self) -> Result<FontCatalog, Never>;
}

pub(super) trait Services: WorkerServices {
  type Places: Locations + Send + 'static;
  type Files: Reader + Send + 'static;
  type Compositor: Connection + Send + 'static;
  type Wayland: Connections;
  type Events: CallbackService;
  type Bus: Connector + Send + 'static;
  type Battery: Battery;
  type WallClock: ClockServices;

  fn places(&mut self) -> &mut Self::Places;

  fn compositor(&mut self) -> &mut Self::Compositor;

  fn wayland(&mut self) -> &mut Self::Wayland;

  fn events(&mut self) -> &mut Self::Events;

  fn battery(&mut self) -> &mut Self::Battery;

  fn alert_levels(&mut self) -> Result<console_battery::Levels, Never>;

  fn wall_clock(&mut self) -> &mut Self::WallClock;

  fn clock_started(&mut self) -> Result<LiveClock, Never>;

  fn now(&self) -> Result<Instant, Never>;

  fn compositor_reader(&mut self) -> Result<Self::Compositor, Never>;

  fn panel_files(&mut self) -> Result<(Self::Places, Self::Files), Never>;

  fn resume_services(&mut self) -> Result<(Self::Bus, Self::Wakeups, LiveClock), Never>;

  fn workspace_feed(&mut self, wake: File, clock: LiveClock)
  -> Result<Option<Watch>, ipc::Error>;

  fn directories(&mut self) -> rustix::io::Result<Directories>;

  fn preferred_path(&mut self) -> Result<Option<PathBuf>, Never>;

  fn applet_paths(&mut self) -> Result<(Vec<PathBuf>, Option<PathBuf>), Never>;

  fn read_content(&mut self, files: &ContentFiles, content: &mut Content) -> Result<(), Never>;

  fn theme(&mut self) -> Result<ThemeSettings, Never>;

  fn wearing(&mut self, theme: &ThemeSettings) -> Result<Wearing, WearingError>;

  fn listen_for_focus(&mut self) -> io::Result<UnixDatagram>;

  fn take_focus(&mut self) -> io::Result<()>;

  fn release_peer(&mut self) -> io::Result<()>;

  fn progress(&mut self) -> Result<Filling, Never>;

  fn status(&mut self, item: StatusItem) -> Result<Reading, Never>;

  fn sound_reader(
    &mut self,
  ) -> Result<impl FnMut() -> Result<Option<Reading>, Never> + Send + 'static, Never>;

  fn bell(&mut self) -> Result<Reading, Never>;

  fn music(&mut self) -> Result<Reading, Never>;

  fn command(&mut self, program: InternalProgram) -> Result<Command, Never>;

  fn applet(&mut self, applet: &Applet) -> Result<Option<Command>, Never>;

  fn spawn(&mut self, command: &mut Command) -> io::Result<Detached>;

  fn ending(&mut self, process: Pid) -> rustix::io::Result<OwnedFd>;

  fn still(&mut self, program: &mut Detached) -> Result<Still, Never>;
}

pub(super) struct LocalHost {
  places: LocalPlaces,
  compositor: LocalCompositor,
  wayland: LocalWayland,
  events: LocalSubscriptions,
  relay: LocalEvents,
  battery: LocalBattery,
  focus: focus::LocalFocus,
  wall_clock: LocalClock,
  wakeups: LocalWakeups,
  workers: HostWorkers,
  threads: LocalThreads,
}

impl Default for LocalHost {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      compositor: LocalCompositor::default(),
      wayland: LocalWayland,
      events: LocalSubscriptions,
      relay: LocalEvents::default(),
      battery: LocalBattery,
      focus: focus::LocalFocus::default(),
      wall_clock: LocalClock,
      wakeups: LocalWakeups,
      workers: HostWorkers,
      threads: LocalThreads,
    }
  }
}

impl WorkerServices for LocalHost {
  type Wakeups = LocalWakeups;
  type Workers = HostWorkers;
  type Threads = LocalThreads;

  fn wakeups(&mut self) -> &mut Self::Wakeups {
    &mut self.wakeups
  }

  fn workers(&mut self) -> &mut Self::Workers {
    &mut self.workers
  }

  fn threads(&mut self) -> &mut Self::Threads {
    &mut self.threads
  }

  fn fonts(&mut self) -> Result<FontCatalog, Never> {
    LocalFontEnvironment::run(FontCatalog::for_another_draw_thread())
  }
}

impl Services for LocalHost {
  type Places = LocalPlaces;
  type Files = LocalFiles;
  type Compositor = LocalCompositor;
  type Wayland = LocalWayland;
  type Events = LocalSubscriptions;
  type Bus = LocalBus;
  type Battery = LocalBattery;
  type WallClock = LocalClock;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn compositor(&mut self) -> &mut Self::Compositor {
    &mut self.compositor
  }

  fn wayland(&mut self) -> &mut Self::Wayland {
    &mut self.wayland
  }

  fn events(&mut self) -> &mut Self::Events {
    &mut self.events
  }

  fn battery(&mut self) -> &mut Self::Battery {
    &mut self.battery
  }

  fn alert_levels(&mut self) -> Result<console_battery::Levels, Never> {
    LocalAlertSettings::run(levels())
  }

  fn wall_clock(&mut self) -> &mut Self::WallClock {
    &mut self.wall_clock
  }

  fn clock_started(&mut self) -> Result<LiveClock, Never> {
    LiveClock::started()
  }

  fn now(&self) -> Result<Instant, Never> {
    SystemMonotonicClock.now()
  }

  fn compositor_reader(&mut self) -> Result<Self::Compositor, Never> {
    Ok(LocalCompositor::default())
  }

  fn panel_files(&mut self) -> Result<(Self::Places, Self::Files), Never> {
    Ok((LocalPlaces, LocalFiles))
  }

  fn resume_services(&mut self) -> Result<(Self::Bus, Self::Wakeups, LiveClock), Never> {
    let Ok(clock) = self.clock_started();

    Ok((LocalBus, LocalWakeups, clock))
  }

  fn workspace_feed(
    &mut self,
    wake: File,
    clock: LiveClock,
  ) -> Result<Option<Watch>, ipc::Error> {
    let Ok(native) = self.compositor.native_control();

    match native {
      Some(_control) => Ok(None),
      None => Watch::session_with_clock(wake, ipc::Trace::Quiet, clock)
        .run(&mut self.relay)
        .map(Some),
    }
  }

  fn directories(&mut self) -> rustix::io::Result<Directories> {
    console_operating_system_file_watching::open().run(&mut LocalWatches)
  }

  fn preferred_path(&mut self) -> Result<Option<PathBuf>, Never> {
    preferences::path()
  }

  fn applet_paths(&mut self) -> Result<(Vec<PathBuf>, Option<PathBuf>), Never> {
    let Ok(folders) = applets::folders();
    let Ok(live) = applets::live_folder();

    Ok((folders, live))
  }

  fn read_content(&mut self, files: &ContentFiles, content: &mut Content) -> Result<(), Never> {
    match &files.preferences {
      Some(at) => match Preferences::load(at) {
        Ok(preferences) => content.preferences = preferences,
        Err(error) => eprintln!("console-bar: {}: {error}", at.display()),
      },
      None => {}
    }

    let Ok(applets) = applets::discover(&files.manifests, &files.applications);
    let Ok(slots) = applets::slots(&applets, &content.preferences, files.live.as_deref());
    content.applets = applets;
    content.slots = slots;

    Ok(())
  }

  fn theme(&mut self) -> Result<ThemeSettings, Never> {
    LocalPalette::run(current_settings())
  }

  fn wearing(&mut self, theme: &ThemeSettings) -> Result<Wearing, WearingError> {
    let colors = LocalPalette::run(spent_with(theme))?;
    let wearing = Wearing::out_of(&colors)?;

    Ok(wearing)
  }

  fn listen_for_focus(&mut self) -> io::Result<UnixDatagram> {
    focus::Layer::Bar.listen().run(&mut self.focus)
  }

  fn take_focus(&mut self) -> io::Result<()> {
    focus::Layer::Bar.take().run(&mut self.focus)
  }

  fn release_peer(&mut self) -> io::Result<()> {
    focus::Layer::Bar.release_peer().run(&mut self.focus)
  }

  fn progress(&mut self) -> Result<Filling, Never> {
    let Ok(current) =
      console_notifications::LocalNotifications::run(console_notifications::updating::progress());

    Ok(match current {
      Some(update) => Filling::At(update.permille),
      None => Filling::None,
    })
  }

  fn status(&mut self, item: StatusItem) -> Result<Reading, Never> {
    item.reading(|| LocalBattery::run(charge()))
  }

  fn sound_reader(
    &mut self,
  ) -> Result<impl FnMut() -> Result<Option<Reading>, Never> + Send + 'static, Never> {
    Ok(|| {
      StatusItem::Sound
        .reading(|| LocalBattery::run(charge()))
        .map(Some)
    })
  }

  fn bell(&mut self) -> Result<Reading, Never> {
    let Ok(whole) = console_notifications::LocalNotifications::run(
      console_notifications::serving::load_inbox(),
    );
    let Ok(quiet) = whole.effective_do_not_disturb();
    let Ok(waiting) = Waiting::of(&whole.waiting, quiet);

    notifications(waiting)
  }

  fn music(&mut self) -> Result<Reading, Never> {
    let Ok(requested) = player::LocalPlayer::run(player::playing());
    let current = match requested {
      Some(current) => current,
      None => return state::music(Paused::No, Playing::None),
    };
    let playing = match current.sound {
      Sound::Stopped => Playing::None,
      Sound::Playing | Sound::Paused => Playing::Some,
    };
    let paused = match current.sound {
      Sound::Paused => Paused::Yes,
      Sound::Playing | Sound::Stopped => Paused::No,
    };

    state::music(paused, playing)
  }

  fn command(&mut self, program: InternalProgram) -> Result<Command, Never> {
    LocalInternalPrograms::run(program.command())
  }

  fn applet(&mut self, applet: &Applet) -> Result<Option<Command>, Never> {
    applet.command()
  }

  fn spawn(&mut self, command: &mut Command) -> io::Result<Detached> {
    let Ok(()) = pressed_here(command);
    let _ = command.stdout(Stdio::null()).stderr(Stdio::null());

    console_program_lifetime::let_go().run(command)
  }

  fn ending(&mut self, process: Pid) -> rustix::io::Result<OwnedFd> {
    LocalSignals.descriptor(process)
  }

  fn still(&mut self, program: &mut Detached) -> Result<Still, Never> {
    program.still().run(&mut LocalChildren)
  }
}
