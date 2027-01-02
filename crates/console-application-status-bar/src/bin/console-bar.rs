//! The bar this desktop draws itself.
//!
//!     console-bar
//!
//! waybar drew it until this file existed, and what waybar contributed was a
//! layer surface, a stylesheet and a loop that read a pipe: every word on the
//! bar was already ours, arriving as JSON on seven programs' standard output
//! and being matched again against a class name in CSS. What that cost is
//! written down in three places -- an icon whose meaning crossed out of Rust as
//! a word and back in as a selector, a stylesheet read once at startup so that
//! writing the palette did not reach a bar that was up, and no way at all to
//! say how long anything took, because the moment a label appeared happened
//! inside a loop this repository does not compile. All three are gone with it.
//!
//! **One process, not one per module with its own watcher.** Seven programs sat
//! on seven subscriptions to the same four sources and asked the compositor
//! seven times over what was on the screen. This shares one set of compositor
//! observations across the bar. That is most of the reason to do it at all:
//! a handheld pays for each of those wake-ups, and the bar is up for as long as
//! the session is.
//!
//! **It is not what a panel's statelessness argues against.** A panel is asked
//! for and should be born when it is asked for; a bar is always there by
//! definition, so one resident program drawing it loses no state property,
//! because there is no opening to be stateless across. What it holds is the
//! last thing each source said, which is a cache of someone else's facts
//! rather than a state anything decides from.
//!
//! **Nothing here decides anything about the bar.** `showing` says where each
//! slab lands and what a thumb on it hits, `holding` says which icon and which
//! tone, `reading` and `notifications` say what the machine answered. This is the
//! three machines those were written to be kept away from: a compositor, a
//! pile of subscriptions, and a clock.
//!
//! **Waking.** Every source is a channel of *ask again*, and a thread per
//! source writes to its own nonblocking pipe alongside the compositor's
//! socket. A compositor worker posts focus as soon as it is known and reads
//! the workspace list and layers separately from painting. Its state machine
//! coalesces invalidations that arrive while it is working.
//! Independent observers read status sources and reload applets and theme
//! settings, then wake the surface with completed snapshots.
//!
//! The compositor supplies the bar's length along the chosen edge. The font
//! size sets its depth, which the surface reserves for itself. Changing the
//! edge replaces the layer surface so the reserved room moves with it.
//!
//! **Update progress.** The engine writes progress to a file. The observer
//! reads after file changes and schedules another sample while the strip is
//! visible and filling. Inotify wakes the loop when an apply starts or the
//! current settings tab changes. If a folder is still missing, the watch
//! follows its nearest existing ancestor until the folder appears.
//!
//! The engine used to send `SIGRTMIN+4` to a pid the bar had written down, and
//! the bar blocked it and read it off a `signalfd`. That was a pid file, a name
//! checked against a truncated `comm`, and a signal whose default is to end
//! the bar if it lands before the mask is up -- all to say what the file
//! changing already says, to a bar that was reading the file anyway.
//!
//! A panel press sends a nonblocking request before repainting the bar.
//! The host draws concurrently. The bar watches the latest socket per panel,
//! so an older completion cannot settle a new toggle. A failed handoff
//! leaves the process start for after the bar has painted its feedback.
//!
//! **Everything a tap starts is reaped, and a child ending wakes the loop.**
//! Only the last program a tap started used to be held, for the lit icon's
//! sake, and every one before it was dropped without anyone waiting on it. A
//! hundred taps on the device was a hundred dead entries under the bar, one per
//! panel, for as long as the session lasted. They are all held now, each beside
//! the panel it was started for, and let go of as they end: the ending is told
//! to the bar's `panels` machine, and the compositor is asked again on the same
//! pass. Each one is watched through a pidfd in the same `poll`, because a
//! panel that ends between two things happening on the screen would otherwise
//! lie there until the clock next turned over. A pidfd rather than
//! `SIGCHLD`: a child that has ended and not been reaped is still there to be
//! opened, so asking again every pass cannot miss one, and nothing about it is
//! inherited by the panels it watches.

use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use console_core_color::palette::{PaletteError, ThemeSettings, WearingError};
use console_core_effect_hosted::{Cause, Clock, Context, Exit, LiveClock, portable};
use console_core_geometry::{Point, Size};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32};
use console_core_state_machine::{Service, SingleEffectMachine, SingleTransition};
use console_panel_user_interface::ui::surface::layer_focus::{Peer, Selection};
use console_panel_user_interface::ui::surface::standing::{Anchor, Closed, Keyboard, Margin, Room, Under, Wanted};
use console_panel_user_interface::ui::surface::{PointerEvent, Surface, SurfaceError, layer_focus};
use console_notifications_client::updating;
use console_device_visibility::focus;
use console_operating_system::file_changes::Directories;
use console_operating_system::latch;
use console_operating_system::{Effect, run_shared, unix_stream};
use console_operating_system_file_watching::{changed, refresh};
use console_panel_user_interface::layer_input;

use console_program_lifetime::{Detached, Still};
use console_application_status_bar::applets::Applet;
use console_application_status_bar::panels::{self, Panel, PanelEffect, PanelEvent};
use console_application_status_bar::preferences::{Placement, Preferences};
use console_application_status_bar::reading::StatusItem;
use console_application_status_bar::retained::{AppletSlots, Scene};
use console_application_status_bar::showing::{self, BarAction, Filling, Fitting, Rendered, Wearing};
use console_application_status_bar::state::{self, BarState, PressEffect};
use console_application_status_bar::watch;
use console_application_status_bar::{clock, preferences};
use std::collections::BTreeMap;

use host::{LocalHost, Services};

#[path = "console-bar/host.rs"]
mod host;

#[path = "console-bar/paint.rs"]
mod paint;
#[path = "console-bar/readings.rs"]
mod readings;

#[cfg(test)]
fn wait_for_worker(
  fd: std::os::fd::BorrowedFd<'_>,
  failure: &'static str,
) -> Result<(), Box<dyn std::error::Error>> {
  use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};

  let mut watched = [WatchSource::from((fd, Conditions::READABLE))];
  let timeout = console_core_time::Duration::new(2, 0);

  match wait_sources(&mut watched, Some(&timeout)) {
    Ok(1) => Ok(()),
    Ok(_) => Err(Box::from(failure)),
    Err(fault) => Err(Box::from(fault)),
  }
}

#[path = "console-bar/surfaces.rs"]
mod surfaces;
#[path = "console-bar/waking.rs"]
mod waking;
#[path = "console-bar/workspace_feed.rs"]
mod workspace_feed;

const GATHERING: Duration = Duration::from_millis(120);

const AT_MOST: Duration = Duration::from_secs(60);

console_core_failures::failure! {
  #[derive(Debug)]
  enum Cannot {
    Palette(why: WearingError) => "{why}",
    Pipe(why: std::io::Error) => "nothing to be woken down: {why}",
    Deaf(why: std::io::Error) => "nothing to hear an apply or a tab on: {why}",
    Screenless => "the compositor did not configure the bar geometry",
    Compositor(why: SurfaceError) => "{why}",
    WorkspaceFeed(why: Cause<console_device_events_client::ipc::Error>) => "workspace feed: {why}",
    CompositorWorker(why: Cause<std::io::Error>) => "compositor worker: {why}",
  }
}

impl std::error::Error for Cannot {}

impl From<WearingError> for Cannot {
  fn from(why: WearingError) -> Cannot {
    Cannot::Palette(why)
  }
}

impl From<PaletteError> for Cannot {
  fn from(why: PaletteError) -> Cannot {
    Cannot::Palette(WearingError::Palette(why))
  }
}

impl From<SurfaceError> for Cannot {
  fn from(why: SurfaceError) -> Cannot {
    Cannot::Compositor(why)
  }
}

fn main() -> ExitCode {
  let first = std::env::args_os().nth(1);
  let Ok(code) = launch::<LocalHost>(first).provide_default().run(&mut ());

  code
}

#[must_use = "this effect does nothing until it is run"]
fn launch<Dependency: Services>(
  first: Option<OsString>,
) -> impl Effect<ExitCode, Never, Dependency> {
  move |services: &mut Dependency| launch_with(first.as_deref(), services)
}

fn launch_with(first: Option<&OsStr>, services: &mut impl Services) -> Result<ExitCode, Never> {
  match Equality::from(first == Some(OsStr::new(focus::FLAG))) {
    Equality::Equal => return focus_bar(services),
    Equality::Unequal => {}
  }

  let Ok(ended) = drawing().run(services);

  Ok(match ended {
    Exit::Success(()) => ExitCode::SUCCESS,
    Exit::Failure(why) => {
      eprintln!("console-bar: {why}");

      ExitCode::FAILURE
    }
  })
}

fn focus_bar(services: &mut impl Services) -> Result<ExitCode, Never> {
  Ok(match services.take_focus() {
    Ok(()) => ExitCode::SUCCESS,
    Err(why) => {
      eprintln!("console-bar: focus: {why}");
      ExitCode::FAILURE
    }
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Woke {
  Resume,
  Sound,
  Bluetooth,
  Network,
  Battery,
  Notifications,
  Player,
}

fn wakes(item: StatusItem) -> Result<Woke, Never> {
  Ok(match item {
    StatusItem::Battery => Woke::Battery,
    StatusItem::Bluetooth => Woke::Bluetooth,
    StatusItem::Network => Woke::Network,
    StatusItem::Sound => Woke::Sound,
  })
}

#[derive(Clone)]
struct ContentPaths {
  preferences: Option<PathBuf>,
  manifests: Vec<PathBuf>,
  applications: Vec<PathBuf>,
  live: Option<PathBuf>,
}

impl ContentPaths {
  fn load_preferences(&self, preferences: &mut Preferences) -> Result<(), Never> {
    match &self.preferences {
      Some(at) => match Preferences::load(at) {
        Ok(loaded) => *preferences = loaded,
        Err(fault) => console_core_logging::warn!("console-bar: {}: {fault}", at.display()),
      },
      None => {}
    }

    Ok(())
  }
}

struct ContentFiles {
  paths: ContentPaths,
  folders: Vec<PathBuf>,
  hearing: Directories,
}

impl ContentFiles {
  fn open(services: &mut impl Services) -> Result<Self, Cannot> {
    let Ok(preferences) = services.preferred_path();
    let Ok((manifests, live)) = services.applet_paths();
    let Ok(applications) = console_device_locations::applications().run(services.places());
    let mut folders = manifests.clone();
    folders.extend(applications.iter().cloned());
    folders.extend(live.clone());
    folders.extend(
      preferences
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf),
    );
    let hearing = services.directories().map_err(Cannot::Deaf)?;
    let Ok(()) = run_shared(refresh(&folders), &hearing);
    Ok(Self {
      paths: ContentPaths {
        preferences,
        manifests,
        applications,
        live,
      },
      folders,
      hearing,
    })
  }
}

#[cfg(test)]
mod content_tests {
  use super::*;

  fn reload(files: &ContentFiles, content: &mut Content) -> Result<(), Never> {
    assert_eq!(
      heard_again(&files.hearing, &files.folders),
      Ok(FileEvents::Received)
    );
    let Ok(()) = files.paths.load_preferences(&mut content.preferences);
    let Ok(updated) = host::load_content(&files.paths, &content.preferences);
    *content = updated;

    Ok(())
  }

  fn install_obs_desktop_entry(
    applications: &Path,
  ) -> Result<PathBuf, Box<dyn std::error::Error>> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(applications),
    )?;
    let desktop_entry = applications.join("com.obsproject.Studio.desktop");
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &desktop_entry,
      b"[Desktop Entry]\nName=OBS Studio\n",
    ))?;

    Ok(desktop_entry)
  }

  #[test]
  fn creating_and_updating_applet_files_wakes_the_bar() -> Result<(), Box<dyn std::error::Error>>
  {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("bar-content-watch"),
    )?;
    let manifests = root.join("data/bar-applets");
    let live = root.join("runtime/bar-applets");
    let applications = root.join("applications");
    let at = root.join("status-bar.json");
    let hearing = console_operating_system::Effect::run(
      console_operating_system_file_watching::open(),
      &mut console_operating_system::file_changes::LocalWatches,
    )?;
    let files = ContentFiles {
      paths: ContentPaths {
        preferences: Some(at.clone()),
        manifests: vec![manifests.clone()],
        applications: vec![applications.clone()],
        live: Some(live.clone()),
      },
      folders: vec![root, manifests.clone(), live.clone(), applications.clone()],
      hearing,
    };
    let mut content = Content::default();
    let Ok(()) = run_shared(refresh(&files.folders), &files.hearing);

    let status = check_update(&manifests, &live, &at, &files, &mut content)?;
    let Ok(()) = reload(&files, &mut content);
    assert_eq!(content.slots.count(), Ok(0));

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &status,
      b"Visible again",
    ))?;
    let Ok(()) = reload(&files, &mut content);
    assert_eq!(content.slots.count(), Ok(1));

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &manifests.join("obs.json"),
      include_bytes!("../../../../files/usr/local/share/console/bar-applets/obs.json"),
    ))?;
    check_content(&applications, &at, &files, &mut content)
  }

  #[cfg(test)]
  fn check_update(
    manifests: &PathBuf,
    live: &PathBuf,
    at: &PathBuf,
    files: &ContentFiles,
    content: &mut Content,
  ) -> Result<PathBuf, Box<dyn std::error::Error>> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(manifests),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(
      &manifests.join("example.json"),
      br#"{"name":"Example"}"#,
    ))?;
    Preferences::update(at, |preferences| {
      preferences.placement = Placement::Bottom;
      let Ok(()) = preferences.toggle_applet("example");
    })?;
    let Ok(()) = reload(files, content);
    assert_eq!(content.preferences.placement, Placement::Bottom);
    assert_eq!(content.slots.count(), Ok(1));

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(live),
    )?;
    let status = live.join("example.txt");
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(&status, b""))?;
    Ok(status)
  }

  #[cfg(test)]
  fn check_content(
    applications: &PathBuf,
    at: &PathBuf,
    files: &ContentFiles,
    content: &mut Content,
  ) -> Result<(), Box<dyn std::error::Error>> {
    Preferences::update(at, |preferences| {
      let Ok(()) = preferences.toggle_applet("obs");
    })?;
    let Ok(()) = reload(files, content);
    assert_eq!(content.slots.count(), Ok(1));

    let desktop_entry = install_obs_desktop_entry(applications)?;
    let Ok(()) = reload(files, content);
    assert_eq!(content.slots.count(), Ok(2));

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(&desktop_entry),
    )?;
    let Ok(()) = reload(files, content);
    assert_eq!(content.slots.count(), Ok(1));

    Ok(())
  }
}

#[derive(Default)]
struct Content {
  preferences: Preferences,
  applets: Vec<Applet>,
  slots: AppletSlots,
}

struct ContentSnapshot {
  content: Content,
  wearing: Wearing,
}

struct ContentStyle {
  theme: ThemeSettings,
  wearing: Wearing,
}

fn observe_content(
  paths: &ContentPaths,
  preferences: &Preferences,
  style: ContentStyle,
  services: &mut impl Services,
) -> Result<Option<surfaces::Observer<ContentSnapshot>>, Never> {
  let Ok(read) = services.content_reader(paths.clone(), preferences.clone(), style);

  Ok(
    match surfaces::Observer::start(
      "bar applets and theme",
      &[Service::FileSystem, Service::Configuration],
      surfaces::Publish::Latest,
      read,
      services,
    ) {
      Ok(observer) => Some(observer),
      Err(fault) => {
        console_core_logging::warn!("console-bar: starting applet and theme refresh: {fault}");

        None
      }
    },
  )
}

#[must_use = "this effect does nothing until it is run"]
#[doc = "The wake receiver remains alive until both workers have joined."]
fn drawing<Dependency: Services>() -> impl Effect<Exit<(), Cannot>, Never, Dependency> {
  |services: &mut Dependency| {
    let resources = match BarServices::open(services) {
      Ok(resources) => resources,
      Err(fault) => return Ok(Exit::Failure(Cause::Fail(fault))),
    };

    Ok(drawing_with(&resources, services))
  }
}

struct BarServices {
  clock: LiveClock,
  panels: Directories,
  panel_folders: Vec<PathBuf>,
  content: ContentFiles,
}

impl BarServices {
  fn open(services: &mut impl Services) -> Result<Self, Cannot> {
    let panels = services.directories().map_err(Cannot::Deaf)?;
    let Ok(panel_folders) = heard_in(services.places());
    let Ok(()) = run_shared(refresh(&panel_folders), &panels);
    let content = ContentFiles::open(services)?;
    let Ok(clock) = services.clock_started();

    Ok(Self {
      clock,
      panels,
      panel_folders,
      content,
    })
  }
}

#[must_use]
fn drawing_with(resources: &BarServices, services: &mut impl Services) -> Exit<(), Cannot> {
  let latch::Latch { waiting, saying } = match latch::pipe().run(services.wakeups()) {
    Ok(pipe) => pipe,
    Err(fault) => return Exit::Failure(Cause::Fail(Cannot::Pipe(fault))),
  };
  let wake = run_shared(latch::duplicate_writer(), &saying);

  workspace_feed::scoped(
    &mut (resources, services),
    move |(open, host)| {
      let writer = wake.map_err(console_device_events_client::ipc::Error::from)?;

      host.workspace_feed(writer, open.clock)
    },
    |(_, host), context| {
      let Ok(workspace) = context.service();

      surfaces::Direct::start(saying, workspace.as_ref(), *host)
    },
    |(open, host), context| drawing_in_scope(&waiting, context, open, *host),
  )
}

fn drawing_in_scope(
  waiting: &OwnedFd,
  context: Context<(
    &Option<console_device_events_client::ipc::Watch>,
    &mut surfaces::Worker,
  )>,
  resources: &BarServices,
  services: &mut impl Services,
) -> Result<(), Cannot> {
  let Ok((workspace, surfaces)) = context.into_services();
  let turning = prepare_bar(resources, surfaces, services)?;
  let Ok(focus_requests) = focus_socket(services);
  let around = Around {
    clock: &resources.clock,
    hearing: &resources.panels,
    folders: &resources.panel_folders,
    focus_requests: focus_requests.as_ref(),
    content_files: &resources.content,
    workspace_wake: waiting,
    workspace: workspace.as_ref(),
  };
  drive_bar(turning, around, services)
}

fn drive_bar(
  turning: Turning<'_>,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<(), Cannot> {
  let ended = console_core_iteration::iterate((turning, services), |(turn, host)| {
    let Ok(next) = turned(turn, around, host);

    Ok(match next {
      Step::Again(after) => Step::Again((after, host)),
      Step::Halt(outcome) => Step::Halt(outcome),
    })
  });

  match ended {
    Ok(drawn) => drawn,
    Err(_endless) => Ok(()),
  }
}

fn focus_socket(services: &mut impl Services) -> Result<Option<UnixDatagram>, Never> {
  Ok(match services.listen_for_focus() {
    Ok(socket) => Some(socket),
    Err(error) => {
      eprintln!("console-bar: focus requests: {error}");
      None
    }
  })
}

fn start_paint(
  services: &mut impl Services,
) -> Result<
  (
    Vec<waking::Source>,
    surfaces::Observer<surfaces::Tab>,
    paint::Painter,
  ),
  Cannot,
> {
  let waking = sources(services).map_err(Cannot::Pipe)?;
  let visible = surfaces::settings_tab(services).map_err(Cannot::Pipe)?;
  let paint = paint::Painter::start(services).map_err(Cannot::Pipe)?;
  Ok((waking, visible, paint))
}

fn prepare_bar<'a>(
  resources: &BarServices,
  surfaces: &'a mut surfaces::Worker,
  services: &mut impl Services,
) -> Result<Turning<'a>, Cannot> {
  let Ok(theme) = services.theme();
  let wearing = services.wearing(&theme)?;
  let mut surface = Surface::connect().run(services.surfaces())?;
  let mut content = Content::default();
  let Ok(()) = resources
    .content
    .paths
    .load_preferences(&mut content.preferences);
  let Ok(content_feed) = observe_content(
    &resources.content.paths,
    &content.preferences,
    ContentStyle { theme, wearing },
    services,
  );
  let (mut waking, tab_reader, paint) = start_paint(services)?;
  let monitors = readings::Monitors::start(services, &mut waking).map_err(Cannot::Pipe)?;

  let Ok(fitting) = Fitting::for_thickness(content.preferences.thickness);

  let placement = content.preferences.placement;
  raised(&mut surface, fitting, placement, LayerMode::Passive)?;

  let Ok(when) = clock::current().run(services.wall_clock());
  let Ok(said) = clock::now().run(services.wall_clock());
  let Ok(held) = readings::initial(said);
  let Ok(controls) = layer_input::Controls::for_application(console_device_visibility::BAR);
  let turning = Turning {
    controls,
    surface,
    wearing,
    held,
    was: when,
    settling: Settling::No,
    paint,
    filling: Filling::None,
    started: Vec::new(),
    panel_requests: BTreeMap::new(),
    settings_tab: None,
    layers: Vec::new(),
    surfaces,
    tab_reader,
    monitors,
    selection: Selection::Idle,
    focus_layer: LayerMode::Passive,
    placement,
    fitting,
    content,
    content_feed,
    waking,
  };
  Ok(turning)
}

#[derive(Clone, Copy)]
enum LayerMode {
  Focused,
  Passive,
}

#[derive(Debug, PartialEq, Eq)]
enum FileEvents {
  Received,
  Idle,
}

enum AppletChange {
  Different,
  Same,
}

impl From<bool> for AppletChange {
  fn from(changed: bool) -> Self {
    match changed {
      true => Self::Different,
      false => Self::Same,
    }
  }
}

struct Turning<'a> {
  surface: Surface,
  wearing: Wearing,
  held: BarState,
  was: clock::Standing,
  settling: Settling,
  paint: paint::Painter,
  filling: Filling,
  started: Vec<Started>,
  panel_requests: BTreeMap<Panel, UnixStream>,
  settings_tab: Option<String>,
  layers: Vec<console_compositor::Layer>,
  surfaces: &'a mut surfaces::Worker,
  tab_reader: surfaces::Observer<surfaces::Tab>,
  monitors: readings::Monitors,
  selection: Selection<BarAction>,
  controls: layer_input::Controls,
  focus_layer: LayerMode,
  placement: Placement,
  fitting: Fitting,
  content: Content,
  content_feed: Option<surfaces::Observer<ContentSnapshot>>,
  waking: Vec<waking::Source>,
}

#[derive(Clone, Copy)]
struct Around<'a> {
  clock: &'a LiveClock,
  hearing: &'a Directories,
  folders: &'a [PathBuf],
  focus_requests: Option<&'a UnixDatagram>,
  content_files: &'a ContentFiles,
  workspace_wake: &'a OwnedFd,
  workspace: Option<&'a console_device_events_client::ipc::Watch>,
}

fn turned<'a>(
  mut turning: Turning<'a>,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<Step<Turning<'a>, Result<(), Cannot>>, Never> {
  match draw_and_wait(&mut turning, around, services) {
    Ok(Closed::Yes) => return Ok(Step::Halt(Ok(()))),
    Ok(Closed::No) => {}
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  }

  match process_input(&mut turning, around, services) {
    Ok(()) => {}
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  }

  let Ok(file_events) = heard_again(around.hearing, around.folders);

  let Ok(()) = reload_content(&mut turning, around.content_files, services.wakeups());
  let Ok(()) = refresh_turn(&mut turning, file_events, around, services);

  Ok(Step::Again(turning))
}

fn draw_and_wait(
  turning: &mut Turning<'_>,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<Closed, Cannot> {
  draw_turn(turning, paint::Turn::Refresh, services)?;
  let Ok(closed) = turning.surface.closed();

  match closed {
    Closed::Yes => Ok(Closed::Yes),
    Closed::No => {
      wait_for_turn(turning, around, services)?;
      Ok(Closed::No)
    }
  }
}

fn process_input(
  turning: &mut Turning<'_>,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<(), Cannot> {
  let Ok(previous) = turning.selection.target();
  let Ok(mut requested) = user_input(turning, around.focus_requests, services);
  let Ok(selected) = turning.selection.target();
  let Ok(pointer) = turning.paint.pointer_change(&turning.surface);
  let Ok(pressed) = turned_pressed(&requested);

  let Ok(()) = request_resident(&mut requested, turning, services);

  let frame = match (pressed, Equality::from(previous == selected), pointer) {
    (None, Equality::Equal, Equality::Equal) => Ok(()),
    (Some(_), _, _)
    | (None, Equality::Unequal, _)
    | (None, Equality::Equal, Equality::Unequal) => draw_turn(turning, paint::Turn::Input, services),
  };
  let Ok(()) = begun(requested, turning, services);

  frame
}

fn turned_pressed(requested: &[Requested]) -> Result<Option<PressEffect>, Never> {
  Ok(requested.iter().find_map(|request| match request {
    Requested::BuiltIn(
      effect @ (PressEffect::Panel(_) | PressEffect::Action(BarAction::Workspace(_))),
    ) => Some(*effect),
    Requested::BuiltIn(PressEffect::Action(_)) | Requested::Applet(_) => None,
  }))
}

fn request_resident(
  requested: &mut Vec<Requested>,
  turning: &mut Turning<'_>,
  services: &mut impl Services,
) -> Result<(), Never> {
  match requested.as_mut_slice() {
    [Requested::BuiltIn(PressEffect::Panel(effect @ PanelEffect::RequestResident(_)))] => {
      let Ok(pending) = start_panel(turning, *effect, 1, services);

      match pending {
        Some(fallback) => *effect = fallback,
        None => requested.clear(),
      }
    }
    _ => {}
  }

  Ok(())
}

enum Reservation {
  New,
  Existing,
}

#[doc = "Notify panels on a new reservation. Focus changes recreate the bar in the same space."]
fn draw_turn(
  turning: &mut Turning<'_>,
  turn: paint::Turn,
  services: &mut impl Services,
) -> Result<(), Cannot> {
  let wished = turning.content.preferences.placement;
  let Ok(fitting) = Fitting::for_thickness(turning.content.preferences.thickness);

  let reservation = draw_reservation(turning, wished, fitting)?;
  paint_turn(turning, turn, services)?;
  let Ok(change) = retain_selection(turning, reservation, services);

  match change {
    Equality::Unequal => {
      sync_focus_layer(turning)?;
      paint_turn(turning, paint::Turn::Input, services)
    }
    Equality::Equal => Ok(()),
  }
}

fn retain_selection(
  turning: &mut Turning<'_>,
  reservation: Reservation,
  services: &mut impl Services,
) -> Result<Equality, Never> {
  let Ok(before) = turning.selection.target();

  let Ok(picture) = turning.paint.picture();

  match picture {
    Some((_, actions)) => {
      let Ok(()) = announce_bar(reservation, services);
      let Ok(()) = turning.selection.keep(actions);
    }
    None => {}
  }

  let Ok(after) = turning.selection.target();

  Ok(Equality::from(after == before))
}

fn announce_bar(reservation: Reservation, services: &mut impl Services) -> Result<(), Never> {
  match reservation {
    Reservation::New => match services.bar_ready() {
      Ok(()) => {}
      Err(fault) => console_core_logging::debug!("console-bar: preparing panels: {fault}"),
    },
    Reservation::Existing => {}
  }

  Ok(())
}

fn draw_reservation(
  turning: &mut Turning<'_>,
  wished: Placement,
  fitting: Fitting,
) -> Result<Reservation, Cannot> {
  match Equality::from((turning.placement, turning.fitting) == (wished, fitting)) {
    Equality::Unequal => {
      turning.placement = wished;
      turning.fitting = fitting;
      let Ok(()) = turning.selection.release();
      turning.focus_layer = LayerMode::Passive;
      let Ok(()) = turning.paint.clear();
      let Ok(()) = turning.surface.perform(Surface::hide());

      raised(&mut turning.surface, fitting, wished, LayerMode::Passive)?;
    }
    Equality::Equal => {}
  }

  let Ok(previous) = turning.paint.picture();
  let reservation = previous.map_or(Reservation::New, |_| Reservation::Existing);
  sync_focus_layer(turning)?;
  Ok(reservation)
}

fn paint_turn(
  turning: &mut Turning<'_>,
  turn: paint::Turn,
  services: &mut impl Services,
) -> Result<(), Cannot> {
  let Ok(logical) = turning.surface.logical();
  // Surface::show waits for the compositor's configure or closure. Only
  // the configured layer knows its actual output, scale and reserved room.
  let room = match logical {
    Some(size) => size,
    None => match turning.surface.closed() {
      Ok(Closed::Yes) => return Ok(()),
      Ok(Closed::No) => return Err(Cannot::Screenless),
    },
  };
  let Ok(focus) = turning.selection.target();
  let Ok(filling) = paint_filling(turning);

  let Ok(slots) = turning.content.slots.for_room(room);
  let Ok(visible) = console_application_status_bar::retained::visible_state(
    &turning.held,
    turning.placement,
    turning.fitting,
    room,
  );
  turning.paint.draw(
    &mut turning.surface,
    turn,
    Scene {
      held: &visible,
      preferences: &turning.content.preferences,
      slots,
      wearing: turning.wearing,
      room,
      fitting: turning.fitting,
      filling,
      focus,
    },
    services,
  )?;

  Ok(())
}

fn paint_filling(turning: &mut Turning<'_>) -> core::result::Result<Filling, Never> {
  let Ok(visibility) = progress_visibility(turning);
  Ok(match visibility {
    preferences::Visibility::Shown => turning.filling,
    preferences::Visibility::Hidden => Filling::None,
  })
}

fn progress_visibility(turning: &Turning<'_>) -> Result<preferences::Visibility, Never> {
  turning
    .content
    .preferences
    .visibility(preferences::Item::UpdateProgress)
}

fn sync_focus_layer(turning: &mut Turning<'_>) -> Result<(), Cannot> {
  let Ok(target) = turning.selection.target();
  let layer = target
    .as_ref()
    .map_or(LayerMode::Passive, |_| LayerMode::Focused);

  match (turning.focus_layer, layer) {
    (LayerMode::Focused, LayerMode::Passive) | (LayerMode::Passive, LayerMode::Focused) => {
      let Ok(()) = turning.surface.perform(Surface::hide());
      raised(
        &mut turning.surface,
        turning.fitting,
        turning.placement,
        layer,
      )?;
      turning.focus_layer = layer;
      let Ok(()) = turning.paint.clear();
    }
    (LayerMode::Focused, LayerMode::Focused) | (LayerMode::Passive, LayerMode::Passive) => {}
  }

  Ok(())
}

fn wait_for_turn(
  turning: &mut Turning<'_>,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<(), Cannot> {
  let Ok(now) = around.clock.elapsed();
  let Ok(visibility) = progress_visibility(turning);
  let Ok(resources) = turning.content.preferences.resources_visibility();
  let Ok(due) = turning.monitors.due(visibility, resources);
  let Ok(wait) = waiting(due, turning.settling, now, services.wall_clock());
  let Ok(ending) = endings(&turning.started, services);
  let mut also = vec![around.hearing.as_fd(), around.content_files.hearing.as_fd()];
  let Ok(surface_wake) = turning.surfaces.wake(around.workspace_wake);
  let Ok(panels_wake) = turning.tab_reader.wake();
  also.extend(surface_wake);
  also.extend(panels_wake);
  let Ok(()) = turning.monitors.wakes(&mut also);

  match &turning.content_feed {
    Some(feed) => {
      let Ok(wake) = feed.wake();
      also.extend(wake);
    }
    None => {}
  }

  let Ok(paint_wake) = turning.paint.wake();
  also.extend(paint_wake);
  also.extend(turning.waking.iter().map(AsFd::as_fd));
  also.extend(ending.iter().map(AsFd::as_fd));
  also.extend(turning.panel_requests.values().map(AsFd::as_fd));
  also.extend(around.focus_requests.map(AsFd::as_fd));
  let Ok(focus_time) = services.now();
  let Ok(focus_timeout) = turning.selection.timeout(focus_time);
  let until = focus_timeout.map_or(wait, |focus| focus.min(wait));
  turning.surface.perform(Surface::wait(&also, Some(until)))?;

  Ok(())
}

fn read_focus(listening: Option<&UnixDatagram>) -> Result<Option<focus::Request>, Never> {
  let focus_request = match listening {
    Some(socket) => match run_shared(focus::heard(), socket) {
      Ok(request) => request,
      Err(fault) => {
        eprintln!("console-bar: could not read a focus request: {fault}");

        None
      }
    },
    None => None,
  };
  Ok(focus_request)
}

fn observe_focus(
  turning: &mut Turning<'_>,
  listening: Option<&UnixDatagram>,
  services: &mut impl Services,
) -> Result<Option<focus::Request>, Never> {
  let Ok(focus_request) = read_focus(listening);
  let Ok(owns_keyboard) = turning.surface.keyboard_focus();
  let Ok(at) = services.now();
  let Ok(()) = turning.selection.observe(owns_keyboard, at);

  match focus_request {
    Some(focus::Request::Release) => {
      let Ok(()) = turning.selection.release();
    }
    Some(focus::Request::Take) | None => {}
  }

  Ok(focus_request)
}

fn take_focus(
  selection: &mut Selection<BarAction>,
  focus_request: Option<focus::Request>,
  actions: &[BarAction],
  services: &mut impl Services,
) -> Result<(), Never> {
  match focus_request {
    Some(focus::Request::Take) => {
      let Ok(entered) = services.now();
      let Ok(peer) = selection.request(actions, entered);

      match peer {
        Peer::Release => {
          let _peer_may_be_absent = services.release_peer();
        }
        Peer::Keep => {}
      }
    }
    Some(focus::Request::Release) | None => {}
  }

  Ok(())
}

fn activated(
  selection: &mut Selection<BarAction>,
  keys: impl IntoIterator<Item = layer_focus::Command>,
  actions: &[BarAction],
) -> Result<Option<BarAction>, Never> {
  for key in keys {
    let Ok(activated) = selection.pressed(key, actions);

    match activated {
      Some(action) => {
        let Ok(()) = selection.release();
        return Ok(Some(action));
      }
      None => {}
    }
  }

  Ok(None)
}

fn user_input(
  turning: &mut Turning<'_>,
  listening: Option<&UnixDatagram>,
  services: &mut impl Services,
) -> Result<Vec<Requested>, Never> {
  let Ok(focus_request) = observe_focus(turning, listening, services);
  let Ok(picture) = turning.paint.picture();
  let (drawn, actions) = match picture {
    Some(current) => current,
    None => return Ok(Vec::new()),
  };

  let mut requested = Vec::new();
  let Ok(presses) = turning.surface.physical_key_presses();
  let Ok(keys) = turning.controls.commands(presses);
  let Ok(pressed) = activated(&mut turning.selection, keys, actions);
  let Ok(tapped) = tapped(&mut turning.surface, drawn, &mut turning.selection);

  for action in pressed.into_iter().chain(tapped) {
    let Ok(()) = queue(
      action,
      &mut turning.held,
      &turning.content.applets,
      &mut requested,
    );
  }

  let Ok(()) = take_focus(&mut turning.selection, focus_request, actions, services);

  Ok(requested)
}

fn reload_content(
  turning: &mut Turning<'_>,
  files: &ContentFiles,
  wakeups: &mut impl latch::Wakeups,
) -> Result<(), Never> {
  let Ok(events) = heard_again(&files.hearing, &files.folders);
  let feed = match &mut turning.content_feed {
    Some(feed) => feed,
    None => return Ok(()),
  };

  let Ok(snapshot) = observe_changes(feed, events, wakeups);
  let ContentSnapshot { content, wearing } = match snapshot {
    Some(observed) => observed,
    None => return Ok(()),
  };
  reload_content_with_wearing(turning, content, wearing)
}

fn observe_changes(
  feed: &mut surfaces::Observer<ContentSnapshot>,
  events: FileEvents,
  wakeups: &mut impl latch::Wakeups,
) -> Result<Option<ContentSnapshot>, Never> {
  match events {
    FileEvents::Received => {
      let Ok(()) = feed.refresh();
    }
    FileEvents::Idle => {}
  }

  feed.observed(wakeups)
}

fn reload_content_with_wearing(
  turning: &mut Turning<'_>,
  content: Content,
  wearing: Wearing,
) -> Result<(), Never> {
  let Ok(target) = turning.selection.target();

  match target {
    Some(BarAction::Applet(position)) => {
      let Ok(offset) = index(position);
      let previous = turning.content.applets.get(offset);

      match AppletChange::from(content.applets.get(offset) != previous) {
        AppletChange::Different => {
          let Ok(()) = turning.selection.release();
        }
        AppletChange::Same => {}
      }
    }
    Some(_) | None => {}
  }

  turning.wearing = wearing;
  turning.content = content;

  Ok(())
}

fn refresh_turn(
  turning: &mut Turning<'_>,
  file_events: FileEvents,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<(), Never> {
  let Ok((running, mut ended)) = reaped(std::mem::take(&mut turning.started), services);
  turning.started = running;
  let Ok(()) = completed_requests(&mut turning.panel_requests, &mut ended);
  let Ok(woke) = refresh_turn_woke(turning);

  turning.settling = woke.first().map_or(Settling::No, |_| Settling::Yes);

  match (ended.as_slice(), &file_events) {
    ([], FileEvents::Idle) => {}
    ([_, ..], _) | ([], FileEvents::Received) => {
      let Ok(()) = turning.surfaces.refresh();
      let Ok(()) = turning.tab_reader.refresh();
    }
  }

  for panel in ended {
    let Ok(_starts_nothing) = turning.held.told(PanelEvent::Ended(panel));
  }

  let Ok(()) = refresh_surfaces(turning, around, services.wakeups());
  let Ok(elapsed) = around.clock.elapsed();
  let Ok(()) = turning
    .monitors
    .update(elapsed, &woke, &mut turning.held, services.wakeups());
  let Ok(visible) = turning.content.preferences.resources_visibility();
  let Ok(()) =
    turning
      .monitors
      .resources(elapsed, visible, &mut turning.held.resources, services);
  refresh_clock(turning, file_events, elapsed, services)
}

fn refresh_turn_woke(
  turning: &mut Turning<'_>,
) -> Result<std::collections::BTreeSet<Woke>, Never> {
  let Ok(mut woke) = waking::take_woken(&mut turning.waking);

  match Equality::from(woke.remove(&Woke::Resume)) {
    Equality::Equal => {
      woke.extend([Woke::Battery, Woke::Network, Woke::Sound, Woke::Bluetooth]);
    }
    Equality::Unequal => {}
  }

  Ok(woke)
}

fn refresh_clock(
  turning: &mut Turning<'_>,
  file_events: FileEvents,
  elapsed: Duration,
  services: &mut impl Services,
) -> Result<(), Never> {
  let Ok(now) = clock::current().run(services.wall_clock());
  let changed = Equality::from(now == turning.was);

  match changed {
    Equality::Equal => {}
    Equality::Unequal => {
      let Ok(said) = clock::now().run(services.wall_clock());

      turning.held.clock = said;
      turning.was = now;
    }
  }

  let refresh = match (changed, file_events) {
    (Equality::Unequal, _) | (Equality::Equal, FileEvents::Received) => {
      readings::Trigger::Changed
    }
    (Equality::Equal, FileEvents::Idle) => readings::Trigger::Poll,
  };
  let Ok(visibility) = progress_visibility(turning);
  let Ok(latest) = turning
    .monitors
    .progress(elapsed, refresh, visibility, services.wakeups());

  refresh_clock_with_latest(turning, latest)
}

fn refresh_clock_with_latest(
  turning: &mut Turning<'_>,
  latest: Option<Filling>,
) -> Result<(), Never> {
  match latest {
    Some(filling) => turning.filling = filling,
    None => {}
  }

  Ok(())
}

fn refresh_surfaces(
  turning: &mut Turning<'_>,
  around: Around<'_>,
  wakeups: &mut impl latch::Wakeups,
) -> Result<(), Never> {
  let Ok(surfaces::Observations {
    front,
    workspaces,
    layers,
  }) = turning
    .surfaces
    .observed(around.workspace_wake, around.workspace, wakeups);
  let Ok(()) = turning.held.observed_workspaces(workspaces, front);
  let Ok(observed) = turning.tab_reader.observed(wakeups);
  if layers.is_none() && observed.is_none() {
    return Ok(());
  }
  if let Some(current) = layers {
    turning.layers = current;
  }
  match observed {
    Some(Ok(title)) => turning.settings_tab = title,
    Some(Err(fault)) => {
      console_core_logging::warn!("console-bar: could not read the settings tab: {fault}");
    }
    None => {}
  }

  let Ok(up) = panels::on_screen(&turning.layers, turning.settings_tab.as_deref());
  let Ok(_no_commands) = turning.held.told(PanelEvent::Shown(up));

  Ok(())
}

fn raised(
  surface: &mut Surface,
  fitting: Fitting,
  placement: Placement,
  layer: LayerMode,
) -> Result<(), Cannot> {
  let Ok(tall) = fitting.height();
  let Ok(wide) = fitting.sidebar_width();
  let Ok(margin) = Margin::none();
  let horizontal = Size {
    width: 0,
    height: tall,
  };
  let vertical = Size {
    width: wide,
    height: 0,
  };
  let Ok((anchor, size)) = raised_anchor(placement, horizontal, vertical);

  let (namespace, keyboard, under) = match layer {
    LayerMode::Focused => {
      let Ok(namespace) = focus::Layer::Bar.namespace();

      (namespace, Keyboard::Takes, Under::None)
    }
    LayerMode::Passive => (showing::WHO, Keyboard::Declines, Under::Anything),
  };

  surface.perform(Surface::show(&Wanted {
    namespace: namespace.to_owned(),
    anchor,
    size,
    margin,
    keyboard,
    room: Room::Reserves,
    under,
  }))?;

  Ok(())
}

fn raised_anchor(
  placement: Placement,
  horizontal: Size<u32>,
  vertical: Size<u32>,
) -> core::result::Result<(Anchor, Size<u32>), Never> {
  Ok(match placement {
    Placement::Top => (Anchor::Top, horizontal),
    Placement::Bottom => (Anchor::Bottom, horizontal),
    Placement::Left => (Anchor::Left, vertical),
    Placement::Right => (Anchor::Right, vertical),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settling {
  Yes,
  No,
}

fn heard_in(places: &mut impl console_device_locations::Locations) -> Result<Vec<PathBuf>, Never> {
  let Ok(progress) = updating::at().run(places);
  let tab = match console_device_visibility::note().run(places) {
    Ok(note) => Some(note),
    Err(fault) => {
      eprintln!("console-bar: which tab is in front will not be heard: {fault}");

      None
    }
  };

  Ok(
    [Some(progress), tab]
      .into_iter()
      .flatten()
      .flat_map(|file| file.parent().map(Path::to_path_buf))
      .collect(),
  )
}

fn heard_again(hearing: &Directories, folders: &[PathBuf]) -> Result<FileEvents, Never> {
  Ok(match run_shared(changed(folders), hearing) {
    Ok(Some(_invalidation)) => {
      let Ok(()) = run_shared(refresh(folders), hearing);

      FileEvents::Received
    }
    Ok(None) => FileEvents::Idle,
    Err(fault) => {
      console_core_logging::warn!("console-bar: could not read file changes: {fault}");

      FileEvents::Idle
    }
  })
}

fn endings(started: &[Started], services: &mut impl Services) -> Result<Vec<OwnedFd>, Never> {
  let mut descriptors = Vec::new();

  for Started { program, .. } in started {
    let Ok(id) = program.id();
    let Ok(raw) = fitted::<u32, i32>(id);

    match std::num::NonZeroI32::new(raw) {
      Some(pid) => match services.ending(pid) {
        Ok(ending) => descriptors.push(ending),
        Err(fault) => {
          eprintln!(
            "console-bar: {id} will be reaped when something else wakes the bar: {fault}"
          );
        }
      },
      None => {}
    }
  }

  Ok(descriptors)
}

fn waiting(
  soonest: Option<Duration>,
  settling: Settling,
  now: Duration,
  wall: &mut impl clock::ClockServices,
) -> Result<Duration, Never> {
  match settling {
    Settling::Yes => return Ok(GATHERING),
    Settling::No => {}
  }

  let Ok(minute) = clock::until_the_minute_turns().run(wall);

  let until = match soonest {
    Some(soonest_2) => soonest_2.within_limits_subtract(now).min(minute),
    None => minute,
  };

  Ok(until.clamp(Duration::from_millis(1), AT_MOST))
}

fn tapped(
  surface: &mut Surface,
  drawn: &Rendered,
  selection: &mut Selection<BarAction>,
) -> Result<Vec<BarAction>, Never> {
  let Ok(pointer_events) = surface.pointer_events();
  let mut requested = Vec::new();

  for event in pointer_events {
    let at = match event {
      PointerEvent::Up
      | PointerEvent::Cancelled
      | PointerEvent::Left
      | PointerEvent::Moved { .. }
      | PointerEvent::Scrolled { .. }
      | PointerEvent::Pinched { .. } => continue,
      PointerEvent::Down { at } => at,
    };
    let Ok(()) = selection.release();
    let Ok(across) = toward_zero_i32(at.0);
    let Ok(down) = toward_zero_i32(at.1);
    let Ok(on) = drawn.on(Point { x: across, y: down });

    match on {
      Some(action) => requested.push(action),
      None => {}
    }
  }

  Ok(requested)
}

struct Started {
  panel: Option<Panel>,
  program: Detached,
}

enum Requested {
  BuiltIn(PressEffect),
  Applet(Applet),
}

fn queue(
  action: BarAction,
  held: &mut BarState,
  applets: &[Applet],
  requested: &mut Vec<Requested>,
) -> Result<(), Never> {
  match action {
    BarAction::Applet(position) => {
      let Ok(offset) = index(position);

      match applets.get(offset) {
        Some(applet) => requested.push(Requested::Applet(applet.clone())),
        None => {}
      }
    }
    BarAction::Calendar
    | BarAction::Launcher
    | BarAction::Keyboard
    | BarAction::Clipboard
    | BarAction::Workspace(_)
    | BarAction::Settings(_)
    | BarAction::Music
    | BarAction::Notifications
    | BarAction::Menu(_)
    | BarAction::Volume(_)
    | BarAction::Power(_) => {
      let Ok(asked) = held.pressed(action);
      requested.push(Requested::BuiltIn(asked));
    }
  }

  Ok(())
}

fn begun(
  requested: Vec<Requested>,
  turning: &mut Turning<'_>,
  services: &mut impl Services,
) -> Result<(), Never> {
  for request in requested {
    let Ok(started) = dispatch(request, turning, services);

    match started {
      Some(program) => {
        turning.started.push(Started {
          panel: None,
          program,
        });
      }
      None => {}
    }
  }

  Ok(())
}

fn dispatch(
  request: Requested,
  turning: &mut Turning<'_>,
  services: &mut impl Services,
) -> Result<Option<Detached>, Never> {
  match request {
    Requested::BuiltIn(PressEffect::Action(BarAction::Workspace(id))) => {
      let Ok(()) = turning.surfaces.switch(id);
      Ok(None)
    }
    Requested::BuiltIn(PressEffect::Panel(effect)) => {
      let Ok(pending) = start_panel(turning, effect, 2, services);
      let Ok(()) = begun_for_built_in(pending);
      Ok(None)
    }
    Requested::BuiltIn(PressEffect::Action(action)) => doing(action, services),
    Requested::Applet(applet) => {
      let Ok(command) = services.applet(&applet);
      launch_applet(command, services)
    }
  }
}

fn launch_applet(
  command: Option<Command>,
  services: &mut impl Services,
) -> Result<Option<Detached>, Never> {
  match command {
    Some(program) => start(program, services),
    None => Ok(None),
  }
}

fn begun_for_built_in(pending: Option<PanelEffect>) -> Result<(), Never> {
  match pending {
    Some(extra) => {
      console_core_logging::warn!("console-bar: unexpected panel effect {extra:?}")
    }
    None => {}
  }

  Ok(())
}

fn start_panel(
  turning: &mut Turning<'_>,
  effect: PanelEffect,
  limit: u32,
  services: &mut impl Services,
) -> Result<Option<PanelEffect>, Never> {
  let first = SingleTransition {
    state: std::mem::take(&mut turning.held.panels),
    effect: Some(effect),
  };
  let Ok(received) = turning.surface.pending_input();
  let mut driver = PanelDriver {
    received,
    started: &mut turning.started,
    requests: &mut turning.panel_requests,
    visible: &mut turning.tab_reader,
    services,
  };
  let (state, pending) =
    match panels::Panels::resume(first, limit, perform_panel).run(&mut driver) {
      Ok(settled) => (settled, None),
      Err(next) => (next.state, next.effect),
    };
  turning.held.panels = state;

  Ok(pending)
}

struct PanelDriver<'a, Host> {
  received: Option<Duration>,
  started: &'a mut Vec<Started>,
  requests: &'a mut BTreeMap<Panel, UnixStream>,
  visible: &'a mut surfaces::Observer<surfaces::Tab>,
  services: &'a mut Host,
}

#[must_use = "this effect does nothing until it is run"]
fn perform_panel<'a, Host: Services>(
  effect: PanelEffect,
) -> impl portable::Effect<PanelEvent, Never, PanelDriver<'a, Host>> {
  move |driver: &mut PanelDriver<'a, Host>| {
    let panel = match effect {
      PanelEffect::Start(panel) | PanelEffect::RequestResident(panel) => panel,
    };

    for previous in driver
      .started
      .iter_mut()
      .reject(|old| old.panel != Some(panel))
    {
      previous.panel = None;
    }

    match effect {
      PanelEffect::RequestResident(_) => resident_sent(
        panel,
        driver.requests,
        driver.services.request_panel(panel, driver.received),
      ),
      PanelEffect::Start(_) => driver.launch(panel),
    }
  }
}

impl<Host: Services> PanelDriver<'_, Host> {
  fn launch(&mut self, panel: Panel) -> Result<PanelEvent, Never> {
    let Ok((internal, arguments)) = panel.invocation();
    let Ok(mut command) = self.services.command(internal);
    let _ = command.args(arguments);
    let Ok(begun) = start(command, self.services);
    let Ok(()) = self.visible.refresh();

    match begun {
      Some(program) => {
        self.started.push(Started {
          panel: Some(panel),
          program,
        });
        Ok(PanelEvent::Dispatched)
      }
      None => Ok(PanelEvent::Ended(panel)),
    }
  }
}

fn resident_sent(
  panel: Panel,
  pending: &mut BTreeMap<Panel, UnixStream>,
  sent: std::io::Result<Option<UnixStream>>,
) -> Result<PanelEvent, Never> {
  let _previous = pending.remove(&panel);

  Ok(match sent {
    Ok(Some(request)) => {
      let _old = pending.insert(panel, request);
      PanelEvent::Dispatched
    }
    Ok(None) => PanelEvent::Dispatched,
    Err(fault) => {
      console_core_logging::debug!("console-bar: {panel:?} handoff failed: {fault}");
      PanelEvent::ResidentUnavailable(panel)
    }
  })
}

fn completed_requests(
  pending: &mut BTreeMap<Panel, UnixStream>,
  ended: &mut Vec<Panel>,
) -> Result<(), Never> {
  use console_operating_system_descriptors::IoCondition;
  let completed = pending.extract_if(.., |panel, stream| {
    match run_shared(unix_stream::read_available(&mut [0]), stream) {
      Err(fault) => match IoCondition::from(fault.kind()) {
        IoCondition::WouldBlock | IoCondition::Interrupted => false,
        IoCondition::Other => {
          console_core_logging::debug!("console-bar: {panel:?} request ended: {fault}");
          true
        }
      },
      Ok(_) => true,
    }
  });
  ended.extend(completed.map(|(panel, _stream)| panel));

  Ok(())
}

#[cfg(test)]
mod request_tests {
  use super::*;

  #[test]
  fn keyboard_activation_releases_the_bar_before_the_next_key() {
    use layer_focus::Command::{Activate, Next, Previous};

    let actions = [BarAction::Launcher, BarAction::Calendar];
    let mut selection = Selection::Selected(BarAction::Launcher);
    let keys = [Next, Activate, Previous, Activate];
    assert_eq!(
      activated(&mut selection, keys, &actions),
      Ok(Some(BarAction::Calendar))
    );
    assert_eq!(selection, Selection::Idle);
  }

  #[test]
  fn only_the_last_request_for_each_panel_can_end_its_toggle() -> std::io::Result<()> {
    let (first, old_host) = UnixStream::pair()?;
    let (second, host) = UnixStream::pair()?;
    let (calendar, other) = UnixStream::pair()?;
    let mut pending = BTreeMap::new();
    let mut ended = Vec::new();

    for (panel, stream) in [
      (Panel::Launcher, first),
      (Panel::Calendar, calendar),
      (Panel::Launcher, second),
    ] {
      assert_eq!(
        resident_sent(panel, &mut pending, Ok(Some(stream))),
        Ok(PanelEvent::Dispatched)
      );
    }

    drop(old_host);
    drop(other);
    let Ok(()) = completed_requests(&mut pending, &mut ended);
    assert_eq!(ended, [Panel::Calendar]);
    drop(host);
    let Ok(()) = completed_requests(&mut pending, &mut ended);
    let Ok(()) = completed_requests(&mut pending, &mut ended);
    assert_eq!(ended, [Panel::Calendar, Panel::Launcher]);
    Ok(())
  }

  #[test]
  fn a_failed_send_stops_watching_the_previous_request() -> std::io::Result<()> {
    let (first, old_host) = UnixStream::pair()?;
    let mut pending = BTreeMap::from([(Panel::Launcher, first)]);
    let unavailable = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
    assert_eq!(
      resident_sent(Panel::Launcher, &mut pending, Err(unavailable)),
      Ok(PanelEvent::ResidentUnavailable(Panel::Launcher))
    );
    drop(old_host);
    assert!(pending.is_empty());
    Ok(())
  }
}

fn reaped(
  started: Vec<Started>,
  services: &mut impl Services,
) -> Result<(Vec<Started>, Vec<Panel>), Never> {
  let mut running = Vec::new();
  let mut ended = Vec::new();

  for Started { panel, mut program } in started {
    let Ok(still) = services.still(&mut program);

    match still {
      Still::Running => running.push(Started { panel, program }),
      Still::Ended => ended.extend(panel),
    }
  }

  Ok((running, ended))
}

fn doing(action: BarAction, services: &mut impl Services) -> Result<Option<Detached>, Never> {
  let starting = match action {
    BarAction::Launcher
    | BarAction::Keyboard
    | BarAction::Clipboard
    | BarAction::Music
    | BarAction::Notifications
    | BarAction::Calendar
    | BarAction::Settings(_) => return Ok(None),
    BarAction::Volume(volume) => {
      let Ok(command) = volume.command();

      command
    }
    BarAction::Power(power) => {
      let Ok(command) = power.command();

      command
    }
    BarAction::Workspace(_) | BarAction::Menu(_) | BarAction::Applet(_) => return Ok(None),
  };

  start(starting, services)
}

fn start(mut starting: Command, services: &mut impl Services) -> Result<Option<Detached>, Never> {
  Ok(match services.spawn(&mut starting) {
    Ok(started) => Some(started),
    Err(why) => {
      eprintln!("console-bar: {why}");

      None
    }
  })
}

fn sources(services: &mut impl Services) -> std::io::Result<Vec<waking::Source>> {
  let resume = waking::resume().run(services)?;
  let mut sources = vec![resume];

  for item in state::ALONG {
    let Ok((group, worth)) = watch::change_source(item);
    let Ok(source) = wakes(item);
    let subscribed = waking::subscribed(source, &group, worth).run(services)?;
    sources.push(subscribed);
  }

  Ok(sources)
}
