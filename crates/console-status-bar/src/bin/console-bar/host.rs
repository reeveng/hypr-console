use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Instant;

use console_battery::alert_settings::levels;
use console_battery_alert_settings::LocalAlertSettings;
use console_bus::connection::{Connector, LocalBus};
use console_compositor::{LocalCompositor, socket::Connection};
use console_concurrency::{HostWorkers, Workers};
use console_core_atomic_writes::{LocalFiles, Reader};
use console_core_color::palette::{ThemeSettings, WearingError};
use console_core_computer_concepts::Equality;
use console_core_effect::LiveClock;
use console_core_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_never::Never;
use console_core_places::{LocalPlaces, Locations};
use console_core_time::MonotonicClock;
use console_draw_painting::text::{FontCatalog, LocalFontEnvironment};
use console_draw_surface::{LocalSurfaces, SurfaceProvider};
use console_events_client::ipc::{self, LocalEvents, Watch};
use console_events_client::subscription::{CallbackService, LocalSubscriptions};
use console_music_client::player::{self, Sound};
use console_onscreen::focus;
use console_operating_system::Effect;
use console_operating_system::battery::LocalBattery;
use console_operating_system::file_changes::{Directories, LocalWatches};
use console_operating_system::latch::{LocalWakeups, Wakeups};
use console_operating_system::program_runtime::commands::pressed_here;
use console_operating_system::resource_usage::LinuxUsage;
use console_operating_system_battery::charge;
use console_operating_system_resource_usage::{self, Usage};
use console_panel_user_interface::handoff;
use console_panel_user_interface::ui::theme::{LocalPalette, current_settings, spent_with};
use console_program_lifetime::threads::{LocalThreads, ThreadService};
use console_program_lifetime::{Detached, LocalChildren, Still};
use console_status_bar::applets::{self, Applet};
use console_status_bar::clock::{ClockServices, LocalClock};
use console_status_bar::dwindling::Watching;
use console_status_bar::notifications::{Waiting, notifications};
use console_status_bar::panels::Panel;
use console_status_bar::preferences::{self, Preferences};
use console_status_bar::reading::{Reading, StatusItem, battery_charge};
use console_status_bar::showing::{Filling, Wearing};
use console_status_bar::state::{self, Paused, Playing};
use console_status_bar::watch;
use console_waiting::clock::SystemMonotonicClock;

use super::readings::{Readings, Sample};
use super::{Content, ContentPaths, ContentSnapshot, ContentStyle};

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
  type Surfaces: SurfaceProvider;
  type Events: CallbackService;
  type Bus: Connector + Send + 'static;
  type Readings: Readings;
  type WallClock: ClockServices;

  fn places(&mut self) -> &mut Self::Places;

  fn compositor(&mut self) -> &mut Self::Compositor;

  fn surfaces(&mut self) -> &mut Self::Surfaces;

  fn events(&mut self) -> &mut Self::Events;

  fn wall_clock(&mut self) -> &mut Self::WallClock;

  fn clock_started(&mut self) -> Result<LiveClock, Never>;

  fn now(&self) -> Result<Instant, Never>;

  fn compositor_reader(&mut self) -> Result<Self::Compositor, Never>;

  fn panel_files(&mut self) -> Result<(Self::Places, Self::Files), Never>;

  fn resume_services(&mut self) -> Result<(Self::Bus, Self::Wakeups, LiveClock), Never>;

  fn workspace_feed(&mut self, wake: File, clock: LiveClock)
  -> Result<Option<Watch>, ipc::Error>;

  fn directories(&mut self) -> std::io::Result<Directories>;

  fn preferred_path(&mut self) -> Result<Option<PathBuf>, Never>;

  fn applet_paths(&mut self) -> Result<(Vec<PathBuf>, Option<PathBuf>), Never>;

  fn content_reader(
    &mut self,
    paths: ContentPaths,
    preferences: Preferences,
    style: ContentStyle,
  ) -> Result<impl FnMut() -> Result<Option<ContentSnapshot>, Never> + Send + 'static, Never>;

  fn theme(&mut self) -> Result<ThemeSettings, Never>;

  fn wearing(&mut self, theme: &ThemeSettings) -> Result<Wearing, WearingError>;

  fn listen_for_focus(&mut self) -> io::Result<UnixDatagram>;

  fn take_focus(&mut self) -> io::Result<()>;

  fn release_peer(&mut self) -> io::Result<()>;

  fn readings(&mut self) -> Result<Self::Readings, Never>;

  fn bar_ready(&mut self) -> io::Result<()>;

  fn request_panel(&mut self, panel: Panel) -> io::Result<Option<UnixStream>>;

  fn command(&mut self, program: InternalProgram) -> Result<Command, Never>;

  fn applet(&mut self, applet: &Applet) -> Result<Option<Command>, Never>;

  fn spawn(&mut self, command: &mut Command) -> io::Result<Detached>;

  fn ending(&mut self, process: std::num::NonZeroI32) -> std::io::Result<OwnedFd>;

  fn still(&mut self, program: &mut Detached) -> Result<Still, Never>;
}

pub(super) struct LocalHost {
  places: LocalPlaces,
  compositor: LocalCompositor,
  surfaces: LocalSurfaces,
  events: LocalSubscriptions,
  relay: LocalEvents,
  focus: focus::LocalFocus,
  wall_clock: LocalClock,
  wakeups: LocalWakeups,
  workers: HostWorkers,
}

impl Default for LocalHost {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      compositor: LocalCompositor::default(),
      surfaces: LocalSurfaces,
      events: LocalSubscriptions,
      relay: LocalEvents::default(),
      focus: focus::LocalFocus::default(),
      wall_clock: LocalClock,
      wakeups: LocalWakeups,
      workers: HostWorkers::default(),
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
    &mut self.workers
  }

  fn fonts(&mut self) -> Result<FontCatalog, Never> {
    LocalFontEnvironment::run(FontCatalog::for_another_draw_thread())
  }
}

impl Services for LocalHost {
  type Places = LocalPlaces;
  type Files = LocalFiles;
  type Compositor = LocalCompositor;
  type Surfaces = LocalSurfaces;
  type Events = LocalSubscriptions;
  type Bus = LocalBus;
  type Readings = LocalReadings;
  type WallClock = LocalClock;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn compositor(&mut self) -> &mut Self::Compositor {
    &mut self.compositor
  }

  fn surfaces(&mut self) -> &mut Self::Surfaces {
    &mut self.surfaces
  }

  fn events(&mut self) -> &mut Self::Events {
    &mut self.events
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
      None => Watch::session_with_clock(wake, ipc::Trace::Disabled, clock)
        .run(&mut self.relay)
        .map(Some),
    }
  }

  fn directories(&mut self) -> std::io::Result<Directories> {
    console_operating_system_file_watching::open()
      .run(&mut LocalWatches)
      .map_err(std::io::Error::from)
  }

  fn preferred_path(&mut self) -> Result<Option<PathBuf>, Never> {
    preferences::path()
  }

  fn applet_paths(&mut self) -> Result<(Vec<PathBuf>, Option<PathBuf>), Never> {
    let Ok(folders) = applets::folders();
    let Ok(live) = applets::live_folder();

    Ok((folders, live))
  }

  fn content_reader(
    &mut self,
    paths: ContentPaths,
    mut preferences: Preferences,
    mut style: ContentStyle,
  ) -> Result<impl FnMut() -> Result<Option<ContentSnapshot>, Never> + Send + 'static, Never> {
    Ok(move || {
      let Ok(theme) = LocalPalette::run(current_settings());
      let Ok(()) = style.update(theme);
      let Ok(()) = paths.load_preferences(&mut preferences);
      let Ok(content) = load_content(&paths, &preferences);

      Ok(Some(ContentSnapshot {
        content,
        wearing: style.wearing,
      }))
    })
  }

  fn theme(&mut self) -> Result<ThemeSettings, Never> {
    LocalPalette::run(current_settings())
  }

  fn wearing(&mut self, theme: &ThemeSettings) -> Result<Wearing, WearingError> {
    wearing(theme)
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

  fn readings(&mut self) -> Result<Self::Readings, Never> {
    Ok(LocalReadings::default())
  }

  fn bar_ready(&mut self) -> io::Result<()> {
    handoff::LocalHandoff::run(handoff::bar_ready())
  }

  fn request_panel(&mut self, panel: Panel) -> io::Result<Option<UnixStream>> {
    let Ok((program, arguments)) = panel.invocation();

    match panel {
      Panel::Keyboard => {
        use console_input_alphabets::keyboard_socket;

        keyboard_socket::LocalKeyboardSocket::run(keyboard_socket::toggle())?;
        Ok(None)
      }
      Panel::Calendar
      | Panel::Launcher
      | Panel::Clipboard
      | Panel::Music
      | Panel::Notifications
      | Panel::Settings(_) => {
        let Ok(name) = program.name();
        let Ok(bar) = InternalProgram::Bar.name();
        let Ok(route) = handoff::resident_panel(name, &arguments);
        let who = route.ok_or(io::ErrorKind::Unsupported)?;

        handoff::LocalHandoff::run(handoff::request_resident((who, bar), &arguments)).map(Some)
      }
    }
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

  fn ending(&mut self, process: std::num::NonZeroI32) -> std::io::Result<OwnedFd> {
    console_operating_system::processes::observe_exit(process)
  }

  fn still(&mut self, program: &mut Detached) -> Result<Still, Never> {
    program.still().run(&mut LocalChildren)
  }
}

pub(super) fn load_content(
  paths: &ContentPaths,
  preferences: &Preferences,
) -> Result<Content, Never> {
  let Ok(applets) = applets::enabled(&paths.manifests, &paths.applications, preferences);
  let Ok(arranged) = applets::arranged_slots(&applets, preferences, paths.live.as_deref());

  let Ok(slots) = console_status_bar::retained::AppletSlots::new(arranged, preferences);
  Ok(Content {
    preferences: preferences.clone(),
    applets,
    slots,
  })
}

fn wearing(theme: &ThemeSettings) -> Result<Wearing, WearingError> {
  let colors = LocalPalette::run(spent_with(theme))?;
  let wearing = Wearing::out_of(&colors)?;

  Ok(wearing)
}

impl ContentStyle {
  fn update(&mut self, theme: ThemeSettings) -> Result<(), Never> {
    match Equality::from(theme == self.theme) {
      Equality::Equal => {}
      Equality::Unequal => match wearing(&theme) {
        Ok(wearing) => *self = Self { theme, wearing },
        Err(fault) => console_core_logging::warn!("console-bar: loading theme: {fault}"),
      },
    }

    Ok(())
  }
}

#[derive(Default)]
pub(super) struct LocalReadings {
  dwindling: Watching,
  resources: LinuxUsage,
}

impl Readings for LocalReadings {
  fn resources(&mut self) -> Result<Usage, Never> {
    console_operating_system_resource_usage::Effect::run(
      console_operating_system_resource_usage::usage(),
      &mut self.resources,
    )
  }

  fn progress(&mut self) -> Result<Filling, Never> {
    let Ok(current) = console_notifications_client::LocalNotifications::run(
      console_notifications_client::updating::progress(),
    );

    Ok(match current {
      Some(update) => Filling::At(update.permille),
      None => Filling::None,
    })
  }

  fn status(&mut self, item: StatusItem) -> Result<Sample<Reading>, Never> {
    let Ok(usual) = watch::tick(item);

    Ok(match item {
      StatusItem::Battery => {
        let Ok(current) = LocalBattery::run(charge());
        let Ok(levels) = LocalAlertSettings::run(levels());
        let Ok(()) = Watching::record(current, levels).run(&mut self.dwindling);
        let Ok(quick) = self.dwindling.quick_poll();
        let Ok(value) = battery_charge(current);

        Sample {
          value,
          every: quick.or(usual),
        }
      }
      StatusItem::Bluetooth | StatusItem::Network | StatusItem::Sound => {
        let Ok(value) = item.reading(|| LocalBattery::run(charge()));

        Sample {
          value,
          every: usual,
        }
      }
    })
  }

  fn bell(&mut self) -> Result<Reading, Never> {
    let Ok(whole) = console_notifications_client::LocalNotifications::run(
      console_notifications_client::requests::load_inbox(),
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
}
