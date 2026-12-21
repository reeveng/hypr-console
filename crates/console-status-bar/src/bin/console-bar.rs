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
use console_core_time::Duration;
use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use console_core_color::palette::{PaletteError, ThemeSettings, WearingError};
use console_core_effect::{Cause, Clock, Context, Exit, LiveClock, portable};
use console_core_geometry::{Point, Size};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32};
use console_core_state_machine::{Service, SingleEffectMachine, SingleTransition};
use console_draw_surface::layer_focus::Selection;
use console_draw_surface::standing::{Anchor, Closed, Keyboard, Margin, Room, Under, Wanted};
use console_draw_surface::{KeyboardEvent, PointerEvent, Surface, SurfaceError};
use console_notifications::updating;
use console_onscreen::focus;
use console_operating_system_file_watching::{changed, refresh};
use console_operating_system_file_watching_local::Directories;
use console_operating_system_linux::latch;
use console_operating_system_linux::{Effect, run_shared, unix_stream};
use console_program_contract::EventGroup;
use console_program_lifetime::{Detached, Still};
use console_status_bar::applets::Applet;
use console_status_bar::arrangement::Widget;
use console_status_bar::panels::{self, Panel, PanelEffect, PanelEvent};
use console_status_bar::preferences::{Placement, Preferences};
use console_status_bar::reading::StatusItem;
use console_status_bar::retained::Scene;
use console_status_bar::showing::{self, BarAction, Filling, Fitting, Rendered, Slot, Wearing};
use console_status_bar::state::{self, BarState, PressEffect};
use console_status_bar::watch;
use console_status_bar::{clock, preferences};
use rustix::process::Pid;
use std::collections::BTreeMap;

use host::{LocalHost, Services};

#[path = "console-bar/host.rs"]
mod host;

#[path = "console-bar/paint.rs"]
mod paint;
#[path = "console-bar/readings.rs"]
mod readings;

#[cfg(test)]
fn wait_for_worker(fd: std::os::fd::BorrowedFd<'_>, failure: &'static str) -> Result<(), Box<dyn std::error::Error>> {
  use rustix::event::{PollFd, PollFlags, Timespec, poll};

  let mut watched = [PollFd::from_borrowed_fd(fd, PollFlags::IN)];
  let timeout = Timespec { tv_sec: 2, tv_nsec: 0 };

  match poll(&mut watched, Some(&timeout)) {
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

#[derive(Debug)]
enum Cannot {
  Palette(WearingError),
  Pipe(std::io::Error),
  Deaf(rustix::io::Errno),
  Screenless,
  Compositor(SurfaceError),
  WorkspaceFeed(Cause<console_events::ipc::Error>),
  CompositorWorker(Cause<std::io::Error>),
}

impl std::fmt::Display for Cannot {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Cannot::Palette(why) => write!(to, "{why}"),
      Cannot::Pipe(why) => write!(to, "nothing to be woken down: {why}"),
      Cannot::Deaf(why) => write!(to, "nothing to hear an apply or a tab on: {why}"),
      Cannot::Screenless => {
        write!(to, "the compositor named no screen to draw a bar across")
      }
      Cannot::Compositor(why) => write!(to, "{why}"),
      Cannot::WorkspaceFeed(why) => write!(to, "workspace feed: {why}"),
      Cannot::CompositorWorker(why) => write!(to, "compositor worker: {why}"),
    }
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
  let Ok(code) = launch(first).run(&mut LocalHost::default());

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
    Equality::Equal => {
      return Ok(match services.take_focus() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
          eprintln!("console-bar: focus: {why}");

          ExitCode::FAILURE
        }
      });
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Woke {
  Resume,
  Surfaces,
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
    let Ok(applications) = console_core_places::applications().run(services.places());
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
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_directory(applications),
    )?;
    let desktop_entry = applications.join("com.obsproject.Studio.desktop");
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &desktop_entry,
      b"[Desktop Entry]\nName=OBS Studio\n",
    ))?;

    Ok(desktop_entry)
  }

  #[test]
  fn creating_and_updating_applet_files_wakes_the_bar() -> Result<(), Box<dyn std::error::Error>>
  {
    let root = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("bar-content-watch"),
    )?;
    let manifests = root.join("data/bar-applets");
    let live = root.join("runtime/bar-applets");
    let applications = root.join("applications");
    let at = root.join("status-bar.json");
    let hearing = console_operating_system_linux::Effect::run(
      console_operating_system_file_watching::open(),
      &mut console_operating_system_file_watching_local::LocalWatches,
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

    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_folders(&manifests),
    )?;
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &manifests.join("example.json"),
      br#"{"name":"Example"}"#,
    ))?;
    Preferences::update(&at, |preferences| {
      preferences.placement = Placement::Bottom;
      let Ok(()) = preferences.toggle_applet("example");
    })?;
    let Ok(()) = reload(&files, &mut content);
    assert_eq!(content.preferences.placement, Placement::Bottom);
    assert_eq!(content.slots.len(), 1);

    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_folders(&live),
    )?;
    let status = live.join("example.txt");
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(&status, b""))?;
    let Ok(()) = reload(&files, &mut content);
    assert!(content.slots.is_empty());

    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &status,
      b"Visible again",
    ))?;
    let Ok(()) = reload(&files, &mut content);
    assert_eq!(content.slots.len(), 1);

    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &manifests.join("obs.json"),
      include_bytes!("../../../../files/usr/local/share/console/bar-applets/obs.json"),
    ))?;
    Preferences::update(&at, |preferences| {
      let Ok(()) = preferences.toggle_applet("obs");
    })?;
    let Ok(()) = reload(&files, &mut content);
    assert_eq!(content.slots.len(), 1);

    let desktop_entry = install_obs_desktop_entry(&applications)?;
    let Ok(()) = reload(&files, &mut content);
    assert_eq!(content.slots.len(), 2);

    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_file(&desktop_entry),
    )?;
    let Ok(()) = reload(&files, &mut content);
    assert_eq!(content.slots.len(), 1);

    Ok(())
  }
}

#[derive(Default)]
struct Content {
  preferences: Preferences,
  applets: Vec<Applet>,
  slots: Vec<(Widget, Slot)>,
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
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Exit carries drawing, service acquisition, and cleanup failures"
  )
)]
fn drawing_with(resources: &BarServices, services: &mut impl Services) -> Exit<(), Cannot> {
  let latch::Latch { waiting, saying } = match latch::pipe().run(services.wakeups()) {
    Ok(pipe) => pipe,
    Err(fault) => return Exit::Failure(Cause::Fail(Cannot::Pipe(fault))),
  };
  let wake = run_shared(latch::duplicate_writer(), &saying);

  workspace_feed::scoped(
    &mut (resources, services),
    move |(open, host)| {
      let writer = wake.map_err(console_events::ipc::Error::from)?;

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
  context: Context<(&Option<console_events::ipc::Watch>, &mut surfaces::Worker)>,
  resources: &BarServices,
  services: &mut impl Services,
) -> Result<(), Cannot> {
  let Ok(theme) = services.theme();
  let wearing = services.wearing(&theme)?;
  let mut surface = Surface::connect().run(services.wayland())?;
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
  let waking = sources(services).map_err(Cannot::Pipe)?;
  let Ok((workspace, surfaces)) = context.into_services();
  let visible_panels = surfaces::panels(services).map_err(Cannot::Pipe)?;
  let paint = paint::Painter::start(services).map_err(Cannot::Pipe)?;
  let Ok(monitors) = readings::Monitors::start(services);

  let whole = screen(services.compositor())?;
  let Ok(fitting) = Fitting::for_thickness(content.preferences.thickness);

  let placement = content.preferences.placement;
  raised(&mut surface, fitting, placement, LayerMode::Passive)?;

  let focus_requests = match services.listen_for_focus() {
    Ok(socket) => Some(socket),
    Err(error) => {
      eprintln!("console-bar: focus requests: {error}");

      None
    }
  };

  let Ok(when) = clock::current().run(services.wall_clock());
  let Ok(said) = clock::now().run(services.wall_clock());
  let Ok(held) = readings::initial(said);
  let turning = Turning {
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
    surfaces,
    visible_panels,
    monitors,
    selection: Selection::Idle,
    focus_layer: LayerMode::Passive,
    placement,
    fitting,
    content,
    content_feed,
    waking,
  };
  let around = Around {
    whole,
    clock: &resources.clock,
    hearing: &resources.panels,
    folders: &resources.panel_folders,
    focus_requests: focus_requests.as_ref(),
    content_files: &resources.content,
    workspace_wake: waiting,
    workspace: workspace.as_ref(),
  };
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
  surfaces: &'a mut surfaces::Worker,
  visible_panels: surfaces::Observer<surfaces::PanelSnapshot>,
  monitors: readings::Monitors,
  selection: Selection<BarAction>,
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
  whole: Size<u32>,
  hearing: &'a Directories,
  folders: &'a [PathBuf],
  focus_requests: Option<&'a UnixDatagram>,
  content_files: &'a ContentFiles,
  workspace_wake: &'a OwnedFd,
  workspace: Option<&'a console_events::ipc::Watch>,
}

fn turned<'a>(
  mut turning: Turning<'a>,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<Step<Turning<'a>, Result<(), Cannot>>, Never> {
  match draw_turn(&mut turning, around, services) {
    Ok(()) => {}
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  }

  let Ok(closed) = turning.surface.closed();

  match closed {
    Closed::Yes => return Ok(Step::Halt(Ok(()))),
    Closed::No => {}
  }

  match wait_for_turn(&mut turning, around, services) {
    Ok(()) => {}
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  }

  let Ok(previous) = turning.selection.target();
  let Ok(mut requested) = user_input(&mut turning, around.focus_requests, services);
  let Ok(selected) = turning.selection.target();
  let Ok(pointer) = turning.paint.pointer_change(&turning.surface);
  let pressed = requested.iter().any(|request| {
    matches!(
      request,
      Requested::BuiltIn(PressEffect::Panel(_) | PressEffect::Action(BarAction::Workspace(_)))
    )
  });

  match requested.as_mut_slice() {
    [Requested::BuiltIn(PressEffect::Panel(effect @ PanelEffect::RequestResident(_)))] => {
      let Ok(pending) = start_panel(&mut turning, *effect, 1, services);

      match pending {
        Some(fallback) => *effect = fallback,
        None => requested.clear(),
      }
    }
    _ => {}
  }

  let frame = match (
    Membership::from(pressed),
    Equality::from(previous == selected),
    pointer,
  ) {
    (Membership::Excluded, Equality::Equal, Equality::Equal) => Ok(()),
    (Membership::Included, _, _)
    | (Membership::Excluded, Equality::Unequal, _)
    | (Membership::Excluded, Equality::Equal, Equality::Unequal) => {
      draw_turn(&mut turning, around, services)
    }
  };
  let Ok(()) = begun(requested, &mut turning, services);

  match frame {
    Ok(()) => {}
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  }

  let Ok(file_events) = heard_again(around.hearing, around.folders);

  let Ok(()) = reload_content(&mut turning, around.content_files, services.wakeups());
  let Ok(()) = refresh_turn(&mut turning, file_events, around, services);

  Ok(Step::Again(turning))
}

#[doc = "Notify panels on a new reservation. Focus changes recreate the bar in the same space."]
fn draw_turn(
  turning: &mut Turning<'_>,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<(), Cannot> {
  let wished = turning.content.preferences.placement;
  let Ok(fitting) = Fitting::for_thickness(turning.content.preferences.thickness);

  match Equality::from((turning.placement, turning.fitting) == (wished, fitting)) {
    Equality::Unequal => {
      turning.placement = wished;
      turning.fitting = fitting;
      turning.selection = Selection::Idle;
      turning.focus_layer = LayerMode::Passive;
      let Ok(()) = turning.paint.clear();
      let Ok(()) = turning.surface.perform(Surface::hide());

      raised(&mut turning.surface, fitting, wished, LayerMode::Passive)?;
    }
    Equality::Equal => {}
  }

  let Ok(previous) = turning.paint.picture();
  let reservation = Emptiness::from(previous.is_none());
  sync_focus_layer(turning)?;
  paint_turn(turning, around, services)?;
  let Ok(before) = turning.selection.target();

  let Ok(picture) = turning.paint.picture();

  match picture {
    Some((_, actions)) => {
      match reservation {
        Emptiness::Empty => match services.bar_ready() {
          Ok(()) => {}
          Err(fault) => console_core_logging::debug!("console-bar: preparing panels: {fault}"),
        },
        Emptiness::Nonempty => {}
      }

      let Ok(()) = turning.selection.keep(actions);
    }
    None => {}
  }

  let Ok(after) = turning.selection.target();

  match Equality::from(after == before) {
    Equality::Unequal => {
      sync_focus_layer(turning)?;
      paint_turn(turning, around, services)
    }
    Equality::Equal => Ok(()),
  }
}

fn paint_turn(
  turning: &mut Turning<'_>,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<(), Cannot> {
  let Ok(logical) = turning.surface.logical();
  let room = match (logical, turning.placement) {
    (Some(room), _) => room,
    (None, Placement::Top | Placement::Bottom) => around.whole,
    (None, Placement::Left | Placement::Right) => {
      let Ok(width) = turning.fitting.sidebar_width();

      Size {
        width,
        height: around.whole.height,
      }
    }
  };
  let Ok(focus) = turning.selection.target();
  let Ok(visibility) = progress_visibility(turning);
  let filling = match visibility {
    preferences::Visibility::Shown => turning.filling,
    preferences::Visibility::Hidden => Filling::None,
  };

  turning.paint.draw(
    &mut turning.surface,
    Scene {
      held: &turning.held,
      preferences: &turning.content.preferences,
      slots: &turning.content.slots,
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
  let Ok(panels_wake) = turning.visible_panels.wake();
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

fn user_input(
  turning: &mut Turning<'_>,
  listening: Option<&UnixDatagram>,
  services: &mut impl Services,
) -> Result<Vec<Requested>, Never> {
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
  let Ok(owns_keyboard) = turning.surface.keyboard_focus();
  let Ok(at) = services.now();
  let Ok(()) = turning.selection.observe(owns_keyboard, at);

  match focus_request {
    Some(focus::Request::Release) => turning.selection = Selection::Idle,
    Some(focus::Request::Take) | None => {}
  }

  let Ok(picture) = turning.paint.picture();
  let (drawn, actions) = match picture {
    Some(current) => current,
    None => return Ok(Vec::new()),
  };

  let mut requested = Vec::new();
  let Ok(keys) = turning.surface.keyboard_events();

  for KeyboardEvent::Down { key } in keys {
    let Ok(activated) = turning.selection.pressed(key, actions);

    match activated {
      Some(action) => {
        let Ok(()) = queue(
          action,
          &mut turning.held,
          &turning.content.applets,
          &mut requested,
        );
        turning.selection = Selection::Idle;
      }
      None => {}
    }
  }

  let Ok(tapped) = tapped(&mut turning.surface, drawn, &mut turning.selection);

  for action in tapped {
    let Ok(()) = queue(
      action,
      &mut turning.held,
      &turning.content.applets,
      &mut requested,
    );
  }

  match focus_request {
    Some(focus::Request::Take) => {
      let Ok(entered) = services.now();
      let Ok(()) = turning.selection.enter(actions, entered);
      let Ok(target) = turning.selection.target();

      match target {
        Some(_target) => {
          let _peer_may_be_absent = services.release_peer();
        }
        None => {}
      }
    }
    Some(focus::Request::Release) | None => {}
  }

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

  match events {
    FileEvents::Received => {
      let Ok(()) = feed.refresh();
    }
    FileEvents::Idle => {}
  }

  let Ok(snapshot) = feed.observed(wakeups);
  let ContentSnapshot { content, wearing } = match snapshot {
    Some(observed) => observed,
    None => return Ok(()),
  };
  let Ok(target) = turning.selection.target();

  match target {
    Some(BarAction::Applet(position)) => {
      let Ok(offset) = index(position);
      let previous = turning.content.applets.get(offset);

      match AppletChange::from(content.applets.get(offset) != previous) {
        AppletChange::Different => turning.selection = Selection::Idle,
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
  let Ok(mut woke) = waking::take_woken(&mut turning.waking);

  match Membership::from(woke.remove(&Woke::Resume)) {
    Membership::Included => {
      woke.extend([Woke::Battery, Woke::Network, Woke::Sound, Woke::Bluetooth]);
    }
    Membership::Excluded => {}
  }

  turning.settling = match Emptiness::from(woke.is_empty()) {
    Emptiness::Empty => Settling::No,
    Emptiness::Nonempty => Settling::Yes,
  };

  let surfaces_changed = woke.contains(&Woke::Surfaces);

  match Membership::from(surfaces_changed) {
    Membership::Included => {
      let Ok(()) = turning.surfaces.refresh();
    }
    Membership::Excluded => {}
  }

  match Membership::from(
    surfaces_changed || !ended.is_empty() || file_events == FileEvents::Received,
  ) {
    Membership::Included => {
      let Ok(()) = turning.visible_panels.refresh();
    }
    Membership::Excluded => {}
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
    (Equality::Unequal, _) | (Equality::Equal, FileEvents::Received) => Membership::Included,
    (Equality::Equal, FileEvents::Idle) => Membership::Excluded,
  };
  let Ok(visibility) = progress_visibility(turning);
  let Ok(latest) = turning
    .monitors
    .progress(elapsed, refresh, visibility, services.wakeups());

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
  let Ok(surfaces::Observations { front, workspaces }) =
    turning
      .surfaces
      .observed(around.workspace_wake, around.workspace, wakeups);
  let Ok(()) = turning.held.observed_workspaces(workspaces, front);
  let Ok(observed) = turning.visible_panels.observed(wakeups);
  let surfaces::PanelSnapshot { layers, tab } = match observed {
    Some(snapshot) => snapshot,
    None => return Ok(()),
  };

  match tab {
    Ok(title) => turning.settings_tab = title,
    Err(fault) => {
      console_core_logging::warn!("console-bar: could not read the settings tab: {fault}");
    }
  }

  let Ok(up) = panels::on_screen(&layers, turning.settings_tab.as_deref());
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
  let (anchor, size) = match placement {
    Placement::Top => (Anchor::Top, horizontal),
    Placement::Bottom => (Anchor::Bottom, horizontal),
    Placement::Left => (Anchor::Left, vertical),
    Placement::Right => (Anchor::Right, vertical),
  };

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settling {
  Yes,
  No,
}

fn heard_in(places: &mut impl console_core_places::Locations) -> Result<Vec<PathBuf>, Never> {
  let Ok(progress) = updating::at().run(places);
  let tab = match console_onscreen::note().run(places) {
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
      .filter_map(|file| file.parent().map(Path::to_path_buf))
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

    match Pid::from_raw(raw) {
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
    Some(soonest_2) => soonest_2.saturating_sub(now).min(minute),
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
    *selection = Selection::Idle;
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
    let begun = match request {
      Requested::BuiltIn(PressEffect::Action(BarAction::Workspace(id))) => {
        let Ok(()) = turning.surfaces.switch(id);

        continue;
      }
      Requested::BuiltIn(PressEffect::Panel(effect)) => {
        let Ok(pending) = start_panel(turning, effect, 2, services);

        match pending {
          Some(extra) => {
            console_core_logging::warn!("console-bar: unexpected panel effect {extra:?}")
          }
          None => {}
        }

        continue;
      }
      Requested::BuiltIn(PressEffect::Action(action)) => doing(action, services),
      Requested::Applet(applet) => {
        let Ok(command) = services.applet(&applet);

        match command {
          Some(command_2) => start(command_2, services),
          None => Ok(None),
        }
      }
    };
    let Ok(started) = begun;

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
  let mut driver = PanelDriver {
    started: &mut turning.started,
    requests: &mut turning.panel_requests,
    visible: &mut turning.visible_panels,
    services,
  };
  let (state, pending) =
    match panels::Panels::run_portable_effects(first, limit, &mut driver, perform_panel) {
      Ok(settled) => (settled, None),
      Err(next) => (next.state, next.effect),
    };
  turning.held.panels = state;

  Ok(pending)
}

struct PanelDriver<'a, Host> {
  started: &'a mut Vec<Started>,
  requests: &'a mut BTreeMap<Panel, UnixStream>,
  visible: &'a mut surfaces::Observer<surfaces::PanelSnapshot>,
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
      .filter(|old| old.panel == Some(panel))
    {
      previous.panel = None;
    }

    match effect {
      PanelEffect::RequestResident(_) => {
        resident_sent(panel, driver.requests, driver.services.request_panel(panel))
      }
      PanelEffect::Start(_) => {
        let Ok((internal, arguments)) = panel.invocation();
        let Ok(mut command) = driver.services.command(internal);
        let _ = command.args(arguments);
        let Ok(begun) = start(command, driver.services);
        let Ok(()) = driver.visible.refresh();

        match begun {
          Some(program) => {
            driver.started.push(Started {
              panel: Some(panel),
              program,
            });
            Ok(PanelEvent::Dispatched)
          }
          None => Ok(PanelEvent::Ended(panel)),
        }
      }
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
  let completed = pending.extract_if(.., |panel, stream| {
    match run_shared(unix_stream::read_available(&mut [0]), stream) {
      Err(fault) => match Membership::from(matches!(
        fault.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
      )) {
        Membership::Included => false,
        Membership::Excluded => {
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

fn screen(
  compositor: &mut impl console_compositor::socket::Connection,
) -> Result<Size<u32>, Cannot> {
  let monitors = match console_compositor::ask(console_compositor::Monitors).run(compositor) {
    Ok(monitors) => monitors,
    Err(why) => {
      eprintln!("console-bar: {why}");

      return Err(Cannot::Screenless);
    }
  };
  let logical = monitors.iter().find_map(|monitor| match monitor.logical() {
    Ok(Some(size)) => Some(size),
    Ok(None) | Err(_) => None,
  });

  match logical {
    Some(logical_2) => Ok(logical_2),
    None => Err(Cannot::Screenless),
  }
}

fn sources(services: &mut impl Services) -> std::io::Result<Vec<waking::Source>> {
  let resume = waking::resume_source(services)?;
  let mut sources = vec![resume];

  for item in state::ALONG {
    let Ok((group, worth)) = watch::change_source(item);
    let Ok(source) = wakes(item);
    let subscribed = waking::subscribed(source, &group, worth, services)?;
    sources.push(subscribed);
  }

  let Ok(native) = console_compositor::socket::Connection::native_control(services.compositor());
  let surfaces = match native {
    Some(control) => waking::native_surfaces(control, services)?,
    None => waking::subscribed(
      Woke::Surfaces,
      &EventGroup::Compositor,
      watch::surface_worth_asking_after,
      services,
    )?,
  };
  sources.push(surfaces);

  let notifications = waking::subscribed(
    Woke::Notifications,
    &EventGroup::Notifications,
    console_events::again::notifications,
    services,
  )?;
  sources.push(notifications);

  let player = waking::subscribed(
    Woke::Player,
    &EventGroup::Player,
    console_application_music::player::worth_asking_after,
    services,
  )?;
  sources.push(player);

  Ok(sources)
}

enum Emptiness {
  Empty,
  Nonempty,
}

impl ::core::convert::From<bool> for Emptiness {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Empty,
      false => Self::Nonempty,
    }
  }
}

enum Membership {
  Included,
  Excluded,
}

impl ::core::convert::From<bool> for Membership {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}
