//! The thing that answers when anything on this machine raises a notification.
//!
//!     console-notify
//!
//! It takes `org.freedesktop.Notifications` and draws the card, which mako did
//! before it and GTK did after that. What decides anything is
//! `console_notifications_service::serving`, which has never heard of a socket or a
//! screen; what is here is the three machines that module was written to be
//! kept away from -- a bus connection, a layer surface, and a clock. A worker
//! resolves a clicked notification's origin and asks the compositor to focus it.
//!
//! **It draws itself now, and that is the whole of this file's history.** The
//! card was a GTK box of labels under a stylesheet, and a stylesheet is a second
//! copy of numbers `showing` already held. Everything that decided anything
//! about the card -- how wide, how far in, how far down a reading fills --
//! was in this repository twice, once as arithmetic nothing could draw with and
//! once as CSS nothing could check. Now `showing::cards` answers in shapes,
//! `console-draw-painting` puts them in a buffer and `console-draw-surface`
//! hands the buffer to the compositor, and `sheet()` is gone.
//!
//! **One loop, and the bus read is the only thing on a thread.** GTK draws on
//! one thread and will not be driven from someone else's, which is why this
//! used to be a glib main loop with the state in a `RefCell` and the reading
//! pushed through `spawn_blocking`. With the surface ours the loop is ours, so
//! what is left on a thread is the one thing that genuinely blocks: `update`
//! waits for a whole message and a poll on the socket cannot promise one has
//! arrived. It reads, puts what it heard behind a lock, and writes a byte down
//! a pipe the loop is already watching -- which is what glib was doing, with
//! the wakeup visible instead of buried.
//!
//! **A length that runs out is a timer, and it is the one wait on this machine
//! that is honestly a duration.** Everything else here asks for the thing it is
//! waiting for; a notification that says it lasts five seconds is asking for
//! five seconds to pass, and there is nothing else to ask. What is armed is
//! kept with the raise it was armed for, so a card replaced a moment before its
//! seconds run out is not taken down by the old card's clock -- which is what a
//! rocker held down would do to itself twenty times a second.
//!
//! **A frame is drawn when what it would show has changed, and not otherwise.**
//! The loop drew on every pass, and a commit is answered by the compositor
//! releasing the buffer it was handed -- which is an event, which wakes the
//! poll, which draws again. A card standing on the screen with nothing
//! happening to it held a whole core that way, and the one the battery leaves
//! up held it until someone touched the card. What was last drawn is kept and
//! compared: the stack, and the size and scale the compositor last said, so a
//! configure or a scale arriving late still redraws while a card that has not
//! moved does not.
//!
//! **Touching a card activates it.** The app's action or the source window
//! opens, and the card clears. The hit test is `Panel::covers` over the same
//! stack that was drawn.
//!
//! **The pipe refuses to block at both ends, which it did not.** A loop woken
//! by either the compositor's socket or the pipe drained the pipe on every
//! pass, so a wake that was the compositor's read a pipe no one had written
//! to and waited there for a byte that was not coming -- a daemon that stops
//! answering the first time two things happen in the wrong order. It is
//! `console_operating_system::latch` now, where the reason lives beside the `unsafe`
//! and the bar is the second caller.
//!
//! **The file is written every time what is held changes.** The panel and the
//! bell read that rather than asking here, for the reason the strip under the
//! bar reads a file: the bell reads on every notification and a reading that
//! costs a subprocess is a reading it cannot take that often.
//!
//! **There is no GPU behind this and now nothing wants one.** The unit gives it
//! a private `/dev`, so there is no render node; GTK found neither Vulkan nor
//! hardware GL and came out on Mesa's software EGL, which asks `mincore`
//! whether a pointer is mapped, which `@system-service` allows no syscall group
//! for, so every attempt to draw a card was a SIGSYS. `GDK_DISABLE` was the
//! answer and it was an answer to a question this file no longer asks: cairo
//! over a shared buffer is all there ever was behind the card, and it is what
//! is written here.

use console_core_arithmetic::WithinLimits;
#[path = "console-notify/host.rs"]
mod host;

use console_operating_system_waiting::clock::Instant;
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::net::Shutdown;
use std::num::NonZeroU32;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::process::ExitCode;
use std::sync::mpsc::{self, SyncSender, TryRecvError, TrySendError};

use console_bus_freedesktop::connection::{
  Bus, ConnectionError, Connector, NameRequestResult, Receiver, Sender,
};
use console_bus_freedesktop::connection::{Effect, LocalBus};
use console_bus_freedesktop::messages::Message;
use console_compositor::socket::Connection;
use console_compositor::{DispatchResult, LocalCompositor};
use console_operating_system_workers::{Failed, HostWorkers, WorkQueue, Worker, Workers};
use console_core_color::palette::WearingError;
use console_core_geometry::{Point, Size};
use console_core_iteration::Step;
use console_core_never::Never;
use console_draw_painting::{Frame, Lines, Run, at_most, measure_text, onto};
use console_draw_surface::layer_focus::{Peer, Selection};
use console_draw_surface::scale::Scale;
use console_draw_surface::standing::{Anchor, Closed, Keyboard, Margin, Room, Under, Wanted};
use console_draw_surface::{
  LocalSurfaces, PointerCursor, PointerEvent, Surface, SurfaceError, SurfaceProvider,
};
use console_notifications_service::activation::{Opened, Origin};
use console_notifications_service::serving::delivery::{Delivery, Event, Host, Pointer};
use console_notifications_service::serving::{self, Holding, Target};
use console_notifications_service::showing::{self, CardContent, Measured, Stack, Wearing};
use console_device_visibility::focus;
use console_operating_system::latch::{self, Wakeups};
use console_operating_system::{run_shared, unix_stream};
use console_operating_system_palette::LocalPalette;
use console_device_palette::{Sources, worn};
use console_panel_user_interface::layer_input;

use host::{Desktop, LocalDesktop, Services};

#[derive(Debug)]
enum Cannot {
  ConnectionError(console_bus_freedesktop::connection::ConnectionError),
  NameTaken,
  Palette(WearingError),
  Startup(Startup, io::Error),
  Compositor(SurfaceError),
}

#[derive(Debug)]
enum Startup {
  Pipe,
  Listener,
  ActivationWorker,
}

impl std::fmt::Display for Startup {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    to.write_str(match self {
      Self::Pipe => "nothing to be woken down",
      Self::Listener => "could not start the notification listener",
      Self::ActivationWorker => "could not start the notification activation worker",
    })
  }
}

impl std::fmt::Display for Cannot {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Cannot::ConnectionError(why) => write!(to, "{why}"),
      Cannot::NameTaken => write!(
        to,
        "something else holds {}, so nothing here would ever be asked",
        serving::NOTIFICATIONS
      ),
      Cannot::Palette(why) => write!(to, "{why}"),
      Cannot::Startup(step, why) => write!(to, "{step}: {why}"),
      Cannot::Compositor(why) => write!(to, "{why}"),
    }
  }
}

impl std::error::Error for Cannot {}

impl From<console_bus_freedesktop::connection::ConnectionError> for Cannot {
  fn from(why: console_bus_freedesktop::connection::ConnectionError) -> Cannot {
    Cannot::ConnectionError(why)
  }
}

impl From<WearingError> for Cannot {
  fn from(why: WearingError) -> Cannot {
    Cannot::Palette(why)
  }
}

impl From<SurfaceError> for Cannot {
  fn from(why: SurfaceError) -> Cannot {
    Cannot::Compositor(why)
  }
}

fn main() -> ExitCode {
  let action = std::env::args_os().nth(1);

  match action.as_deref().and_then(OsStr::to_str) {
    Some(focus::FLAG) => {
      let Ok(code) = focus_popups();

      return code;
    }
    Some(_) | None => {}
  }

  let services = |_: &mut ()| {
    Ok(Services {
      bus: LocalBus,
      colors: LocalPalette,
      surfaces: LocalSurfaces,
      workers: HostWorkers::default(),
      desktop: LocalDesktop::default(),
    })
  };
  let answer = answering(|origin| {
    let Ok(()) = open_origin(&origin)
      .provide_with(LocalCompositor::acquire().map(|compositor| (LocalBus, compositor)))
      .run(&mut ());
  })
  .provide_with(services)
  .run(&mut ());

  match answer {
    Ok(()) => ExitCode::SUCCESS,
    Err(why) => {
      eprintln!("console-notify: {why}");

      ExitCode::FAILURE
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn answering<Session, Palette, Display, Executor, System>(
  open: impl Fn(Origin) + Send + Sync + 'static,
) -> impl Effect<(), Cannot, Services<Session, Palette, Display, Executor, System>>
where
  Session: Connector,
  Palette: Sources,
  Display: SurfaceProvider,
  Executor: Workers<StartError = io::Error>,
  System: Desktop,
{
  move |services: &mut Services<Session, Palette, Display, Executor, System>| {
    serve(services, open)
  }
}

fn focus_popups() -> Result<ExitCode, Never> {
  match focus::LocalFocus::run(focus::Layer::Popups.take()) {
    Ok(()) => Ok(ExitCode::SUCCESS),
    Err(why) => {
      eprintln!("console-notify: focus: {why}");

      Ok(ExitCode::FAILURE)
    }
  }
}

fn serve<Session, Palette, Display, Executor, System>(
  services: &mut Services<Session, Palette, Display, Executor, System>,
  open: impl Fn(Origin) + Send + Sync + 'static,
) -> Result<(), Cannot>
where
  Session: Connector,
  Palette: Sources,
  Display: SurfaceProvider,
  Executor: Workers<StartError = io::Error>,
  System: Desktop,
{
  let mut bus = Bus::session().run(&mut services.bus)?;
  Bus::subscribe(serving::QUIET_OWNER_LOST).run(&mut bus)?;
  let got = Bus::request_name(serving::NOTIFICATIONS).run(&mut bus)?;
  claim(got)?;

  prepare(services, bus, open)
}

fn claim(got: NameRequestResult) -> Result<(), Cannot> {
  match got {
    NameRequestResult::PrimaryOwner | NameRequestResult::AlreadyOwner => Ok(()),
    NameRequestResult::InQueue | NameRequestResult::Exists => Err(Cannot::NameTaken),
  }
}

fn logged_focus<T, Fault: std::fmt::Display>(
  listened: Result<T, Fault>,
) -> Result<Option<T>, Never> {
  match listened {
    Ok(requests) => Ok(Some(requests)),
    Err(fault) => {
      console_core_logging::warn!("console-notify: focus requests: {fault}");

      Ok(None)
    }
  }
}

fn prepare<Session, Palette, Display, Executor, System>(
  services: &mut Services<Session, Palette, Display, Executor, System>,
  bus: Bus,
  open: impl Fn(Origin) + Send + Sync + 'static,
) -> Result<(), Cannot>
where
  Session: Connector,
  Palette: Sources,
  Display: SurfaceProvider,
  Executor: Workers<StartError = io::Error>,
  System: Desktop,
{
  let wearing = worn().run(&mut services.colors)?;
  let mut surface = Surface::connect().run(&mut services.surfaces)?;
  let Ok(focus_requests) = logged_focus(services.desktop.listen_for_focus());
  let Ok((hearing, saying)) = bus.split();
  let queue = spawn_listener(hearing, services.desktop.wakeups(), &services.workers)?;
  let start = WorkQueue::start(
    "notification activation",
    NonZeroU32::MIN,
    ACTIVATION_CAPACITY,
    open,
  )
  .map_error(|why| Cannot::Startup(Startup::ActivationWorker, why));
  let incoming = &queue;
  let outgoing = &saying;
  let theme = &wearing;
  let focus = focus_requests.as_ref();
  let screen = &mut surface;
  let desktop = &mut services.desktop;
  let serve = move |activation: &mut WorkQueue<Origin>| {
    let asked = Context {
      queue: incoming,
      saying: outgoing,
      wearing: theme,
      focus_requests: focus,
      activation,
    };

    run(screen, &asked, desktop)
  };

  serve
    .provide_scoped(start, |workers, activation, result| {
      match activation.drain().run(workers) {
        Ok(()) => {}
        Err(Failed) => console_core_logging::warn!("The notification activation worker panicked"),
      }

      result
    })
    .run(&mut services.workers)
}

const QUEUE_CAPACITY: u32 = 256;
const ACTIVATION_CAPACITY: NonZeroU32 = {
  let Ok(value) = WithinLimits(NonZeroU32::MIN).add(7);
  value
};

#[must_use = "this effect does nothing until it is run"]
fn open_origin<Session: Connector, Compositor: Connection>(
  origin: &Origin,
) -> impl Effect<(), Never, (Session, Compositor)> {
  move |services: &mut (Session, Compositor)| {
    match origin.open().run(services) {
      Ok(Opened::Activated | Opened::NoWindow | Opened::Dispatched(DispatchResult::Success)) => {}
      Ok(Opened::Rejected) => {
        console_core_logging::warn!("The application did not accept the notification action");
      }
      Ok(Opened::Dispatched(DispatchResult::Failure(fault))) => {
        console_core_logging::warn!("Focusing the notification's window: {fault}");
      }
      Err(fault) => console_core_logging::warn!("Looking up the notification's window: {fault}"),
    }

    Ok(())
  }
}

struct Queue {
  woken: OwnedFd,
  listener: Listener,
}

enum Listener {
  Running {
    heard: mpsc::Receiver<Event>,
    stop: UnixStream,
    worker: Worker,
  },
  Stopped,
}

impl Drop for Queue {
  fn drop(&mut self) {
    let active = std::mem::replace(&mut self.listener, Listener::Stopped);
    let Ok(()) = active.stop();
  }
}

impl Listener {
  fn stop(self) -> Result<(), Never> {
    let (heard, stop, worker) = match self {
      Listener::Running {
        heard,
        stop,
        worker,
      } => (heard, stop, worker),
      Listener::Stopped => return Ok(()),
    };
    drop(heard);
    let Ok(()) = interrupt_listener(&stop);

    match worker.join() {
      Ok(()) => {}
      Err(Failed) => console_core_logging::warn!("The notification listener panicked"),
    }

    Ok(())
  }
}

fn interrupt_listener(stop: &UnixStream) -> Result<(), Never> {
  match run_shared(unix_stream::close_direction(Shutdown::Both), stop) {
    Ok(()) => {}
    Err(fault) => console_core_logging::debug!("Stopping the notification listener: {fault}"),
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
  Yes,
  No,
}

fn spawn_listener(
  hearing: Receiver,
  pipes: &mut impl Wakeups,
  workers: &impl Workers<StartError = io::Error>,
) -> Result<Queue, Cannot> {
  let stop = run_shared(Receiver::shutdown_handle(), &hearing)
    .map_err(|why| Cannot::Startup(Startup::Listener, why))?;
  let woken = latch::pipe()
    .run(pipes)
    .map_err(|why| Cannot::Startup(Startup::Pipe, why))?;
  let (reading, writing) = (woken.waiting, woken.saying);
  let Ok(capacity) = console_core_number_conversion::index(QUEUE_CAPACITY);
  let (carrying, heard) = mpsc::sync_channel(capacity);
  let worker = workers
    .start("console notification listener".to_owned(), move || {
      let Ok(()) = relay_bus(hearing, writing, carrying);
    })
    .map_err(|why| Cannot::Startup(Startup::Listener, why))?;

  Ok(Queue {
    woken: reading,
    listener: Listener::Running {
      heard,
      stop,
      worker,
    },
  })
}

fn relay_bus(
  hearing: Receiver,
  writing: File,
  carrying: SyncSender<Event>,
) -> Result<(), Never> {
  let stopped = console_core_iteration::iterate((hearing, writing), |(bus, latch)| {
    relay_one(bus, latch, &carrying)
  });

  drop(carrying);

  match stopped {
    Ok(latch) => {
      let _loop_can_also_see_the_pipe_close = wake(&latch);
    }
    Err(endless) => console_core_logging::warn!("console-notify: {endless}"),
  }

  Ok(())
}

fn relay_one(
  mut bus: Receiver,
  latch: File,
  carrying: &SyncSender<Event>,
) -> Result<Step<(Receiver, File), File>, Never> {
  let message = match Receiver::receive().run(&mut bus) {
    Ok(message) => message,
    Err(ConnectionError::Ended) => return Ok(Step::Halt(latch)),
    Err(fault) => {
      console_core_logging::warn!("console-notify: {fault}");

      return Ok(Step::Halt(latch));
    }
  };

  let Ok(event) = serving::posted::incoming(message).run(&mut LocalBus);
  delivered(bus, latch, carrying, event)
}

fn delivered(
  bus: Receiver,
  latch: File,
  carrying: &SyncSender<Event>,
  message: Event,
) -> Result<Step<(Receiver, File), File>, Never> {
  match carrying.send(message) {
    Ok(()) => woken(bus, latch),
    Err(_notification_loop_closed) => Ok(Step::Halt(latch)),
  }
}

fn woken(bus: Receiver, latch: File) -> Result<Step<(Receiver, File), File>, Never> {
  Ok(match wake(&latch) {
    Ok(()) => Step::Again((bus, latch)),
    Err(fault) => {
      console_core_logging::warn!(
        "console-notify: could not wake the notification loop: {fault}"
      );

      Step::Halt(latch)
    }
  })
}

fn wake(writer: &File) -> io::Result<()> {
  let written = console_core_iteration::iterate((), |()| signal_step(writer));

  match written {
    Ok(result) => result,
    Err(endless) => Err(io::Error::other(endless)),
  }
}

fn signal_step(writer: &File) -> Result<Step<(), io::Result<()>>, Never> {
  Ok(match run_shared(latch::signal(), writer) {
    Ok(()) => Step::Halt(Ok(())),
    Err(fault) => {
      let Ok(step) = retry_signal(fault);

      step
    }
  })
}

fn retry_signal(fault: io::Error) -> Result<Step<(), io::Result<()>>, Never> {
  let kind = fault.kind();
  let interrupted = kind == io::ErrorKind::Interrupted;
  let already_signaled = kind == io::ErrorKind::WouldBlock;

  Ok(match (interrupted, already_signaled) {
    (true, _) => Step::Again(()),
    (false, true) => Step::Halt(Ok(())),
    (false, false) => Step::Halt(Err(fault)),
  })
}

#[derive(PartialEq)]
struct Rendered {
  stack: Stack,
  logical: Option<Size<u32>>,
  scale: Scale,
}

enum FrameStatus {
  Current,
  Stale,
}

impl From<bool> for FrameStatus {
  fn from(current: bool) -> Self {
    match current {
      true => Self::Current,
      false => Self::Stale,
    }
  }
}

fn snapshot(surface: &Surface, stack: &Stack) -> Result<Rendered, Never> {
  let Ok(logical) = surface.logical();
  let Ok(scale) = surface.scale();

  Ok(Rendered {
    stack: stack.clone(),
    logical,
    scale,
  })
}

fn run(
  surface: &mut Surface,
  asked: &Context<'_>,
  desktop: &mut impl Desktop,
) -> Result<(), Cannot> {
  let Ok(controls) = layer_input::Controls::for_application(console_device_visibility::NOTIFICATION);
  let running = Running {
    controls,
    surface,
    desktop,
    delivery: Delivery::default(),
    drew: None,
    selection: Selection::Idle,
    focus_layer: FocusLayer::Passive,
  };

  match console_core_iteration::iterate(running, |running_2| turned(running_2, asked)) {
    Ok(ended) => ended,
    Err(endless) => {
      eprintln!("console-notify: {endless}");

      Ok(())
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusLayer {
  Popups,
  Passive,
}

impl From<bool> for FocusLayer {
  fn from(has_target: bool) -> Self {
    match has_target {
      true => Self::Popups,
      false => Self::Passive,
    }
  }
}

struct Running<'a, System> {
  surface: &'a mut Surface,
  desktop: &'a mut System,
  delivery: Delivery,
  drew: Option<Rendered>,
  selection: Selection<Target>,
  controls: layer_input::Controls,
  focus_layer: FocusLayer,
}

struct Context<'a> {
  queue: &'a Queue,
  saying: &'a Sender,
  wearing: &'a Wearing,
  focus_requests: Option<&'a UnixDatagram>,
  activation: &'a WorkQueue<Origin>,
}

fn turned<'a, System: Desktop>(
  mut running: Running<'a, System>,
  asked: &Context<'_>,
) -> Result<Step<Running<'a, System>, Result<(), Cannot>>, Never> {
  let Ok(ended) = drain_queue(asked, &mut running.delivery, running.desktop);

  match ended {
    Ended::Yes => return Ok(Step::Halt(Ok(()))),
    Ended::No => {}
  }

  let Ok(now) = running.desktop.now();
  let Ok(()) = dispatch(
    &mut running.delivery,
    Event::Tick(now),
    asked,
    running.desktop,
  );

  present(running, asked)
}

enum Proceed {
  Again,
  Halt(Result<(), Cannot>),
}

fn present<'a, System: Desktop>(
  mut running: Running<'a, System>,
  asked: &Context<'_>,
) -> Result<Step<Running<'a, System>, Result<(), Cannot>>, Never> {
  let Ok(mut stack) = shown(&running.delivery, asked.wearing);
  let actions: Vec<Target> = stack.touching.iter().map(|region| region.target).collect();
  let Ok(()) = running.selection.keep(&actions);
  let Ok(step) = retarget(&mut running, &mut stack, asked);

  match step {
    Proceed::Halt(result) => Ok(Step::Halt(result)),
    Proceed::Again => after_frame(running, asked, &stack, &actions),
  }
}

fn retarget<System: Desktop>(
  running: &mut Running<'_, System>,
  stack: &mut Stack,
  asked: &Context<'_>,
) -> Result<Proceed, Never> {
  let Ok(target) = running.selection.target();
  let focus_layer = FocusLayer::from(target.is_some());

  match (running.focus_layer, focus_layer) {
    (FocusLayer::Passive, FocusLayer::Popups) | (FocusLayer::Popups, FocusLayer::Passive) => {
      let Ok(()) = running.surface.perform(Surface::hide());
      running.drew = None;
      running.focus_layer = focus_layer;
    }
    (FocusLayer::Popups, FocusLayer::Popups) | (FocusLayer::Passive, FocusLayer::Passive) => {}
  }

  let Ok(()) = outline_target(stack, target, asked.wearing.text);
  let Ok(()) = show_pointer(running.surface, stack, asked.wearing);

  Ok(Proceed::Again)
}

fn outline_target(
  stack: &mut Stack,
  target: Option<Target>,
  text: console_core_color::Oklch,
) -> Result<(), Never> {
  match target.and_then(|focused| {
    stack
      .touching
      .iter()
      .find(|region| region.target == focused)
  }) {
    Some(region) => {
      let Ok(outline) = region.panel.focus_outline(text);

      stack
        .shapes
        .extend(outline.map(console_core_shapes::Shape::Line));
    }
    None => {}
  }

  Ok(())
}

fn after_frame<'a, System: Desktop>(
  mut running: Running<'a, System>,
  asked: &Context<'_>,
  stack: &Stack,
  actions: &[Target],
) -> Result<Step<Running<'a, System>, Result<(), Cannot>>, Never> {
  let Ok(step) = paint_if_stale(&mut running, stack);

  match step {
    Proceed::Halt(result) => Ok(Step::Halt(result)),
    Proceed::Again => wait_for_input(running, asked, stack, actions),
  }
}

fn paint_if_stale<System: Desktop>(
  running: &mut Running<'_, System>,
  stack: &Stack,
) -> Result<Proceed, Never> {
  let Ok(wanted) = snapshot(running.surface, stack);

  match FrameStatus::from(running.drew.as_ref() == Some(&wanted)) {
    FrameStatus::Current => Ok(Proceed::Again),
    FrameStatus::Stale => store_frame(running, stack),
  }
}

fn store_frame<System: Desktop>(
  running: &mut Running<'_, System>,
  stack: &Stack,
) -> Result<Proceed, Never> {
  match draw(running.surface, stack, running.focus_layer) {
    Ok(()) => {}
    Err(fault) => return Ok(Proceed::Halt(Err(fault))),
  }

  let Ok(after) = snapshot(running.surface, stack);
  running.drew = Some(after);

  Ok(Proceed::Again)
}

fn wait_for_input<'a, System: Desktop>(
  mut running: Running<'a, System>,
  asked: &Context<'_>,
  stack: &Stack,
  actions: &[Target],
) -> Result<Step<Running<'a, System>, Result<(), Cannot>>, Never> {
  let Ok(step) = wait_closed(&mut running, asked);

  match step {
    Proceed::Halt(result) => Ok(Step::Halt(result)),
    Proceed::Again => read_input(running, asked, stack, actions),
  }
}

fn wait_closed<System: Desktop>(
  running: &mut Running<'_, System>,
  asked: &Context<'_>,
) -> Result<Proceed, Never> {
  let Ok(closed) = running.surface.closed();

  match closed {
    Closed::Yes => Ok(Proceed::Halt(Ok(()))),
    Closed::No => wait_surface(running, asked),
  }
}

fn wait_surface<System: Desktop>(
  running: &mut Running<'_, System>,
  asked: &Context<'_>,
) -> Result<Proceed, Never> {
  let Ok(wait_started) = running.desktop.now();
  let Ok(until) = running.delivery.timeout(wait_started);
  let mut listening = vec![asked.queue.woken.as_fd()];
  listening.extend(asked.focus_requests.map(AsFd::as_fd));
  let Ok(focus_time) = running.desktop.now();
  let Ok(focus_timeout) = running.selection.timeout(focus_time);
  let until_2 = until.into_iter().chain(focus_timeout).min();

  match running.surface.perform(Surface::wait(&listening, until_2)) {
    Ok(()) => Ok(Proceed::Again),
    Err(fault) => Ok(Proceed::Halt(Err(Cannot::Compositor(fault)))),
  }
}

fn read_input<'a, System: Desktop>(
  mut running: Running<'a, System>,
  asked: &Context<'_>,
  stack: &Stack,
  actions: &[Target],
) -> Result<Step<Running<'a, System>, Result<(), Cannot>>, Never> {
  let Ok(focus_request) = note_focus(&mut running, asked);
  let Ok(()) = press_keys(&mut running, asked, actions);
  let Ok(()) = handle_pointer(&mut running, stack, asked);
  let Ok(()) = take_focus(&mut running, actions, focus_request);

  Ok(Step::Again(running))
}

fn heard_focus(socket: &UnixDatagram) -> Result<Option<focus::Request>, Never> {
  match run_shared(focus::heard(), socket) {
    Ok(request) => Ok(request),
    Err(fault) => {
      console_core_logging::debug!("console-notify: focus request could not be read: {fault}");

      Ok(None)
    }
  }
}

fn note_focus<System: Desktop>(
  running: &mut Running<'_, System>,
  asked: &Context<'_>,
) -> Result<Option<focus::Request>, Never> {
  let focus_request = asked.focus_requests.and_then(|socket| {
    let Ok(read) = heard_focus(socket);

    read
  });
  let Ok(owns_keyboard) = running.surface.keyboard_focus();
  let Ok(observed_at) = running.desktop.now();
  let Ok(()) = running.selection.observe(owns_keyboard, observed_at);

  match focus_request {
    Some(focus::Request::Release) => {
      let Ok(()) = running.selection.release();
    }
    Some(focus::Request::Take) | None => {}
  }

  Ok(focus_request)
}

fn press_keys<System: Desktop>(
  running: &mut Running<'_, System>,
  asked: &Context<'_>,
  actions: &[Target],
) -> Result<(), Never> {
  let Ok(presses) = running.surface.physical_key_presses();

  for press in presses {
    let Ok(command) = running.controls.command(press);
    let key = match command {
      Some(key) => key,
      None => continue,
    };
    let Ok(pressed) = running.selection.pressed(key, actions);

    match pressed {
      Some(popup) => {
        let Ok(()) = activated(popup, running, asked);
      }
      ::core::option::Option::None => {}
    }
  }

  Ok(())
}

fn take_focus<System: Desktop>(
  running: &mut Running<'_, System>,
  actions: &[Target],
  focus_request: Option<focus::Request>,
) -> Result<(), Never> {
  match focus_request {
    Some(focus::Request::Take) => {
      let Ok(entered_at) = running.desktop.now();
      let Ok(peer) = running.selection.request(actions, entered_at);

      match peer {
        Peer::Release => {
          let _peer_may_be_absent = running.desktop.release_peer();
        }
        Peer::Keep => {}
      }
    }
    Some(focus::Request::Release) | None => {}
  }

  Ok(())
}

fn drain_queue(
  asked: &Context<'_>,
  delivery: &mut Delivery,
  desktop: &mut impl Desktop,
) -> Result<Ended, Never> {
  let Ok(()) = latch::drain(&asked.queue.woken).run(desktop.wakeups());
  let heard = match &asked.queue.listener {
    Listener::Running { heard, .. } => heard,
    Listener::Stopped => return Ok(Ended::Yes),
  };

  drain_heard(heard, asked, delivery, desktop)
}

fn drain_heard(
  heard: &std::sync::mpsc::Receiver<Event>,
  asked: &Context<'_>,
  delivery: &mut Delivery,
  desktop: &mut impl Desktop,
) -> Result<Ended, Never> {
  for _slot in 0..QUEUE_CAPACITY {
    let Ok(step) = one_message(heard, asked, delivery, desktop);

    match step {
      Some(ended) => return Ok(ended),
      None => {}
    }
  }

  Ok(Ended::No)
}

fn one_message(
  heard: &std::sync::mpsc::Receiver<Event>,
  asked: &Context<'_>,
  delivery: &mut Delivery,
  desktop: &mut impl Desktop,
) -> Result<Option<Ended>, Never> {
  match heard.try_recv() {
    Ok(message) => {
      let Ok(()) = dispatch(delivery, message, asked, desktop);

      Ok(None)
    }
    Err(TryRecvError::Empty) => Ok(Some(Ended::No)),
    Err(TryRecvError::Disconnected) => Ok(Some(Ended::Yes)),
  }
}

struct Providers<'a, 'context, System> {
  asked: &'a Context<'context>,
  desktop: &'a mut System,
}

fn dispatch(
  delivery: &mut Delivery,
  event: Event,
  asked: &Context<'_>,
  desktop: &mut impl Desktop,
) -> Result<(), Never> {
  delivery
    .dispatch(event)
    .run(&mut Providers { asked, desktop })
}

impl<System: Desktop> Host for Providers<'_, '_, System> {
  fn now(&mut self) -> Result<Instant, Never> {
    self.desktop.now()
  }

  fn publish(&mut self, holding: &Holding) -> Result<(), Never> {
    let Ok(inbox) = serving::to_inbox(holding);
    match self.desktop.save_inbox(&inbox) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("console-notify: {fault}"),
    }

    let Ok(signal) = serving::inbox_changed(&inbox);
    self.send(&signal)
  }

  fn open(&mut self, origin: Origin) -> Result<(), Never> {
    match self.asked.activation.try_submit(origin) {
      Ok(()) => {}
      Err(TrySendError::Full(_)) => {
        console_core_logging::warn!("Notification activation queue is full")
      }
      Err(TrySendError::Disconnected(_)) => {
        console_core_logging::warn!("Notification activation worker stopped")
      }
    }

    Ok(())
  }

  fn send(&mut self, message: &Message) -> Result<(), Never> {
    match Sender::say(message).run(&mut { self.asked.saying }) {
      Ok(_serial) => {}
      Err(fault) => {
        console_core_logging::warn!("console-notify: could not send a bus reply: {fault}")
      }
    }

    Ok(())
  }
}

const SUMMARY_LINES: Lines = Lines(2);

const BODY_LINES: Lines = Lines(2);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Clipped {
  summary: String,
  body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Text<'a> {
  summary: &'a str,
  body: &'a str,
}

fn clipped(words: Text<'_>) -> Result<Clipped, Never> {
  let Text { summary, body } = words;
  let Ok(summary_font) = showing::SUMMARY.font();
  let Ok(summary_weight) = showing::SUMMARY.weight();
  let Ok(body_font) = showing::BODY.font();
  let Ok(body_weight) = showing::BODY.weight();
  let Ok(inner) = showing::x();
  let Ok(inner_2) = console_core_number_conversion::fitted::<i32, u32>(inner);
  let Ok(summary_2) = at_most(
    Run {
      said: summary,
      weight: summary_weight,
      width: inner_2,
    },
    &summary_font,
    SUMMARY_LINES,
  );
  let Ok(body_2) = at_most(
    Run {
      said: body,
      weight: body_weight,
      width: inner_2,
    },
    &body_font,
    BODY_LINES,
  );

  Ok(Clipped {
    summary: summary_2,
    body: body_2,
  })
}

fn shown(delivery: &Delivery, wearing: &Wearing) -> Result<Stack, Never> {
  let Ok(banners) = delivery.banners();
  let Ok(said) = clip_banners(&banners);
  let Ok(cards) = card_rows(&banners, &said);

  showing::cards(&cards, wearing)
}

fn clip_banners(banners: &[showing::Banner<'_>]) -> Result<Vec<(Clipped, Measured)>, Never> {
  let mut said = Vec::new();

  for banner in banners {
    let held = banner.active;
    let summary = match banner.behind {
      0 => std::borrow::Cow::Borrowed(held.notification.summary.as_str()),
      behind => std::borrow::Cow::Owned(format!("+{behind}  {}", held.notification.summary)),
    };
    let Ok(words) = clipped(Text {
      summary: &summary,
      body: &held.notification.body,
    });
    let Ok(measure) = sized(&words);

    said.push((words, measure));
  }

  Ok(said)
}

fn card_rows<'a>(
  banners: &[showing::Banner<'a>],
  said: &'a [(Clipped, Measured)],
) -> Result<Vec<(CardContent<'a>, Measured)>, Never> {
  let mut cards = Vec::new();

  for (banner, (words, measure)) in banners.iter().zip(said) {
    let held = banner.active;

    cards.push((
      CardContent {
        id: held.notification.id,
        raised: held.raised,
        summary: &words.summary,
        body: &words.body,
        urgency: held.notification.urgency,
        value: held.value,
        actions: &held.actions,
        behind: banner.behind,
      },
      *measure,
    ));
  }

  Ok(cards)
}

fn sized(words: &Clipped) -> Result<Measured, Never> {
  let Ok(summary_font) = showing::SUMMARY.font();
  let Ok(summary_weight) = showing::SUMMARY.weight();
  let Ok(body_font) = showing::BODY.font();
  let Ok(body_weight) = showing::BODY.weight();
  let Ok(inner) = showing::x();
  let Ok(inner_2) = console_core_number_conversion::fitted::<i32, u32>(inner);
  let Ok(summary) = measure_text(
    Run {
      said: &words.summary,
      weight: summary_weight,
      width: inner_2,
    },
    &summary_font,
  );

  let body = match words.body.len() {
    0 => None,
    1.. => {
      let Ok(body) = measure_text(
        Run {
          said: &words.body,
          weight: body_weight,
          width: inner_2,
        },
        &body_font,
      );

      Some(body)
    }
  };

  Ok(Measured { summary, body })
}

fn draw(surface: &mut Surface, stack: &Stack, layer: FocusLayer) -> Result<(), Cannot> {
  match stack.touching.as_slice() {
    [] => hide_surface(surface),
    [_first, ..] => paint_surface(surface, stack, layer),
  }
}

fn hide_surface(surface: &mut Surface) -> Result<(), Cannot> {
  let Ok(()) = surface.perform(Surface::hide());

  Ok(())
}

fn paint_surface(surface: &mut Surface, stack: &Stack, layer: FocusLayer) -> Result<(), Cannot> {
  let Ok(wanted) = wanted(stack.room, layer);
  surface.perform(Surface::show(&wanted))?;
  let Ok(()) = surface.resize(stack.room);
  let shapes = stack.shapes.clone();
  let points = stack.room;

  surface.perform(Surface::redraw(move |pixels, device, _scale| {
    let Ok(()) = paint_pixels(pixels, device, points, &shapes);

    Ok(())
  }))?;

  Ok(())
}

fn paint_pixels(
  pixels: &mut [u8],
  device: Size<u32>,
  points: Size<u32>,
  shapes: &[console_core_shapes::Shape],
) -> Result<(), Never> {
  match onto(pixels, Frame { device, points }, shapes) {
    Ok(()) => {}
    Err(why) => eprintln!("console-notify: {why}"),
  }

  Ok(())
}

fn wanted(size: Size<u32>, layer: FocusLayer) -> Result<Wanted, Never> {
  let (namespace, keyboard) = match layer {
    FocusLayer::Popups => {
      let Ok(namespace) = focus::Layer::Popups.namespace();

      (namespace, Keyboard::Takes)
    }
    FocusLayer::Passive => (showing::WHO, Keyboard::Declines),
  };

  Ok(Wanted {
    namespace: namespace.to_string(),
    anchor: Anchor::TopRight,
    size,
    margin: Margin {
      top: showing::IN,
      right: showing::IN,
      bottom: 0,
      left: 0,
    },
    keyboard,
    room: Room::Around,
    under: Under::None,
  })
}

fn handle_pointer(
  running: &mut Running<'_, impl Desktop>,
  stack: &Stack,
  asked: &Context<'_>,
) -> Result<(), Never> {
  let Ok(pointer_events) = running.surface.pointer_events();

  for event in pointer_events {
    let Ok(()) = on_pointer(running, stack, asked, event);
  }

  Ok(())
}

fn on_pointer<System: Desktop>(
  running: &mut Running<'_, System>,
  stack: &Stack,
  asked: &Context<'_>,
  event: PointerEvent,
) -> Result<(), Never> {
  let pointer = match event {
    PointerEvent::Cancelled | PointerEvent::Left => Pointer::Leave,
    PointerEvent::Moved { at } => {
      let Ok(target) = popup_at(stack, at);

      Pointer::Hover(target)
    }
    PointerEvent::Scrolled { by } => Pointer::Scroll(by.partial_cmp(&0.0)),
    PointerEvent::Down { at } => return press_pointer(running, stack, asked, at),
    PointerEvent::Up | PointerEvent::Pinched { .. } => return Ok(()),
  };

  dispatch(
    &mut running.delivery,
    Event::Pointer(pointer),
    asked,
    running.desktop,
  )
}

fn press_pointer<System: Desktop>(
  running: &mut Running<'_, System>,
  stack: &Stack,
  asked: &Context<'_>,
  at: (f64, f64),
) -> Result<(), Never> {
  let Ok(target) = popup_at(stack, at);

  match target {
    Some(pressed) => activated(pressed, running, asked),
    None => {
      let Ok(()) = running.selection.release();

      Ok(())
    }
  }
}

fn popup_at(stack: &Stack, (x, y): (f64, f64)) -> Result<Option<Target>, Never> {
  let Ok(across) = console_core_number_conversion::toward_zero_i32(x);
  let Ok(down) = console_core_number_conversion::toward_zero_i32(y);

  stack.on(Point { x: across, y: down })
}

fn show_pointer(
  surface: &mut Surface,
  stack: &mut Stack,
  wearing: &Wearing,
) -> Result<(), Never> {
  let Ok(pointer) = surface.pointer_pixel();
  let target = pointer.and_then(|at| {
    stack
      .touching
      .iter()
      .find(|region| region.panel.covers(at) == Ok(console_core_shapes::Covers::Yes))
  });
  let cursor = match target {
    Some(region) => {
      let Ok(indicator) = console_core_shapes::hover_indicator(
        region.panel.at,
        region.panel.size,
        (wearing.pink, wearing.panel),
      );
      stack.shapes.extend(indicator);

      PointerCursor::Hand
    }
    None => PointerCursor::Default,
  };

  surface.set_pointer_cursor(cursor)
}

fn activated(
  target: Target,
  running: &mut Running<'_, impl Desktop>,
  asked: &Context<'_>,
) -> Result<(), Never> {
  dispatch(
    &mut running.delivery,
    Event::Activate(target),
    asked,
    running.desktop,
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};

  const SCREEN_TALL: u32 = 480;

  fn stacked(words: Text<'_>) -> Result<u32, Never> {
    let Ok(clipped) = clipped(words);
    let Ok(measure) = sized(&clipped);
    let Ok(tall) = showing::height(&measure, None);
    let Ok(gaps) = console_core_number_conversion::fitted::<i32, u32>(
      showing::BETWEEN
        .within_limits_multiply(2)
        .within_limits_add(showing::IN),
    );

    Ok(
      tall
        .within_limits_multiply(showing::MOST)
        .within_limits_add(gaps),
    )
  }

  #[test]
  fn popups_use_the_top_right_of_the_space_left_by_the_bar() {
    let size = Size {
      width: 320,
      height: 60,
    };

    for layer in [FocusLayer::Passive, FocusLayer::Popups] {
      let Ok(card) = wanted(size, layer);

      assert_eq!(card.anchor, Anchor::TopRight);
      assert_eq!(card.room, Room::Around);
      assert_eq!(card.margin.top, showing::IN);
      assert_eq!(card.margin.right, showing::IN);
      assert_eq!(card.under, Under::None);
    }
  }

  #[test]
  fn three_cards_of_a_very_long_notification_still_fit_on_the_screen() {
    let words = "Meditations of the Emperor ".repeat(400);
    let unbroken = "x".repeat(8000);

    let Ok(worded) = stacked(Text {
      summary: &words,
      body: &words,
    });
    let Ok(unbroken_height) = stacked(Text {
      summary: &unbroken,
      body: &unbroken,
    });

    assert!(
      worded <= SCREEN_TALL,
      "{worded} is past the foot of the screen"
    );
    assert!(
      unbroken_height <= SCREEN_TALL,
      "a word with no space in it is cut the same"
    );
  }

  #[test]
  fn a_long_notification_says_it_was_cut_and_a_short_one_is_left_alone() {
    let many = "word ".repeat(2000);
    let Ok(long) = clipped(Text {
      summary: &many,
      body: &many,
    });
    let Ok(short) = clipped(Text {
      summary: "Meditations",
      body: "is in Books",
    });

    assert!(long.summary.ends_with(console_draw_painting::CUT));
    assert!(long.body.ends_with(console_draw_painting::CUT));
    assert_eq!(
      short,
      Clipped {
        summary: "Meditations".to_string(),
        body: "is in Books".to_string()
      }
    );
  }
}
