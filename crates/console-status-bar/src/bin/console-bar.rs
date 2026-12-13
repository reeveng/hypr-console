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
//!
//! The compositor supplies the bar's length along the chosen edge. The font
//! size sets its depth, which the surface reserves for itself. Changing the
//! edge replaces the layer surface so the reserved room moves with it.
//!
//! **The one wait that is a duration is an apply.** While the strip is filling
//! there is nothing to subscribe to: the engine writes a number to a file as it
//! goes, and how often the bar looks at it is the bar's own frame rate for a
//! thing that is moving. That an apply has *started* is heard rather than
//! polled: the folder that file is in, and the one the tab in front is noted
//! in, are watched with inotify in the same `poll` as the compositor's socket,
//! so an idle bar waits a minute at a time and a filling one is still on the
//! first frame of it. A folder that is not there yet -- `/run/console` before
//! the first apply since boot -- is watched from the nearest one that is, and
//! the watch moves down each pass until it reaches it. Every other wait here
//! is until something says so.
//!
//! The engine used to send `SIGRTMIN+4` to a pid the bar had written down, and
//! the bar blocked it and read it off a `signalfd`. That was a pid file, a name
//! checked against a truncated `comm`, and a signal whose default is to end
//! the bar if it lands before the mask is up -- all to say what the file
//! changing already says, to a bar that was reading the file anyway.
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
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use console_core_color::palette::{PaletteError, ThemeSettings, WearingError};
use console_core_effect::{Cause, Clock, Context, Exit, LiveClock};
use console_core_geometry::{Point, Size};
use console_core_internal_programs::InternalProgram;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32};
use console_draw_surface::layer_focus::Selection;
use console_draw_surface::standing::{Anchor, Closed, Keyboard, Margin, Room, Under, Wanted};
use console_draw_surface::{KeyboardEvent, PointerEvent, Surface, SurfaceError};
use console_notifications::updating;
use console_onscreen::focus;
use console_operating_system_battery::charge;
use console_operating_system_file_watching::{changed, refresh};
use console_operating_system_file_watching_local::Directories;
use console_operating_system_linux::latch;
use console_operating_system_linux::{Effect, run_shared};
use console_program_contract::EventGroup;
use console_program_lifetime::{Detached, Still};
use console_status_bar::applets::Applet;
use console_status_bar::dwindling::Watching;
use console_status_bar::panels::{self, Panel, PanelEffect, PanelEvent, Panels};
use console_status_bar::preferences::{Placement, Preferences};
use console_status_bar::reading::{Reading, StatusItem};
use console_status_bar::retained::Scene;
use console_status_bar::showing::{self, BarAction, Filling, Fitting, Rendered, Slot, Wearing};
use console_status_bar::state::{self, BarState, PressEffect};
use console_status_bar::watch;
use console_status_bar::{clock, preferences};
use rustix::process::Pid;

use host::{LocalHost, Services};

#[path = "console-bar/host.rs"]
mod host;

#[path = "console-bar/paint.rs"]
mod paint;
#[path = "console-bar/surfaces.rs"]
mod surfaces;
#[path = "console-bar/waking.rs"]
mod waking;
#[path = "console-bar/workspace_feed.rs"]
mod workspace_feed;

const GATHERING: Duration = Duration::from_millis(120);

const FOLLOWING: Duration = Duration::from_millis(200);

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

#[must_use]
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

struct Tracked {
  item: StatusItem,
  reading: Reading,
  due: Option<Duration>,
}

struct ContentFiles {
  preferences: Option<PathBuf>,
  manifests: Vec<PathBuf>,
  applications: Vec<PathBuf>,
  live: Option<PathBuf>,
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
    Ok(Self {
      preferences,
      manifests,
      applications,
      live,
      folders,
      hearing,
    })
  }

  fn read(&self, content: &mut Content, services: &mut impl Services) -> Result<(), Never> {
    let Ok(()) = run_shared(refresh(&self.folders), &self.hearing);

    services.read_content(self, content)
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
    files.read(content, &mut LocalHost::default())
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
      preferences: Some(at.clone()),
      manifests: vec![manifests.clone()],
      applications: vec![applications.clone()],
      live: Some(live.clone()),
      folders: vec![root, manifests.clone(), live.clone(), applications.clone()],
      hearing,
    };
    let mut content = Content::default();
    let Ok(()) = files.read(&mut content, &mut LocalHost::default());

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
  slots: Vec<Slot>,
}

#[must_use]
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

fn observe_volume(services: &mut impl Services) -> Result<surfaces::Observer<Reading>, Cannot> {
  let Ok(observe) = services.sound_reader();
  surfaces::Observer::start(
    "bar volume observation",
    &[
      console_core_state_machine::Service::Audio,
      console_core_state_machine::Service::Process,
    ],
    observe,
    services,
  )
  .map_err(Cannot::Pipe)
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
  let Ok(()) = resources.content.read(&mut content, services);
  let waking = sources(services).map_err(Cannot::Pipe)?;
  let Ok((workspace, surfaces)) = context.into_services();
  let visible_panels = surfaces::panels(services).map_err(Cannot::Pipe)?;
  let paint = paint::Painter::start(services).map_err(Cannot::Pipe)?;
  let sound = observe_volume(services)?;

  let whole = screen(services.compositor())?;
  let Ok(fitting) = Fitting::of_em();

  let placement = content.preferences.placement;
  raised(&mut surface, fitting, placement, LayerMode::Passive)?;

  let focus_requests = match services.listen_for_focus() {
    Ok(socket) => Some(socket),
    Err(error) => {
      eprintln!("console-bar: focus requests: {error}");

      None
    }
  };

  let mut dwindling = Watching::default();
  let Ok(readings) = first_readings(&mut dwindling, &resources.clock, services);
  let Ok(when) = clock::current().run(services.wall_clock());
  let Ok(held) = first_held(&readings, services);
  let Ok(filling) = services.progress();
  let turning = Turning {
    surface,
    theme,
    wearing,
    dwindling,
    readings,
    held,
    was: when,
    settling: Settling::No,
    paint,
    filling,
    started: Vec::new(),
    settings_tab: None,
    surfaces,
    visible_panels,
    sound,
    selection: Selection::Idle,
    focus_layer: LayerMode::Passive,
    placement,
    content,
    waking,
  };
  let around = Around {
    whole,
    fitting,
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
  theme: ThemeSettings,
  wearing: Wearing,
  dwindling: Watching,
  readings: Vec<Tracked>,
  held: BarState,
  was: clock::Standing,
  settling: Settling,
  paint: paint::Painter,
  filling: Filling,
  started: Vec<Started>,
  settings_tab: Option<String>,
  surfaces: &'a mut surfaces::Worker,
  visible_panels: surfaces::Observer<surfaces::PanelSnapshot>,
  sound: surfaces::Observer<Reading>,
  selection: Selection<BarAction>,
  focus_layer: LayerMode,
  placement: Placement,
  content: Content,
  waking: Vec<waking::Source>,
}

#[derive(Clone, Copy)]
struct Around<'a> {
  clock: &'a LiveClock,
  whole: Size<u32>,
  fitting: Fitting,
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
  let filling = match draw_turn(&mut turning, around, services) {
    Ok(painted) => painted,
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  };
  let Ok(closed) = turning.surface.closed();

  match closed {
    Closed::Yes => return Ok(Step::Halt(Ok(()))),
    Closed::No => {}
  }

  match wait_for_turn(&mut turning, around, filling, services) {
    Ok(()) => {}
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  }

  let Ok(requested) = user_input(&mut turning, around.focus_requests, services);
  let feedback = requested.iter().any(|request| {
    matches!(
      request,
      Requested::BuiltIn(PressEffect::Panel(_) | PressEffect::Action(BarAction::Workspace(_)))
    )
  });
  let Ok(()) = begun(requested, &mut turning, services);

  match Membership::from(feedback) {
    Membership::Included => match draw_turn(&mut turning, around, services) {
      Ok(_immediate_feedback) => {}
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    },
    Membership::Excluded => {}
  }

  let Ok(file_events) = heard_again(around.hearing, around.folders);

  match (&file_events, turning.filling) {
    (FileEvents::Idle, Filling::None) => {}
    _ => {
      let Ok(latest) = services.progress();
      turning.filling = latest;
    }
  }

  let Ok(()) = reload_content(&mut turning, around.content_files, services);
  let Ok(()) = refresh_turn(&mut turning, file_events, around, services);

  Ok(Step::Again(turning))
}

fn draw_turn(
  turning: &mut Turning<'_>,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<Filling, Cannot> {
  let wished = turning.content.preferences.placement;

  match Equality::from(turning.placement == wished) {
    Equality::Unequal => {
      turning.placement = wished;
      turning.selection = Selection::Idle;
      turning.focus_layer = LayerMode::Passive;
      let Ok(()) = turning.paint.clear();
      let Ok(()) = turning.surface.perform(Surface::hide());

      raised(
        &mut turning.surface,
        around.fitting,
        wished,
        LayerMode::Passive,
      )?;
    }
    Equality::Equal => {}
  }

  sync_focus_layer(turning, around)?;
  let filling = paint_turn(turning, around, services)?;
  let Ok(before) = turning.selection.target();

  let Ok(picture) = turning.paint.picture();

  match picture {
    Some((_, actions)) => {
      let Ok(()) = turning.selection.keep(actions);
    }
    None => {}
  }

  let Ok(after) = turning.selection.target();

  match Equality::from(after == before) {
    Equality::Unequal => {
      sync_focus_layer(turning, around)?;
      paint_turn(turning, around, services)
    }
    Equality::Equal => Ok(filling),
  }
}

fn paint_turn(
  turning: &mut Turning<'_>,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<Filling, Cannot> {
  let Ok(logical) = turning.surface.logical();
  let room = match (logical, turning.placement) {
    (Some(room), _) => room,
    (None, Placement::Top | Placement::Bottom) => around.whole,
    (None, Placement::Left | Placement::Right) => {
      let Ok(width) = around.fitting.sidebar_width();

      Size {
        width,
        height: around.whole.height,
      }
    }
  };
  let Ok(focus) = turning.selection.target();
  let Ok(visibility) = turning
    .content
    .preferences
    .visibility(preferences::Item::UpdateProgress);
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
      fitting: around.fitting,
      filling,
      focus,
    },
    services,
  )?;

  Ok(filling)
}

fn sync_focus_layer(turning: &mut Turning<'_>, around: Around<'_>) -> Result<(), Cannot> {
  let Ok(target) = turning.selection.target();
  let layer = target
    .as_ref()
    .map_or(LayerMode::Passive, |_| LayerMode::Focused);

  match (turning.focus_layer, layer) {
    (LayerMode::Focused, LayerMode::Passive) | (LayerMode::Passive, LayerMode::Focused) => {
      let Ok(()) = turning.surface.perform(Surface::hide());
      raised(
        &mut turning.surface,
        around.fitting,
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
  filling: Filling,
  services: &mut impl Services,
) -> Result<(), Cannot> {
  let Ok(now) = around.clock.elapsed();
  let Ok(wait) = waiting(
    &turning.readings,
    filling,
    turning.settling,
    now,
    services.wall_clock(),
  );
  let Ok(ending) = endings(&turning.started, services);
  let mut also = vec![around.hearing.as_fd(), around.content_files.hearing.as_fd()];
  let Ok(surface_wake) = turning.surfaces.wake(around.workspace_wake);
  let Ok(panels_wake) = turning.visible_panels.wake();
  let Ok(sound_wake) = turning.sound.wake();

  also.extend(surface_wake);
  also.extend(panels_wake);
  also.extend(sound_wake);
  let Ok(paint_wake) = turning.paint.wake();
  also.extend(paint_wake);
  also.extend(turning.waking.iter().map(AsFd::as_fd));
  also.extend(ending.iter().map(AsFd::as_fd));
  also.extend(around.focus_requests.map(AsFd::as_fd));
  let Ok(focus_time) = services.now();
  let Ok(focus_timeout) = turning.selection.timeout(focus_time);
  let until = focus_timeout.map_or(wait, |focus| focus.min(wait));
  let _woke = turning.surface.perform(Surface::wait(&also, Some(until)))?;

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
  services: &mut impl Services,
) -> Result<(), Never> {
  let Ok(events) = heard_again(&files.hearing, &files.folders);

  match events {
    FileEvents::Idle => return Ok(()),
    FileEvents::Received => {}
  }

  let Ok(theme) = services.theme();

  match Equality::from(theme == turning.theme) {
    Equality::Unequal => match services.wearing(&theme) {
      Ok(wearing) => {
        turning.theme = theme;
        turning.wearing = wearing;
      }
      Err(fault) => console_core_logging::warn!("console-bar: loading theme: {fault}"),
    },
    Equality::Equal => {}
  }

  let Ok(target) = turning.selection.target();
  let position = match target {
    Some(BarAction::Applet(position)) => Some(position),
    Some(_) | None => None,
  };

  match position {
    Some(position_2) => {
      let Ok(offset) = index(position_2);
      let previous = turning.content.applets.get(offset).cloned();
      let Ok(()) = files.read(&mut turning.content, services);

      match AppletChange::from(turning.content.applets.get(offset) != previous.as_ref()) {
        AppletChange::Different => turning.selection = Selection::Idle,
        AppletChange::Same => {}
      }
    }
    None => {
      let Ok(()) = files.read(&mut turning.content, services);
    }
  }

  Ok(())
}

fn refresh_turn(
  turning: &mut Turning<'_>,
  file_events: FileEvents,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<(), Never> {
  let Ok((running, ended)) = reaped(std::mem::take(&mut turning.started), services);
  turning.started = running;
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
  let Ok(()) = again(
    &woke,
    &mut turning.readings,
    &mut turning.dwindling,
    around.clock,
    services,
  );
  let Ok(()) = refresh_sound(turning, &woke, services.wakeups());
  let Ok(()) = ticked(
    &mut turning.readings,
    &mut turning.dwindling,
    around.clock,
    services,
  );
  let Ok(()) = refreshed(&woke, &mut turning.held, services);
  let Ok(now) = clock::current().run(services.wall_clock());

  match Equality::from(now == turning.was) {
    Equality::Equal => {}
    Equality::Unequal => {
      let Ok(said) = clock::now().run(services.wall_clock());

      turning.held.clock = said;
      turning.was = now;
      let Ok(filling) = services.progress();
      turning.filling = filling;
    }
  }

  for ((_, held), tracked) in turning.held.readings.iter_mut().zip(&turning.readings) {
    match Equality::from(*held == tracked.reading) {
      Equality::Unequal => held.clone_from(&tracked.reading),
      Equality::Equal => {}
    }
  }

  Ok(())
}

fn refresh_sound(
  turning: &mut Turning<'_>,
  woke: &BTreeSet<Woke>,
  wakeups: &mut impl latch::Wakeups,
) -> Result<(), Never> {
  match Membership::from(woke.contains(&Woke::Sound)) {
    Membership::Included => {
      let Ok(()) = turning.sound.refresh();
    }
    Membership::Excluded => {}
  }

  let Ok(observed) = turning.sound.observed(wakeups);

  match (
    observed,
    turning
      .readings
      .iter_mut()
      .find(|one| one.item == StatusItem::Sound),
  ) {
    (Some(reading), Some(sound)) => sound.reading = reading,
    (None, _) | (_, None) => {}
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

fn first_readings(
  dwindling: &mut Watching,
  clock: &impl Clock,
  services: &mut impl Services,
) -> Result<Vec<Tracked>, Never> {
  let mut readings = Vec::new();

  for item in state::ALONG {
    let Ok(reading) = match item {
      StatusItem::Sound => console_status_bar::retained::Volume::Unavailable.reading(),
      StatusItem::Battery | StatusItem::Bluetooth | StatusItem::Network => {
        read_item(item, dwindling, services)
      }
    };
    let Ok(now) = clock.elapsed();
    let Ok(due) = due(item, dwindling, now);

    readings.push(Tracked { item, reading, due });
  }

  Ok(readings)
}

fn first_held(readings: &[Tracked], services: &mut impl Services) -> Result<BarState, Never> {
  let Ok(bell) = services.bell();
  let Ok(music) = services.music();
  let Ok(said) = clock::now().run(services.wall_clock());
  Ok(BarState {
    readings: readings
      .iter()
      .map(|one| (one.item, one.reading.clone()))
      .collect(),
    bell,
    music,
    clock: said,
    workspaces: Vec::new(),
    front: None,
    panels: Panels::default(),
  })
}

fn refreshed(
  woke: &BTreeSet<Woke>,
  held: &mut BarState,
  services: &mut impl Services,
) -> Result<(), Never> {
  match Membership::from(woke.contains(&Woke::Notifications)) {
    Membership::Included => {
      let Ok(bell) = services.bell();

      held.bell = bell;
    }
    Membership::Excluded => {}
  }

  match Membership::from(woke.contains(&Woke::Player)) {
    Membership::Included => {
      let Ok(music) = services.music();

      held.music = music;
    }
    Membership::Excluded => {}
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settling {
  Yes,
  No,
}

fn due(item: StatusItem, dwindling: &Watching, now: Duration) -> Result<Option<Duration>, Never> {
  let Ok(usual) = watch::tick(item);
  let every = match item {
    StatusItem::Battery => {
      let checked_value = dwindling.quick_poll()?;
      checked_value
    }
    .or(usual),
    StatusItem::Bluetooth | StatusItem::Network | StatusItem::Sound => usual,
  };
  Ok(every.map(|every_2| now.saturating_add(every_2)))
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
  readings: &[Tracked],
  filling: Filling,
  settling: Settling,
  now: Duration,
  wall: &mut impl clock::ClockServices,
) -> Result<Duration, Never> {
  match settling {
    Settling::Yes => return Ok(GATHERING),
    Settling::No => {}
  }

  match filling {
    Filling::At(_) => return Ok(FOLLOWING),
    Filling::None => {}
  }

  let soonest = readings.iter().filter_map(|one| one.due).min();
  let Ok(minute) = clock::until_the_minute_turns().run(wall);

  let until = match soonest {
    Some(soonest_2) => soonest_2.saturating_sub(now).min(minute),
    None => minute,
  };

  Ok(until.clamp(Duration::from_millis(1), AT_MOST))
}

fn again(
  woke: &BTreeSet<Woke>,
  readings: &mut [Tracked],
  dwindling: &mut Watching,
  clock: &impl Clock,
  services: &mut impl Services,
) -> Result<(), Never> {
  for one in readings
    .iter_mut()
    .filter(|one| one.item != StatusItem::Sound)
  {
    let Ok(mine) = wakes(one.item);

    match Membership::from(woke.contains(&mine)) {
      Membership::Included => {
        let Ok(reading) = read_item(one.item, dwindling, services);
        let Ok(observed) = clock.elapsed();
        let Ok(due) = due(one.item, dwindling, observed);

        one.reading = reading;
        one.due = due;
      }
      Membership::Excluded => {}
    }
  }

  Ok(())
}

fn ticked(
  readings: &mut [Tracked],
  dwindling: &mut Watching,
  clock: &impl Clock,
  services: &mut impl Services,
) -> Result<(), Never> {
  let Ok(now) = clock.elapsed();

  for one in readings.iter_mut() {
    match one.due.map(|deadline| deadline.cmp(&now)) {
      Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => {
        let Ok(reading) = read_item(one.item, dwindling, services);
        let Ok(observed) = clock.elapsed();
        let Ok(due) = due(one.item, dwindling, observed);

        one.reading = reading;
        one.due = due;
      }
      Some(std::cmp::Ordering::Greater) | None => {}
    }
  }

  Ok(())
}

fn read_item(
  item: StatusItem,
  dwindling: &mut Watching,
  services: &mut impl Services,
) -> Result<Reading, Never> {
  match item {
    StatusItem::Battery => {}
    StatusItem::Bluetooth | StatusItem::Network | StatusItem::Sound => {
      return services.status(item);
    }
  }

  let Ok(reading) = charge().run(services.battery());
  let Ok(levels) = services.alert_levels();
  let Ok(()) = dwindling.record(reading, levels);

  console_status_bar::reading::battery_charge(reading)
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
      requested.extend(asked.into_iter().map(Requested::BuiltIn));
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
      Requested::BuiltIn(PressEffect::Panel(PanelEffect::Start(panel))) => {
        let Ok(()) = start_panel(turning, panel, services);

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
  panel: Panel,
  services: &mut impl Services,
) -> Result<(), Never> {
  for previous in turning
    .started
    .iter_mut()
    .filter(|old| old.panel == Some(panel))
  {
    previous.panel = None;
  }

  let Ok(action) = panel.action();
  let Ok(begun) = doing(action, services);

  match begun {
    Some(program) => turning.started.push(Started {
      panel: Some(panel),
      program,
    }),
    None => {
      let Ok(_no_commands) = turning.held.told(PanelEvent::Ended(panel));
    }
  }

  turning.visible_panels.refresh()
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
    BarAction::Launcher => {
      let Ok(command) = services.command(InternalProgram::Launcher);

      command
    }
    BarAction::Keyboard => {
      let Ok(command) = services.command(InternalProgram::KeyboardToggle);

      command
    }
    BarAction::Clipboard => {
      let Ok(command) = services.command(InternalProgram::Clipboard);

      command
    }
    BarAction::Music => {
      let Ok(command) = services.command(InternalProgram::MusicPanel);

      command
    }
    BarAction::Notifications => {
      let Ok(command) = services.command(InternalProgram::NotificationsPanel);

      command
    }
    BarAction::Calendar => {
      let Ok(command) = services.command(InternalProgram::CalendarPanel);

      command
    }
    BarAction::Settings(section) => {
      let Ok(mut command) = services.command(InternalProgram::SettingsPanel);
      let Ok(tab) = section.title();

      let _ = command.arg(tab);

      command
    }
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
  let resume = waking::resume(services)?;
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
