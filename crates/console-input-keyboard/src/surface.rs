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

use console_core_computer_concepts::Equality;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_wayland::buffer::{PaintScratch, PaintStart, PreparedFrame, ShmBuffer};
use console_wayland::protocols::wp::fractional_scale::v1::client::{
  wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use console_wayland::protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use console_wayland::scale::Scale;
use std::os::fd::{AsFd, BorrowedFd};

use rustix::event::{Nsecs, PollFd, PollFlags, Secs, Timespec, poll};

use client::backend::WaylandError;
use client::globals::GlobalListContents;
use client::protocol::{
  wl_buffer, wl_compositor, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
  wl_touch,
};
use client::{Connection, Dispatch, DispatchError, EventQueue, QueueHandle, delegate_noop};
use console_wayland::{Connections, Effect, client, protocols_misc, protocols_wlr, registry};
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
      SurfaceError::Compositor(_) => {
        write!(to, "no compositor answered on WAYLAND_DISPLAY")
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
    let connection = console_wayland::connect()
      .run(wayland)
      .map_err(SurfaceError::Compositor)?;
    let (globals, queue) = registry::queue::<Board>(&connection)
      .map_err(|_| SurfaceError::Global("the compositor's list of globals"))?;
    let hand = queue.handle();

    let compositor =
      registry::compositor(&globals, &hand).map_err(|_| SurfaceError::Global("wl_compositor"))?;
    let shm =
      registry::shared_memory(&globals, &hand).map_err(|_| SurfaceError::Global("wl_shm"))?;
    let shell = globals
      .bind::<zwlr_layer_shell_v1::ZwlrLayerShellV1, _, _>(&hand, 1..=4, ())
      .map_err(|_| SurfaceError::Global("zwlr_layer_shell_v1, which is what makes a keyboard"))?;
    let manager_binding = match globals.bind(&hand, 1..=1, ()) {
      Ok(found) => Some(found),
      Err(_fractional_scale_is_unavailable) => None,
    };
    let viewporter_binding = match globals.bind(&hand, 1..=1, ()) {
      Ok(found) => Some(found),
      Err(_viewporter_is_unavailable) => None,
    };
    let fractional = manager_binding
      .zip(viewporter_binding)
      .map(|(manager, viewporter)| Fractional {
        manager,
        viewporter,
      });
    let seat =
      registry::seat(&globals, &hand, 1..=7).map_err(|_| SurfaceError::Global("wl_seat"))?;
    let typing = console_wayland::keyboard::manager(&globals, &hand).map_or_else(
      |_| {
        console_core_logging::warn!(
          "this compositor has no virtual keyboard protocol; the keyboard will draw and type nothing"
        );
        None
      },
      Some,
    );

    let board = Board {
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
    };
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
        let Ok(integer) = Scale::of(steps.div_ceil(Scale::WHOLE).saturating_mul(Scale::WHOLE));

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
    let (up, target) = match self.board.up.as_ref().zip(available_target) {
      Some(configured) => configured,
      None => return Ok(Visibility::NotYet),
    };
    let size = target.device;
    let hand = self.queue.handle();
    let mut frame = match self.board.frames.spare.take() {
      Some(spare) => match (spare.size == size, spare.use_) {
        (true, Attached::Released) => spare,
        (false, _) | (true, Attached::Pressed) => Frame::new(&self.board.shm, &hand, size)?,
      },
      None => Frame::new(&self.board.shm, &hand, size)?,
    };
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
    let Ok(()) = up.commit(buffer, target);
    frame.use_ = Attached::Pressed;

    match keep {
      Retention::Resting => self.board.frames.kept = Some((target, frame)),
      Retention::Transient => self.board.frames.spare = Some(frame),
    }

    let _flushed = self.flush()?;

    Ok(Visibility::Yes)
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
    let frame = match self.board.frames.kept.as_mut() {
      Some((kept, frame)) => match Equality::from(*kept == target) {
        Equality::Equal => frame,
        Equality::Unequal => return Ok(Visibility::NotYet),
      },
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
    let Ok(available_target) = self.board.target();
    let (up, target) = match self.board.up.as_ref().zip(available_target) {
      Some(configured) => configured,
      None => return Ok(Visibility::NotYet),
    };
    let size = target.device;
    let Ok(prepared_size) = prepared.size();

    match Equality::from(size == prepared_size) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(Visibility::NotYet),
    }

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
    let dispatched = self
      .queue
      .dispatch_pending(&mut self.board)
      .map(|count| count.cmp(&0))
      .map_err(SurfaceError::Closed)?;
    let flushed = self.flush()?;

    match dispatched {
      std::cmp::Ordering::Greater | std::cmp::Ordering::Less => return Ok(0),
      std::cmp::Ordering::Equal => {}
    }

    let guard = match self.connection.prepare_read() {
      Some(guard) => guard,
      None => {
        self
          .queue
          .dispatch_pending(&mut self.board)
          .map_err(SurfaceError::Closed)?;
        return Ok(0);
      }
    };

    let socket = self.connection.as_fd();
    let events = match flushed {
      Flushed::Sent => PollFlags::IN,
      Flushed::Pending => PollFlags::IN | PollFlags::OUT,
    };
    let mut watch = vec![PollFd::from_borrowed_fd(socket, events)];
    watch.extend(
      also
        .iter()
        .map(|fd| PollFd::from_borrowed_fd(*fd, PollFlags::IN)),
    );
    let wait = match until {
      None => None,
      Some(duration) => {
        let long = duration.max(console_core_time::Duration::from_millis(1));
        let Ok(seconds) = fitted::<u64, Secs>(long.as_secs());
        let Ok(nanoseconds) = fitted::<u32, Nsecs>(long.subsec_nanos());

        Some(Timespec {
          tv_sec: seconds,
          tv_nsec: nanoseconds,
        })
      }
    };

    match poll(&mut watch, wait.as_ref()) {
      Ok(_ready) => {}
      Err(_the_poll_failed) => {
        drop(guard);
        return Ok(0);
      }
    }

    let answer = match watch.first() {
      Some(answer) => answer,
      None => {
        drop(guard);
        return Ok(0);
      }
    };

    match Membership::from(answer.revents().contains(PollFlags::IN)) {
      Membership::Included => match guard.read() {
        Ok(_) => {}
        Err(fault) => retry_when_ready(fault)?,
      },
      Membership::Excluded => drop(guard),
    }

    self
      .queue
      .dispatch_pending(&mut self.board)
      .map_err(SurfaceError::Closed)?;

    (!(answer
      .revents()
      .intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL)))
    .then_some(())
    .ok_or(SurfaceError::Hung)?;

    let mut spoke = 0u32;

    for (bit, polled) in watch.iter().skip(1).enumerate() {
      match Membership::from(polled.revents().contains(PollFlags::IN)) {
        Membership::Included => {
          let Ok(bit_2) = fitted::<_, u32>(bit);

          spoke |= 1u32.wrapping_shl(bit_2);
        }
        Membership::Excluded => {}
      }
    }

    Ok(spoke)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wait() -> impl Effect<(), SurfaceError, Self> {
    |screen: &mut Self| {
      screen
        .queue
        .blocking_dispatch(&mut screen.board)
        .map(|_| ())
        .map_err(SurfaceError::Closed)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn catch_up() -> impl Effect<(), SurfaceError, Self> {
    |screen: &mut Self| {
      screen
        .queue
        .roundtrip(&mut screen.board)
        .map(|_| ())
        .map_err(SurfaceError::Closed)
    }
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

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Board {
  fn event(
    _board: &mut Self,
    _registry: &wl_registry::WlRegistry,
    _event: wl_registry::Event,
    _held: &GlobalListContents,
    _connection: &Connection,
    _hand: &QueueHandle<Self>,
  ) {
  }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for Board {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    allow(
      explicit016_no_wildcard_arm,
      reason = "a Wayland protocol enum is somebody else's and is marked non_exhaustive, so the compiler demands an arm for the events this version of the protocol has not heard of; what this desktop does about one is nothing"
    )
  )]
  fn event(
    board: &mut Self,
    layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    event: zwlr_layer_surface_v1::Event,
    _held: &(),
    _connection: &Connection,
    _hand: &QueueHandle<Self>,
  ) {
    let up = match board.up.as_mut() {
      Some(up) => up,
      None => return,
    };

    match Equality::from(&up.layer == layer) {
      Equality::Equal => {}
      Equality::Unequal => return,
    };

    match event {
      zwlr_layer_surface_v1::Event::Configure {
        serial,
        width,
        height,
      } => {
        layer.ack_configure(serial);
        up.configured = Some((width, height));
      }
      zwlr_layer_surface_v1::Event::Closed => {
        board.closed = Closed::Yes;

        match board.up.take() {
          Some(closed) => {
            let Ok(()) = closed.destroy();
          }
          None => {}
        }
      }
      _ => {}
    }
  }
}

impl Dispatch<wl_surface::WlSurface, ()> for Board {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    allow(
      explicit016_no_wildcard_arm,
      reason = "a Wayland protocol enum is somebody else's and is marked non_exhaustive, so the compiler demands an arm for the events this version of the protocol has not heard of; what this desktop does about one is nothing"
    )
  )]
  fn event(
    board: &mut Self,
    surface: &wl_surface::WlSurface,
    event: wl_surface::Event,
    _held: &(),
    _connection: &Connection,
    _hand: &QueueHandle<Self>,
  ) {
    match event {
      wl_surface::Event::PreferredBufferScale { factor } => {
        let integer_surface = board
          .up
          .as_ref()
          .filter(|up| up.fractional.is_none())
          .map(|up| &up.surface);

        match Equality::from(integer_surface == Some(surface)) {
          Equality::Equal => {
            let Ok(integer) = fitted::<_, u32>(factor.max(1));
            let Ok(scale) = Scale::of(integer.saturating_mul(Scale::WHOLE));
            board.scale = scale;
          }
          Equality::Unequal => {}
        }
      }
      _ => {}
    }
  }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for Board {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    allow(
      explicit016_no_wildcard_arm,
      reason = "the protocol enum is non-exhaustive and only preferred scale changes the raster target"
    )
  )]
  fn event(
    board: &mut Self,
    observation: &wp_fractional_scale_v1::WpFractionalScaleV1,
    event: wp_fractional_scale_v1::Event,
    _held: &(),
    _connection: &Connection,
    _hand: &QueueHandle<Self>,
  ) {
    let active = board
      .up
      .as_ref()
      .and_then(|up| up.fractional.as_ref())
      .map(|fractional| &fractional.observation);

    match (active == Some(observation), event) {
      (true, wp_fractional_scale_v1::Event::PreferredScale { scale }) => {
        let Ok(preferred) = Scale::of(scale);
        board.scale = preferred;
      }
      _ => {}
    }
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

impl Dispatch<wl_buffer::WlBuffer, ()> for Board {
  fn event(
    board: &mut Self,
    buffer: &wl_buffer::WlBuffer,
    event: wl_buffer::Event,
    _held: &(),
    _connection: &Connection,
    _hand: &QueueHandle<Self>,
  ) {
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
  }
}

impl Dispatch<wl_seat::WlSeat, ()> for Board {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    allow(
      explicit016_no_wildcard_arm,
      reason = "a Wayland protocol enum is somebody else's and is marked non_exhaustive, so the compiler demands an arm for the events this version of the protocol has not heard of; what this desktop does about one is nothing"
    )
  )]
  fn event(
    _board: &mut Self,
    seat: &wl_seat::WlSeat,
    event: wl_seat::Event,
    _held: &(),
    _connection: &Connection,
    hand: &QueueHandle<Self>,
  ) {
    match event {
      wl_seat::Event::Capabilities { capabilities } => {
        let has = match capabilities {
          client::WEnum::Value(has) => has,
          client::WEnum::Unknown(_) => return,
        };

        match Membership::from(has.contains(wl_seat::Capability::Touch)) {
          Membership::Included => {
            seat.get_touch(hand, ());
          }
          Membership::Excluded => {
            {};
          }
        }

        match Membership::from(has.contains(wl_seat::Capability::Pointer)) {
          Membership::Included => {
            seat.get_pointer(hand, ());
          }
          Membership::Excluded => {
            {};
          }
        }
      }
      _ => {}
    }
  }
}

impl Dispatch<wl_touch::WlTouch, ()> for Board {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    allow(
      explicit016_no_wildcard_arm,
      reason = "a Wayland protocol enum is somebody else's and is marked non_exhaustive, so the compiler demands an arm for the events this version of the protocol has not heard of; what this desktop does about one is nothing"
    )
  )]
  fn event(
    board: &mut Self,
    _touch: &wl_touch::WlTouch,
    event: wl_touch::Event,
    _held: &(),
    _connection: &Connection,
    _hand: &QueueHandle<Self>,
  ) {
    match event {
      wl_touch::Event::Down { x, y, .. } => {
        board.pointer_events.push(PointerEvent::Down { x, y })
      }
      wl_touch::Event::Motion { x, y, .. } => {
        board.pointer_events.push(PointerEvent::Moved { x, y })
      }
      wl_touch::Event::Up { .. } => board.pointer_events.push(PointerEvent::Up),
      wl_touch::Event::Cancel => board.pointer_events.push(PointerEvent::Up),
      _ => {}
    }
  }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Board {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    allow(
      explicit016_no_wildcard_arm,
      reason = "a Wayland protocol enum is somebody else's and is marked non_exhaustive, so the compiler demands an arm for the events this version of the protocol has not heard of; what this desktop does about one is nothing"
    )
  )]
  fn event(
    board: &mut Self,
    _pointer: &wl_pointer::WlPointer,
    event: wl_pointer::Event,
    _held: &(),
    _connection: &Connection,
    _hand: &QueueHandle<Self>,
  ) {
    match event {
      wl_pointer::Event::Enter {
        surface_x,
        surface_y,
        ..
      } => {
        board.pointer_at = (surface_x, surface_y);
      }
      wl_pointer::Event::Motion {
        surface_x,
        surface_y,
        ..
      } => {
        board.pointer_at = (surface_x, surface_y);

        match board.pointer_button {
          PointerButton::Pressed => {
            board.pointer_events.push(PointerEvent::Moved {
              x: surface_x,
              y: surface_y,
            });
          }
          PointerButton::Released => {}
        }
      }
      wl_pointer::Event::Button { state, .. } => {
        board.pointer_button = PointerButton::from(matches!(
          state,
          client::WEnum::Value(wl_pointer::ButtonState::Pressed)
        ));
        let (x, y) = board.pointer_at;
        board.pointer_events.push(match board.pointer_button {
          PointerButton::Pressed => PointerEvent::Down { x, y },
          PointerButton::Released => PointerEvent::Up,
        });
      }
      wl_pointer::Event::Leave { .. } => match board.pointer_button {
        PointerButton::Pressed => {
          board.pointer_button = PointerButton::Released;
          board.pointer_events.push(PointerEvent::Up);
        }
        PointerButton::Released => {}
      },
      _ => {}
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
