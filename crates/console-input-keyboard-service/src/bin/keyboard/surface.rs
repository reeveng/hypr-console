//! The compositor, and the strip of screen the keyboard lives on.
//!
//! Everything here is what `main.c` does by hand against the C bindings: bind
//! the globals, make a surface, make it a layer surface anchored to the bottom
//! of the screen, wait to be told how big it is, and put pixels in a piece of
//! memory the compositor is reading at the same time.
//!
//! ## Why a layer surface and not a window
//!
//! A window is in the tiling layout and takes the focus, and a keyboard that
//! did either would be a keyboard that closes what you were typing into. A
//! layer surface is none of those things: it is anchored to an edge, it is
//! above or below the windows by rank rather than by order, and it can decline
//! the keyboard focus, which is exactly what a keyboard has to do -- the keys
//! it sends have to arrive at whatever was in front before it came up.
//!
//! It is also how the rest of this desktop knows the keyboard is there.
//! `console_onscreen::is_open` asks the compositor for its list of layer surfaces
//! and looks for the name on this one, so [`NAMESPACE`] is a contract with the
//! controller daemon and with the bar, not a label.
//!
//! ## Hiding is going away
//!
//! There is no "hidden" for a layer surface, so hiding is destroying it and
//! showing is making another. That is what the C version does, and the desktop
//! is built on it: the door asks whether the compositor lists a keyboard, and
//! a keyboard that stayed listed while hidden would light the icon on the bar
//! for a keyboard no one can see.
//!
//! ## A closed socket is not quiet
//!
//! [`Screen::wait_with`] asks the display descriptor about `POLLIN` and, for a
//! long time, about nothing else. A compositor that goes away does not leave
//! that poll waiting: it closes the socket, `POLLHUP` comes up on its own, and
//! a poll asked only about `POLLIN` returns at once with nothing to read and no
//! error to raise. `dispatch_pending` finds an empty queue and agrees, and the
//! next turn puts the same question to the same dead descriptor. What that
//! looks like is a keyboard at a whole core forever, drawing on a screen that
//! is not there -- thirty of them at once after an afternoon of nested
//! desktops, each outliving the compositor it was made for, because nothing in
//! the loop ever decided they had ended.
//!
//! So the hangup is asked about by name and it is [`SurfaceError::Hung`], which
//! leaves the loop the way every other missing thing does. The read is no
//! longer discarded either: a socket that will not read is the same fault
//! arriving by another door, and throwing its error away is how it stayed
//! invisible for an afternoon.
//!
//! All of it except `WouldBlock`, which is not that fault and is not rare. A
//! descriptor can be ready to read and have nothing left on it by the time the
//! read happens -- the queue was drained by the dispatch a few lines down on
//! the turn before, and `POLLIN` says only that it was ready when `poll`
//! looked. The discarded read absorbed that for as long as it existed. Made
//! fatal along with everything else, it ended the on-screen keyboard about two
//! seconds after every time it was opened, on the one machine where that
//! keyboard is the only way to type. It is the ordinary answer to a question
//! asked slightly too late, and the loop goes round again.

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_computer_concepts::Equality;
use console_core_geometry::Size;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_operating_system::wayland::buffer::{
  PaintScratch, PaintStart, PreparedFrame, ShmBuffer,
};
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, RegistryEvents, delegate_dispatch,
};
use console_operating_system::wayland::protocols::wp::fractional_scale::v1::client::{
  wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use console_operating_system::wayland::protocols::wp::viewporter::client::{
  wp_viewport, wp_viewporter,
};
use console_operating_system::wayland::scale::Scale;
use std::os::fd::{AsFd, BorrowedFd};

use console_operating_system_descriptors::{Conditions, Readiness, WatchSource, wait_sources};

use client::backend::WaylandError;
use client::globals::GlobalListContents;
use client::protocol::{
  wl_buffer, wl_compositor, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
  wl_touch,
};
use client::{Connection, DispatchError, EventQueue, QueueHandle, delegate_noop};
use console_operating_system::wayland::{
  Connections, Effect, client, protocols_misc, protocols_wlr, registry,
};
use protocols_misc::zwp_virtual_keyboard_v1::client::{
  zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1,
};
use protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

pub const NAMESPACE: &str = "console-keyboard";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent {
  Down { x: f64, y: f64 },
  Moved { x: f64, y: f64 },
  Up,
}

pub struct Screen {
  connection: Connection,
  queue: EventQueue<Board>,
  board: Board,
}

pub struct Board {
  compositor: wl_compositor::WlCompositor,
  shm: wl_shm::WlShm,
  shell: zwlr_layer_shell_v1::ZwlrLayerShellV1,
  fractional: Option<Fractional>,
  pub seat: wl_seat::WlSeat,
  up: Option<Up>,
  frames: Frames,
  scale: Scale,
  closed: Closed,
  pub typing: Option<zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1>,
  pub pointer_events: Vec<PointerEvent>,
  pointer_at: (f64, f64),
  pointer_button: PointerButton,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Showing {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
  Yes,
  No,
}

impl From<bool> for Closed {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

struct Up {
  surface: wl_surface::WlSurface,
  layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
  fractional: Option<FractionalSurface>,
  configured: Option<(u32, u32)>,
}

struct Fractional {
  manager: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
  viewporter: wp_viewporter::WpViewporter,
}

struct FractionalSurface {
  observation: wp_fractional_scale_v1::WpFractionalScaleV1,
  viewport: wp_viewport::WpViewport,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
  logical: Size<u32>,
  device: Size<u32>,
  scale: Scale,
}

struct Frame {
  storage: ShmBuffer,
  size: Size<u32>,
  use_: Attached,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attached {
  Pressed,
  Released,
}

#[derive(Default)]
struct Frames {
  kept: Option<(Target, Frame)>,
  spare: Option<Frame>,
  scratch: PaintScratch,
}

#[derive(Clone, Copy)]
pub enum Retention {
  Resting,
  Transient,
}

pub enum Visibility {
  Yes,
  NotYet,
}

enum Flushed {
  Sent,
  Pending,
}

#[derive(Debug)]
pub enum SurfaceError {
  Compositor(client::ConnectError),
  Global(&'static str),
  Closed(client::DispatchError),
  Hung,
  Memory(std::io::Error),
}

impl std::fmt::Display for SurfaceError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      SurfaceError::Compositor(why) => {
        write!(to, "no compositor answered on WAYLAND_DISPLAY: {why}")
      }
      SurfaceError::Global(what) => write!(to, "the compositor has no {what}"),
      SurfaceError::Closed(why) => write!(to, "the compositor went away: {why}"),
      SurfaceError::Hung => write!(to, "the compositor closed the connection"),
      SurfaceError::Memory(why) => write!(to, "no memory for a frame: {why}"),
    }
  }
}

impl std::error::Error for SurfaceError {}

impl Screen {
  pub fn perform<Value, Failure>(
    &mut self,
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.run(self)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn connect<Dependency: Connections>() -> impl Effect<Screen, SurfaceError, Dependency> {
    |wayland: &mut Dependency| Self::connect_with(wayland)
  }

  fn connect_with(wayland: &mut impl Connections) -> Result<Screen, SurfaceError> {
    let connection = console_operating_system::wayland::connect()
      .run(wayland)
      .map_err(SurfaceError::Compositor)?;
    let (globals, queue) = registry::queue::<Board>(&connection)
      .map_err(|_| SurfaceError::Global("the compositor's list of globals"))?;
    let board = bind_board(&globals, &queue.handle())?;

    Ok(Screen {
      connection,
      queue,
      board,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn show(tall: u32) -> impl Effect<(), SurfaceError, Self> {
    move |screen: &mut Self| screen.show_layer(tall)
  }

  fn show_layer(&mut self, tall: u32) -> Result<(), SurfaceError> {
    let Ok(showing) = self.visibility();

    match showing {
      Showing::Yes => return Ok(()),
      Showing::No => {}
    };

    let hand = self.queue.handle();
    let surface = self.board.compositor.create_surface(&hand, ());
    let fractional = self
      .board
      .fractional
      .as_ref()
      .map(|protocol| FractionalSurface {
        observation: protocol.manager.get_fractional_scale(&surface, &hand, ()),
        viewport: protocol.viewporter.get_viewport(&surface, &hand, ()),
      });
    let layer = self.board.shell.get_layer_surface(
      &surface,
      None,
      zwlr_layer_shell_v1::Layer::Overlay,
      NAMESPACE.to_string(),
      &hand,
      (),
    );
    layer.set_size(0, tall);
    layer.set_anchor(
      zwlr_layer_surface_v1::Anchor::Bottom
        | zwlr_layer_surface_v1::Anchor::Left
        | zwlr_layer_surface_v1::Anchor::Right,
    );
    layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
    let Ok(zone) = fitted(tall);

    layer.set_exclusive_zone(zone);
    surface.commit();

    self.board.up = Some(Up {
      surface,
      layer,
      fractional,
      configured: None,
    });

    self.flush().map(|_pending_output_is_retried_in_wait| ())
  }

  pub fn expect_scale(&mut self, scale: Scale) -> Result<(), Never> {
    self.board.scale = self.board.fractional.as_ref().map_or_else(
      || {
        let Ok(steps) = scale.hundred_twentieths();
        let Ok(integer) = Scale::of(
          steps
            .div_ceil(Scale::WHOLE)
            .within_limits_multiply(Scale::WHOLE),
        );

        integer
      },
      |_| scale,
    );

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn hide() -> impl Effect<(), Never, Self> {
    Self::hide_layer
  }

  fn hide_layer(&mut self) -> Result<(), Never> {
    let up = match self.board.up.take() {
      Some(up) => up,
      None => return Ok(()),
    };

    let Ok(()) = up.destroy();
    self.board.pointer_events.clear();
    self.board.pointer_button = PointerButton::Released;
    self.board.frames.scratch = PaintScratch::default();

    Ok(())
  }

  pub fn visibility(&self) -> Result<Showing, Never> {
    Ok(self.board.up.as_ref().map_or(Showing::No, |_| Showing::Yes))
  }

  pub fn size(&self) -> Result<Option<(u32, u32)>, Never> {
    Ok(self.board.up.as_ref().and_then(|up| up.configured))
  }

  pub fn scale(&self) -> Result<Scale, Never> {
    Ok(self.board.scale)
  }

  pub fn seat(&self) -> Result<&wl_seat::WlSeat, Never> {
    Ok(&self.board.seat)
  }

  pub fn typing(
    &self,
  ) -> Result<Option<&zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1>, Never> {
    Ok(self.board.typing.as_ref())
  }

  pub fn pointer_events(&mut self) -> Result<Vec<PointerEvent>, Never> {
    Ok(std::mem::take(&mut self.board.pointer_events))
  }

  pub fn hand(&self) -> Result<QueueHandle<Board>, Never> {
    Ok(self.queue.handle())
  }

  pub fn closed(&self) -> Result<Closed, Never> {
    Ok(self.board.closed)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn draw(
    keep: Retention,
    paint: impl FnOnce(&mut [u8], u32, u32),
  ) -> impl Effect<Visibility, SurfaceError, Self> {
    move |screen: &mut Self| screen.draw_frame(keep, paint)
  }

  fn draw_frame(
    &mut self,
    keep: Retention,
    paint: impl FnOnce(&mut [u8], u32, u32),
  ) -> Result<Visibility, SurfaceError> {
    let Ok(available_target) = self.board.target();
    let target = match available_target {
      Some(target) => target,
      None => return Ok(Visibility::NotYet),
    };
    let hand = self.queue.handle();
    let frame = self.take_spare(target.device, &hand)?;

    self.paint_and_keep(target, frame, keep, paint)
  }

  fn paint_and_keep(
    &mut self,
    target: Target,
    mut frame: Frame,
    keep: Retention,
    paint: impl FnOnce(&mut [u8], u32, u32),
  ) -> Result<Visibility, SurfaceError> {
    let size = target.device;
    let buffer = frame
      .storage
      .paint_using(
        &mut self.board.frames.scratch,
        PaintStart::Previous,
        |pixels| {
          paint(pixels, size.width, size.height);

          Ok(())
        },
      )
      .map_err(SurfaceError::Memory)?;
    let up = match self.board.up.as_ref() {
      Some(up) => up,
      None => return Ok(Visibility::NotYet),
    };
    let Ok(()) = up.commit(buffer, target);

    frame.use_ = Attached::Pressed;
    let Ok(()) = self.keep_frame(keep, target, frame);
    let _flushed = self.flush()?;

    Ok(Visibility::Yes)
  }

  fn take_spare(
    &mut self,
    size: Size<u32>,
    hand: &QueueHandle<Board>,
  ) -> Result<Frame, SurfaceError> {
    match self.board.frames.spare.take() {
      Some(spare) => match (spare.size == size, spare.use_) {
        (true, Attached::Released) => Ok(spare),
        (false, _) | (true, Attached::Pressed) => Frame::new(&self.board.shm, hand, size),
      },
      None => Frame::new(&self.board.shm, hand, size),
    }
  }

  fn keep_frame(&mut self, keep: Retention, target: Target, frame: Frame) -> Result<(), Never> {
    match keep {
      Retention::Resting => self.board.frames.kept = Some((target, frame)),
      Retention::Transient => self.board.frames.spare = Some(frame),
    }

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_kept() -> impl Effect<Visibility, SurfaceError, Self> {
    Self::redraw_frame
  }

  fn redraw_frame(&mut self) -> Result<Visibility, SurfaceError> {
    let Ok(available_target) = self.board.target();
    let (up, target) = match self.board.up.as_ref().zip(available_target) {
      Some(configured) => configured,
      None => return Ok(Visibility::NotYet),
    };
    let Ok(reusable) = kept_frame(&mut self.board.frames.kept, target);
    let frame = match reusable {
      Some(frame) => frame,
      None => return Ok(Visibility::NotYet),
    };
    let Ok(buffer) = frame.storage.buffer();
    let Ok(()) = up.commit(buffer, target);

    frame.use_ = Attached::Pressed;
    let _flushed = self.flush()?;

    Ok(Visibility::Yes)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn draw_prepared(prepared: PreparedFrame) -> impl Effect<Visibility, SurfaceError, Self> {
    move |screen: &mut Self| screen.present_prepared(prepared)
  }

  fn present_prepared(&mut self, prepared: PreparedFrame) -> Result<Visibility, SurfaceError> {
    let Ok(available) = self.board.prepared_target(&prepared);
    let (up, target) = match available {
      Some(configured) => configured,
      None => return Ok(Visibility::NotYet),
    };
    let size = target.device;
    let storage = ShmBuffer::import_prepared(&self.board.shm, &self.queue.handle(), prepared)
      .map_err(SurfaceError::Memory)?;
    let Ok(buffer) = storage.buffer();
    let Ok(()) = up.commit(buffer, target);
    self.board.frames.kept = Some((
      target,
      Frame {
        storage,
        size,
        use_: Attached::Pressed,
      },
    ));
    let _flushed = self.flush()?;

    Ok(Visibility::Yes)
  }

  pub fn forget_kept(&mut self) -> Result<(), Never> {
    self.board.frames.kept = None;

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn send_keys() -> impl Effect<(), SurfaceError, Self> {
    |screen: &mut Self| screen.flush().map(|_pending_output_is_retried_in_wait| ())
  }

  fn flush(&self) -> Result<Flushed, SurfaceError> {
    match self.connection.flush() {
      Ok(()) => Ok(Flushed::Sent),
      Err(fault) => retry_when_ready(fault).map(|()| Flushed::Pending),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wait_with(
    also: &[BorrowedFd<'_>],
    until: Option<console_core_time::Duration>,
  ) -> impl Effect<u32, SurfaceError, Self> {
    move |screen: &mut Self| screen.wait_for_events(also, until)
  }

  fn wait_for_events(
    &mut self,
    also: &[BorrowedFd<'_>],
    until: Option<console_core_time::Duration>,
  ) -> Result<u32, SurfaceError> {
    let flushed = self.already_dispatched()?;

    match flushed {
      Some(ready) => self.poll_when_idle(also, until, ready),
      None => Ok(0),
    }
  }

  fn poll_when_idle(
    &mut self,
    also: &[BorrowedFd<'_>],
    until: Option<console_core_time::Duration>,
    flushed: Flushed,
  ) -> Result<u32, SurfaceError> {
    let guard = self.prepare_guard()?;

    match guard {
      Some(read) => self.after_poll(also, until, flushed, read),
      None => Ok(0),
    }
  }

  fn already_dispatched(&mut self) -> Result<Option<Flushed>, SurfaceError> {
    let dispatched = self
      .queue
      .dispatch_pending(&mut self.board)
      .map(|count| count.cmp(&0))
      .map_err(SurfaceError::Closed)?;
    let flushed = self.flush()?;

    match dispatched {
      std::cmp::Ordering::Greater | std::cmp::Ordering::Less => Ok(None),
      std::cmp::Ordering::Equal => Ok(Some(flushed)),
    }
  }

  fn prepare_guard(&mut self) -> Result<Option<client::backend::ReadEventsGuard>, SurfaceError> {
    match self.connection.prepare_read() {
      Some(guard) => Ok(Some(guard)),
      None => {
        self
          .queue
          .dispatch_pending(&mut self.board)
          .map_err(SurfaceError::Closed)?;

        Ok(None)
      }
    }
  }

  fn after_poll(
    &mut self,
    also: &[BorrowedFd<'_>],
    until: Option<console_core_time::Duration>,
    flushed: Flushed,
    guard: client::backend::ReadEventsGuard,
  ) -> Result<u32, SurfaceError> {
    let socket = self.connection.as_fd();
    let events = match flushed {
      Flushed::Sent => Conditions::READABLE,
      Flushed::Pending => Conditions::READABLE | Conditions::WRITABLE,
    };
    let mut watch = vec![WatchSource::from((socket, events))];

    watch.extend(
      also
        .iter()
        .map(|fd| WatchSource::from((*fd, Conditions::READABLE))),
    );

    let Ok(wait) = deadline(until);

    match wait_sources(&mut watch, wait.as_ref()) {
      Ok(_ready) => {}
      Err(_the_poll_failed) => {
        drop(guard);

        return Ok(0);
      }
    }

    let Ok(heard) = heard_flags(&watch);

    drop(watch);

    self.finish_wait(heard, guard)
  }

  fn finish_wait(
    &mut self,
    heard: SocketHeard,
    guard: client::backend::ReadEventsGuard,
  ) -> Result<u32, SurfaceError> {
    let (socket, rest) = match heard {
      SocketHeard::Absent => {
        drop(guard);

        return Ok(0);
      }
      SocketHeard::Present(socket, rest) => (socket, rest),
    };

    self.read_socket(socket, guard)?;
    self
      .queue
      .dispatch_pending(&mut self.board)
      .map_err(SurfaceError::Closed)?;
    self.hung(socket)?;

    let Ok(spoke) = spokes(&rest);

    Ok(spoke)
  }

  fn read_socket(
    &mut self,
    answer: Conditions,
    guard: client::backend::ReadEventsGuard,
  ) -> Result<(), SurfaceError> {
    match Readiness::from(answer & Conditions::READABLE) {
      Readiness::Ready(_) => match guard.read() {
        Ok(_) => Ok(()),
        Err(fault) => retry_when_ready(fault),
      },
      Readiness::Idle => {
        drop(guard);

        Ok(())
      }
    }
  }

  fn hung(&self, answer: Conditions) -> Result<(), SurfaceError> {
    (!(answer & (Conditions::CLOSED | Conditions::FAILED | Conditions::INVALID)
      != Conditions::EMPTY))
      .then_some(())
      .ok_or(SurfaceError::Hung)?;

    Ok(())
  }
}

fn bind_board(
  globals: &client::globals::GlobalList,
  hand: &QueueHandle<Board>,
) -> Result<Board, SurfaceError> {
  let compositor =
    registry::compositor(globals, hand).map_err(|_| SurfaceError::Global("wl_compositor"))?;
  let shm = registry::shared_memory(globals, hand).map_err(|_| SurfaceError::Global("wl_shm"))?;
  let shell = globals
    .bind::<zwlr_layer_shell_v1::ZwlrLayerShellV1, _, _>(hand, 1..=4, ())
    .map_err(|_| SurfaceError::Global("zwlr_layer_shell_v1, which is what makes a keyboard"))?;
  let Ok(fractional) = fractional_scale(globals, hand);
  let seat = registry::seat(globals, hand, 1..=7).map_err(|_| SurfaceError::Global("wl_seat"))?;
  let Ok(typing) = keyboard_manager(globals, hand);

  Ok(Board {
    compositor,
    shm,
    shell,
    fractional,
    seat,
    up: None,
    frames: Frames::default(),
    scale: Scale::ONE,
    closed: Closed::No,
    typing,
    pointer_events: Vec::new(),
    pointer_at: (0.0, 0.0),
    pointer_button: PointerButton::Released,
  })
}

fn keyboard_manager(
  globals: &client::globals::GlobalList,
  hand: &QueueHandle<Board>,
) -> Result<Option<zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1>, Never> {
  match console_operating_system::wayland::keyboard::manager(globals, hand) {
    Ok(manager) => Ok(Some(manager)),
    Err(_missing) => {
      console_core_logging::warn!(
        "this compositor has no virtual keyboard protocol; the keyboard will draw and type nothing"
      );

      Ok(None)
    }
  }
}

fn fractional_scale(
  globals: &client::globals::GlobalList,
  hand: &QueueHandle<Board>,
) -> Result<Option<Fractional>, Never> {
  let manager_binding = match globals.bind(hand, 1..=1, ()) {
    Ok(found) => Some(found),
    Err(_fractional_scale_is_unavailable) => None,
  };
  let viewporter_binding = match globals.bind(hand, 1..=1, ()) {
    Ok(found) => Some(found),
    Err(_viewporter_is_unavailable) => None,
  };

  Ok(
    manager_binding
      .zip(viewporter_binding)
      .map(|(manager, viewporter)| Fractional {
        manager,
        viewporter,
      }),
  )
}

fn kept_frame(
  kept: &mut Option<(Target, Frame)>,
  target: Target,
) -> Result<Option<&mut Frame>, Never> {
  match kept.as_mut() {
    Some((kept_target, frame)) => match Equality::from(*kept_target == target) {
      Equality::Equal => Ok(Some(frame)),
      Equality::Unequal => Ok(None),
    },
    None => Ok(None),
  }
}

fn same_size(size: Size<u32>, prepared: &PreparedFrame) -> Result<Equality, Never> {
  let Ok(prepared_size) = prepared.size();

  Ok(Equality::from(size == prepared_size))
}

fn deadline(
  until: Option<console_core_time::Duration>,
) -> Result<Option<console_core_time::Duration>, Never> {
  match until {
    None => Ok(None),
    Some(duration) => {
      let long = duration.max(console_core_time::Duration::from_millis(1));
      Ok(Some(long))
    }
  }
}

enum SocketHeard {
  Absent,
  Present(Conditions, Vec<Conditions>),
}

fn heard_flags(watch: &[WatchSource<'_>]) -> Result<SocketHeard, Never> {
  let answer = match watch.first() {
    Some(answer) => answer,
    None => return Ok(SocketHeard::Absent),
  };

  Ok(SocketHeard::Present(
    answer.observed,
    watch.iter().skip(1).map(|polled| polled.observed).collect(),
  ))
}

fn spokes(rest: &[Conditions]) -> Result<u32, Never> {
  let mut spoke = 0u32;

  for (bit, polled) in rest.iter().enumerate() {
    let Ok(position) = fitted::<_, u32>(bit);
    let Ok(()) = mark_spoke(*polled, position, &mut spoke);
  }

  Ok(spoke)
}

fn mark_spoke(polled: Conditions, bit: u32, spoke: &mut u32) -> Result<(), Never> {
  match Readiness::from(polled & Conditions::READABLE) {
    Readiness::Ready(_) => {
      *spoke |= 1u32.wrapping_shl(bit);

      Ok(())
    }
    Readiness::Idle => Ok(()),
  }
}

fn retry_when_ready(fault: WaylandError) -> Result<(), SurfaceError> {
  let issue = match &fault {
    WaylandError::Io(why) => Some(why.kind()),
    WaylandError::Protocol(_) => None,
  };

  match issue {
    Some(std::io::ErrorKind::WouldBlock) => Ok(()),
    Some(_) | None => Err(SurfaceError::Closed(DispatchError::Backend(fault))),
  }
}

impl Board {
  fn close_layer(&mut self) -> Result<(), Never> {
    self.closed = Closed::Yes;

    match self.up.take() {
      Some(closed) => closed.destroy(),
      None => Ok(()),
    }
  }

  fn prepared_target(&self, prepared: &PreparedFrame) -> Result<Option<(&Up, Target)>, Never> {
    let Ok(target) = self.target();
    let matched = target.reject(|candidate| {
      let Ok(equality) = same_size(candidate.device, prepared);

      equality != Equality::Equal
    });

    Ok(self.up.as_ref().zip(matched))
  }

  fn target(&self) -> Result<Option<Target>, Never> {
    let configured = self.up.as_ref().and_then(|up| up.configured);
    Ok(configured.map(|(width, height)| {
      let logical = Size { width, height };
      let Ok(device) = self.scale.device(logical);

      Target {
        logical,
        device,
        scale: self.scale,
      }
    }))
  }
}

impl Up {
  fn destroy(self) -> Result<(), Never> {
    match self.fractional {
      Some(fractional) => {
        fractional.observation.destroy();
        fractional.viewport.destroy();
      }
      None => {}
    }

    self.layer.destroy();
    self.surface.destroy();

    Ok(())
  }

  fn commit(&self, buffer: &wl_buffer::WlBuffer, target: Target) -> Result<(), Never> {
    let Ok(across) = fitted(target.device.width);
    let Ok(down) = fitted(target.device.height);
    self.surface.attach(Some(buffer), 0, 0);

    match &self.fractional {
      Some(fractional) => {
        let Ok(width) = fitted(target.logical.width);
        let Ok(height) = fitted(target.logical.height);
        fractional.viewport.set_destination(width, height);
        self.surface.set_buffer_scale(1);
      }
      None => {
        let Ok(steps) = target.scale.hundred_twentieths();
        let Ok(integer) = fitted(steps.div_ceil(Scale::WHOLE));
        self.surface.set_buffer_scale(integer);
      }
    }

    self.surface.damage_buffer(0, 0, across, down);
    self.surface.commit();

    Ok(())
  }
}

impl Frame {
  fn new(
    shm: &wl_shm::WlShm,
    hand: &QueueHandle<Board>,
    room: Size<u32>,
  ) -> Result<Frame, SurfaceError> {
    let storage =
      ShmBuffer::new(shm, hand, room, wl_shm::Format::Argb8888).map_err(SurfaceError::Memory)?;

    Ok(Frame {
      storage,
      size: room,
      use_: Attached::Released,
    })
  }
}

delegate_dispatch!(Board: [wl_registry::WlRegistry: GlobalListContents] => RegistryEvents);

delegate_dispatch!(Board: [zwlr_layer_surface_v1::ZwlrLayerSurfaceV1: ()] => QueueEvents);

impl HandleEvent<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for Board {
  fn event(
    board: &mut Self,
    layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    event: zwlr_layer_surface_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let up = match board.up.as_mut().reject(|current| &current.layer != layer) {
      Some(current) => current,
      None => return Ok(()),
    };

    let Ok(heard) = console_operating_system::wayland::heard::layer_surface(event);

    match heard {
      console_operating_system::wayland::heard::LayerSurface::Configure {
        serial,
        width,
        height,
      } => {
        layer.ack_configure(serial);
        up.configured = Some((width, height));
      }
      console_operating_system::wayland::heard::LayerSurface::Closed => {
        return board.close_layer();
      }
      console_operating_system::wayland::heard::LayerSurface::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Board: [wl_surface::WlSurface: ()] => QueueEvents);

impl HandleEvent<wl_surface::WlSurface, ()> for Board {
  fn event(
    board: &mut Self,
    surface: &wl_surface::WlSurface,
    event: wl_surface::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = console_operating_system::wayland::heard::surface(event);

    match heard {
      console_operating_system::wayland::heard::Surface::PreferredBufferScale { factor } => {
        let integer_surface = board
          .up
          .as_ref()
          .reject(|up| up.fractional.is_some())
          .map(|up| &up.surface);

        match Equality::from(integer_surface == Some(surface)) {
          Equality::Equal => {
            let Ok(integer) = fitted::<_, u32>(factor.max(1));
            let Ok(scale) = Scale::of(integer.within_limits_multiply(Scale::WHOLE));
            board.scale = scale;
          }
          Equality::Unequal => {}
        }
      }
      console_operating_system::wayland::heard::Surface::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Board: [wp_fractional_scale_v1::WpFractionalScaleV1: ()] => QueueEvents);

impl HandleEvent<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for Board {
  fn event(
    board: &mut Self,
    observation: &wp_fractional_scale_v1::WpFractionalScaleV1,
    event: wp_fractional_scale_v1::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let active = board
      .up
      .as_ref()
      .and_then(|up| up.fractional.as_ref())
      .map(|fractional| &fractional.observation);

    let Ok(heard) = console_operating_system::wayland::heard::fractional_scale(event);

    match (active == Some(observation), heard) {
      (true, console_operating_system::wayland::heard::FractionalScale::Preferred { scale }) => {
        let Ok(preferred) = Scale::of(scale);
        board.scale = preferred;
      }
      (true, console_operating_system::wayland::heard::FractionalScale::Other) | (false, _) => {}
    }

    Ok(())
  }
}

delegate_noop!(Board: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(Board: ignore wp_viewporter::WpViewporter);
delegate_noop!(Board: ignore wp_viewport::WpViewport);
delegate_noop!(Board: ignore wl_compositor::WlCompositor);
delegate_noop!(Board: ignore wl_shm::WlShm);
delegate_noop!(Board: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Board: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(Board: ignore zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1);
delegate_noop!(Board: ignore zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1);

delegate_dispatch!(Board: [wl_buffer::WlBuffer: ()] => QueueEvents);

impl HandleEvent<wl_buffer::WlBuffer, ()> for Board {
  fn event(
    board: &mut Self,
    buffer: &wl_buffer::WlBuffer,
    event: wl_buffer::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    match (
      &mut board.frames.spare,
      matches!(event, wl_buffer::Event::Release),
    ) {
      (Some(frame), true) => {
        let Ok(stored) = frame.storage.buffer();

        match Equality::from(stored == buffer) {
          Equality::Equal => frame.use_ = Attached::Released,
          Equality::Unequal => {}
        }
      }
      (None, _) | (_, false) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Board: [wl_seat::WlSeat: ()] => QueueEvents);

impl HandleEvent<wl_seat::WlSeat, ()> for Board {
  fn event(
    _board: &mut Self,
    seat: &wl_seat::WlSeat,
    event: wl_seat::Event,
    _held: &(),
    hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = console_operating_system::wayland::heard::seat(event);

    match heard {
      console_operating_system::wayland::heard::Seat::Capabilities(client::WEnum::Value(has)) => {
        bind_pointing_devices(seat, has, hand)
      }
      console_operating_system::wayland::heard::Seat::Capabilities(client::WEnum::Unknown(_))
      | console_operating_system::wayland::heard::Seat::Other => Ok(()),
    }
  }
}

fn bind_pointing_devices(
  seat: &wl_seat::WlSeat,
  has: wl_seat::Capability,
  hand: &QueueHandle<Board>,
) -> Result<(), Never> {
  for capability in has.iter() {
    match capability {
      wl_seat::Capability::Touch => {
        seat.get_touch(hand, ());
      }
      wl_seat::Capability::Pointer => {
        seat.get_pointer(hand, ());
      }
      _ => {}
    }
  }

  Ok(())
}

delegate_dispatch!(Board: [wl_touch::WlTouch: ()] => QueueEvents);

impl HandleEvent<wl_touch::WlTouch, ()> for Board {
  fn event(
    board: &mut Self,
    _touch: &wl_touch::WlTouch,
    event: wl_touch::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = console_operating_system::wayland::heard::touch(event);

    match heard {
      console_operating_system::wayland::heard::Touch::Down { x, y, .. } => {
        board.pointer_events.push(PointerEvent::Down { x, y })
      }
      console_operating_system::wayland::heard::Touch::Motion { x, y, .. } => {
        board.pointer_events.push(PointerEvent::Moved { x, y })
      }
      console_operating_system::wayland::heard::Touch::Up { .. }
      | console_operating_system::wayland::heard::Touch::Cancel => {
        board.pointer_events.push(PointerEvent::Up)
      }
      console_operating_system::wayland::heard::Touch::Frame
      | console_operating_system::wayland::heard::Touch::Other => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Board: [wl_pointer::WlPointer: ()] => QueueEvents);

impl HandleEvent<wl_pointer::WlPointer, ()> for Board {
  fn event(
    board: &mut Self,
    _pointer: &wl_pointer::WlPointer,
    event: wl_pointer::Event,
    _held: &(),
    _hand: &QueueHandle<Self>,
  ) -> EventResult {
    let Ok(heard) = console_operating_system::wayland::heard::pointer(event);

    match heard {
      console_operating_system::wayland::heard::Pointer::Enter {
        surface_x,
        surface_y,
        ..
      } => {
        board.pointer_at = (surface_x, surface_y);
      }
      console_operating_system::wayland::heard::Pointer::Motion {
        surface_x,
        surface_y,
        ..
      } => {
        return board.move_pointer((surface_x, surface_y));
      }
      console_operating_system::wayland::heard::Pointer::Button { state, .. } => {
        let button = PointerButton::from(matches!(
          state,
          client::WEnum::Value(wl_pointer::ButtonState::Pressed)
        ));

        return board.button_changed(button);
      }
      console_operating_system::wayland::heard::Pointer::Leave { .. } => {
        return board.leave_pointer();
      }
      console_operating_system::wayland::heard::Pointer::Axis { .. }
      | console_operating_system::wayland::heard::Pointer::Other => {}
    }

    Ok(())
  }
}

impl Board {
  fn move_pointer(&mut self, position: (f64, f64)) -> Result<(), Never> {
    self.pointer_at = position;

    match self.pointer_button {
      PointerButton::Pressed => {
        let (x, y) = position;
        self.pointer_events.push(PointerEvent::Moved { x, y });
      }
      PointerButton::Released => {}
    }

    Ok(())
  }

  fn button_changed(&mut self, button: PointerButton) -> Result<(), Never> {
    self.pointer_button = button;
    let (x, y) = self.pointer_at;
    self.pointer_events.push(match self.pointer_button {
      PointerButton::Pressed => PointerEvent::Down { x, y },
      PointerButton::Released => PointerEvent::Up,
    });

    Ok(())
  }

  fn leave_pointer(&mut self) -> Result<(), Never> {
    match self.pointer_button {
      PointerButton::Pressed => self.button_changed(PointerButton::Released),
      PointerButton::Released => Ok(()),
    }
  }
}

enum PointerButton {
  Pressed,
  Released,
}

impl ::core::convert::From<bool> for PointerButton {
  fn from(pressed: bool) -> Self {
    match pressed {
      true => Self::Pressed,
      false => Self::Released,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn the_keyboard_publishes_the_name_the_desktop_looks_for() -> Result<(), Failure> {
    let name = the_desktops_keyboard_name()?;

    assert_eq!(NAMESPACE, name);

    Ok(())
  }

  fn the_desktops_keyboard_name() -> Result<String, Failure> {
    let at = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
      .with_file_name("console-onscreen")
      .join("src/lib.rs");
    let held = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(at),
    )?;
    let name = held
      .lines()
      .find_map(|line| {
        let rest = line.trim().strip_prefix("pub const KEYBOARD: &str =")?;
        let (_, quoted) = rest.split_once('"')?;
        let (name, _) = quoted.split_once('"')?;

        Some(name.to_string())
      })
      .ok_or("KEYBOARD in what is on the screen")?;

    Ok(name)
  }
}
