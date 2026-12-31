//! A private Wayland host which delivers scripted seat events to nested mode.

use super::{Failure, Result};
use console_compositor_core::input::{Press, RelativeMotion};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_computer_concepts::Equality;
use console_core_effect::{
  Clock, LiveClock, Step, iterate_effect,
  portable::{Effect, run_shared},
};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_input_event_devices::keys::KeyCode;
use console_operating_system::descriptor_wait::{LocalPolling, Polling};
use console_operating_system::latch::{self, Latch, LocalWakeups};
use console_operating_system::unix_stream::{self, LocalSocket};
use console_operating_system::wayland::protocols::wp::pointer_constraints::zv1::server::{
  zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
};
use console_operating_system::wayland::protocols::wp::presentation_time::server::{
  wp_presentation, wp_presentation_feedback,
};
use console_operating_system::wayland::protocols::wp::relative_pointer::zv1::server::{
  zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use console_operating_system::wayland::protocols::wp::viewporter::server::{
  wp_viewport, wp_viewporter,
};
use console_operating_system::wayland::protocols::xdg::shell::server::{
  xdg_surface, xdg_toplevel, xdg_wm_base,
};
use console_operating_system::wayland::server::protocol::{
  wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_region, wl_seat, wl_shm,
  wl_shm_pool, wl_surface, wl_touch,
};
use console_operating_system::wayland::server::{
  Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
};
use console_operating_system::wayland::surface::{PointerCapture, RelativePointerSupport};
use console_operating_system_descriptors::{Conditions, WatchSource};
use console_program_lifetime::threads::{LocalThreads, spawn};
use std::cmp::Ordering;
use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::{Builder, JoinHandle};

enum HostTurn {
  Halt,
  Wait,
}

pub const KEYMAP: &[u8] = c"xkb_keymap { }".to_bytes_with_nul();

pub enum Event {
  Enter {
    x: f64,
    y: f64,
  },
  Leave,
  Motion {
    x: f64,
    y: f64,
  },
  RelativeMotion(RelativeMotion),
  Click,
  Button {
    code: KeyCode,
    press: Press,
  },
  Key,
  KeyEdge {
    code: KeyCode,
    press: Press,
  },
  TouchDown {
    id: i32,
    x: f64,
    y: f64,
  },
  TouchMotion {
    id: i32,
    x: f64,
    y: f64,
  },
  TouchUp(i32),
  TouchFrame,
  TouchCancel,
  Present,
  HoldPresentation(SyncSender<()>),
  HoldFrames(SyncSender<()>),
  ReleaseFrames,
  ReportDamage(SyncSender<Vec<Rectangle<i32>>>),
  WatchPixels(Vec<Point<u32>>, SyncSender<()>),
  AwaitPixel {
    slot: u32,
    expected: [u8; 4],
    reply: SyncSender<std::result::Result<(), String>>,
  },
  ReportFrame(SyncSender<FrameObservation>),
  HoldBuffers(SyncSender<()>),
  ReleaseBuffers,
  ReportPointerCapture(SyncSender<PointerCapture>),
  ReleasePointerCapture,
  RemovePointerCapability,
  Quit,
}

pub struct Host {
  commands: SyncSender<Event>,
  stop_request: SyncSender<()>,
  wake: File,
  driver: Driver,
}

enum Driver {
  Running(JoinHandle<std::result::Result<(), String>>),
  Joined,
}

#[derive(Default, PartialEq, Eq)]
enum Presentation {
  #[default]
  Automatic,
  Deferred,
}

#[derive(Default)]
enum BufferRelease {
  #[default]
  Immediate,
  Deferred(Vec<wl_buffer::WlBuffer>),
}

#[derive(Default)]
enum FrameDelivery {
  #[default]
  Immediate,
  Deferred(Vec<wl_callback::WlCallback>),
}

#[derive(Clone, Debug, Default)]
pub enum PixelSamples {
  #[default]
  Waiting,
  Captured(Vec<[u8; 4]>),
  Failed(String),
}

#[derive(Debug)]
pub struct FrameObservation {
  pub damage: Vec<Rectangle<i32>>,
  pub samples: PixelSamples,
}

impl Host {
  pub fn start(path: &Path) -> Result<Self> {
    Self::launch(
      path,
      Presentation::Automatic,
      RelativePointerSupport::Unavailable,
    )
  }

  pub fn with_relative_pointer(path: &Path) -> Result<Self> {
    Self::launch(
      path,
      Presentation::Automatic,
      RelativePointerSupport::Available,
    )
  }

  pub fn hold_presentation(path: &Path) -> Result<Self> {
    Self::launch(
      path,
      Presentation::Deferred,
      RelativePointerSupport::Unavailable,
    )
  }

  fn launch(
    path: &Path,
    presentation: Presentation,
    relative_pointer: RelativePointerSupport,
  ) -> Result<Self> {
    let listener = LocalSocket::run(unix_stream::bind(path))?;
    LocalSocket::run(unix_stream::listener_mode(
      &listener,
      unix_stream::Mode::Nonblocking,
    ))?;
    let (commands, inbox) = sync_channel(64);
    let (shutdown, stopping) = sync_channel(1);
    let Latch { waiting, saying } = LocalWakeups::run(latch::pipe())?;
    let driver = LocalThreads::run(spawn(Builder::new(), move || {
      let run = || -> Result<()> {
        let state = State {
          presentation,
          ..State::default()
        };
        let server = Display::new()?;
        let handle = server.handle();
        let _compositor = handle.create_global::<State, wl_compositor::WlCompositor, ()>(4, ());
        let _shared = handle.create_global::<State, wl_shm::WlShm, ()>(1, ());
        let _viewport = handle.create_global::<State, wp_viewporter::WpViewporter, ()>(1, ());
        let _presentation =
          handle.create_global::<State, wp_presentation::WpPresentation, ()>(1, ());
        let _shell = handle.create_global::<State, xdg_wm_base::XdgWmBase, ()>(1, ());
        let _seat = handle.create_global::<State, wl_seat::WlSeat, ()>(5, ());

        match relative_pointer {
          RelativePointerSupport::Available => {
            let _global = handle.create_global::<
              State, zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, (),
            >(1, ());
            let _constraints = handle
              .create_global::<State, zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, ()>(
                1,
                (),
              );
          }
          RelativePointerSupport::Unavailable => {}
        }

        let step = |services: &mut (DisplayHandle, Display<State>, State)| -> Result<Option<()>> {
          let Ok(()) = LocalWakeups::run(latch::drain(&waiting));
          let (display_handle, display, runtime) = match stopping.try_recv() {
            Ok(()) | Err(std::sync::mpsc::TryRecvError::Disconnected) => return Ok(Some(())),
            Err(std::sync::mpsc::TryRecvError::Empty) => services,
          };

          let accepted = match LocalSocket::run(unix_stream::accept(&listener)) {
            Ok((connection, _address)) => Some(connection),
            Err(fault) => match Equality::from(fault.kind() == io::ErrorKind::WouldBlock) {
              Equality::Equal => None,
              Equality::Unequal => return Err(Failure::from(fault)),
            },
          };

          match accepted {
            Some(connection) => {
              #[cfg_attr(
                dylint_lib = "explicit081_no_shared_ownership",
                expect(
                  explicit081_no_shared_ownership,
                  reason = "Wayland requires Arc<ClientData> when registering a client, and this test supplies an empty record"
                )
              )]
              let _client = display_handle.insert_client(connection, Arc::new(()))?;
            }
            None => {}
          }

          let _requests = display.dispatch_clients(runtime)?;

          for command in inbox.try_iter() {
            match command {
              Event::Quit => return Ok(Some(())),
              Event::Present => {
                runtime.presentation = Presentation::Automatic;
                let Ok(()) = runtime.present();
              }
              Event::HoldPresentation(done) => {
                runtime.presentation = Presentation::Deferred;
                done.send(())?;
              }
              Event::HoldFrames(done) => {
                runtime.delivery = FrameDelivery::Deferred(Vec::new());
                done.send(())?;
              }
              Event::ReleaseFrames => match std::mem::take(&mut runtime.delivery) {
                FrameDelivery::Deferred(callbacks) => {
                  for callback in callbacks {
                    callback.done(1);
                  }
                }
                FrameDelivery::Immediate => {}
              },
              Event::ReportDamage(reply) => reply.send(runtime.damage.clone())?,
              Event::WatchPixels(points, ready) => {
                runtime.watched_pixels = points;
                runtime.pixels = PixelSamples::Waiting;
                runtime.pixel_waiter = None;
                ready.send(())?;
              }
              Event::AwaitPixel {
                slot,
                expected,
                reply,
              } => {
                runtime.pixel_waiter = Some(PixelWaiter {
                  slot,
                  expected,
                  reply,
                });
                let Ok(()) = runtime.notify_pixel_waiter();
              }
              Event::ReportFrame(reply) => reply.send(FrameObservation {
                damage: runtime.damage.clone(),
                samples: runtime.pixels.clone(),
              })?,
              Event::HoldBuffers(done) => {
                match runtime.buffer_release {
                  BufferRelease::Immediate => {
                    runtime.buffer_release = BufferRelease::Deferred(Vec::new())
                  }
                  BufferRelease::Deferred(_) => {}
                }

                done.send(())?;
              }
              Event::ReleaseBuffers => match std::mem::take(&mut runtime.buffer_release) {
                BufferRelease::Immediate => {}
                BufferRelease::Deferred(buffers) => {
                  for buffer in buffers {
                    buffer.release();
                  }
                }
              },
              Event::ReportPointerCapture(reply) => {
                let capture = match (&runtime.locked_pointer, &runtime.confined_pointer) {
                  (Some(_), _) => PointerCapture::Locked,
                  (None, Some(_)) => PointerCapture::Confined,
                  (None, None) => PointerCapture::Free,
                };
                reply.send(capture)?;
              }
              Event::ReleasePointerCapture => {
                match runtime.locked_pointer.take() {
                  Some(locked) => locked.unlocked(),
                  None => {}
                }

                match runtime.confined_pointer.take() {
                  Some(confined) => confined.unconfined(),
                  None => {}
                }
              }
              Event::RemovePointerCapability => {
                let seat = runtime.seat.as_ref().ok_or("host seat missing")?;
                seat.capabilities(wl_seat::Capability::Keyboard | wl_seat::Capability::Touch);
              }
              event @ (Event::Enter { .. }
              | Event::Leave
              | Event::Motion { .. }
              | Event::RelativeMotion(_)
              | Event::Click
              | Event::Button { .. }
              | Event::Key
              | Event::KeyEdge { .. }
              | Event::TouchDown { .. }
              | Event::TouchMotion { .. }
              | Event::TouchUp(_)
              | Event::TouchFrame
              | Event::TouchCancel) => runtime.deliver(event)?,
            }
          }

          display.flush_clients()?;
          Ok(None)
        };
        let Ok(clock) = LiveClock::started();
        let mut services = (handle, server, state);
        let service_turn = |runtime: &mut (DisplayHandle, Display<State>, State)| {
          let completion = step(runtime)?;
          let turn = completion.map_or(HostTurn::Wait, |()| HostTurn::Halt);

          match turn {
            HostTurn::Halt => Ok(Step::Halt(())),
            HostTurn::Wait => {
              wait_for_host(&listener, &runtime.1, &waiting, &clock)?;
              Ok(Step::Again(()))
            }
          }
        };
        iterate_effect((), |()| &service_turn).run(&mut services)
      };
      run().map_err(|fault| fault.to_string())
    }))?;

    Ok(Self {
      commands,
      stop_request: shutdown,
      wake: saying,
      driver: Driver::Running(driver),
    })
  }

  pub fn send(&self, event: Event) -> Result<()> {
    self.commands.send(event)?;
    let _notification = run_shared(latch::offer(), &self.wake)?;
    Ok(())
  }

  pub fn pause_presentation(&self) -> Result<()> {
    let (done, ready) = sync_channel(1);
    self.send(Event::HoldPresentation(done))?;
    ready.recv_timeout(Duration::from_secs(5))?;

    Ok(())
  }

  pub fn pointer_capture(&self) -> Result<PointerCapture> {
    let (reply, result) = sync_channel(1);
    self.send(Event::ReportPointerCapture(reply))?;
    let capture = result.recv_timeout(Duration::from_secs(5))?;

    Ok(capture)
  }

  pub fn damage(&self) -> Result<Vec<Rectangle<i32>>> {
    let (reply, result) = sync_channel(1);
    self.send(Event::ReportDamage(reply))?;

    let damage = result.recv_timeout(Duration::from_secs(5))?;

    Ok(damage)
  }

  pub fn hold_buffers(&self) -> Result<()> {
    let (done, ready) = sync_channel(1);
    self.send(Event::HoldBuffers(done))?;
    ready.recv_timeout(Duration::from_secs(5))?;

    Ok(())
  }

  pub fn hold_frames(&self) -> Result<()> {
    let (done, ready) = sync_channel(1);
    self.send(Event::HoldFrames(done))?;
    ready.recv_timeout(Duration::from_secs(5))?;

    Ok(())
  }

  pub fn watch_pixels(&self, points: Vec<Point<u32>>) -> Result<()> {
    let (ready, waiting) = sync_channel(1);
    self.send(Event::WatchPixels(points, ready))?;
    waiting.recv_timeout(Duration::from_secs(5))?;

    Ok(())
  }

  pub fn frame(&self) -> Result<FrameObservation> {
    let (reply, result) = sync_channel(1);
    self.send(Event::ReportFrame(reply))?;
    let observation = result.recv_timeout(Duration::from_secs(5))?;

    Ok(observation)
  }

  pub fn await_pixel(&self, slot: u32, expected: [u8; 4]) -> Result<()> {
    let (reply, result) = sync_channel(1);
    self.send(Event::AwaitPixel {
      slot,
      expected,
      reply,
    })?;
    let outcome = result.recv_timeout(Duration::from_secs(5))?;

    outcome.map_err(Failure::from)
  }

  pub fn stop(mut self) -> Result<()> {
    self.send(Event::Quit)?;
    self.finish_driver()
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the nonblocking Wayland fixture finishes on Quit or at its 30-second deadline"
    )
  )]
  fn finish_driver(&mut self) -> Result<()> {
    let driver = match std::mem::replace(&mut self.driver, Driver::Joined) {
      Driver::Running(driver) => driver,
      Driver::Joined => return Ok(()),
    };
    let ended = driver
      .join()
      .map_err(|_panic| "Wayland test host panicked")?;
    ended.map_err(Failure::from)
  }
}

fn wait_for_host(
  listener: &impl AsFd,
  display: &Display<State>,
  waiting: &impl AsFd,
  clock: &LiveClock,
) -> Result<()> {
  let Ok(elapsed) = clock.elapsed();
  let remaining = Duration::from_secs(30).within_limits_subtract(elapsed);

  match remaining.cmp(&Duration::ZERO) {
    Ordering::Equal | Ordering::Less => return Err(Failure::from("Wayland test host timed out")),
    Ordering::Greater => {}
  }

  let mut sources = [
    WatchSource::from((listener.as_fd(), Conditions::READABLE)),
    WatchSource::from((display.as_fd(), Conditions::READABLE)),
    WatchSource::from((waiting.as_fd(), Conditions::READABLE)),
  ];
  let _wake = LocalPolling.wait(&mut sources, Some(remaining))?;

  Ok(())
}

impl Drop for Host {
  fn drop(&mut self) {
    match &self.driver {
      Driver::Running(driver) => match Equality::from(driver.is_finished()) {
        Equality::Unequal => {
          let _already_stopping = self.stop_request.try_send(());
          let _notification = run_shared(latch::offer(), &self.wake);
        }
        Equality::Equal => {}
      },
      Driver::Joined => {}
    }

    let _ended = console_core_state_machine::portable::run_on_drop(
      Self::finish_driver,
      self,
      "after signalling and waking the fixture, reap its driver before reusing the display socket, bounded by the host deadline",
    );
  }
}

struct PixelWaiter {
  slot: u32,
  expected: [u8; 4],
  reply: SyncSender<std::result::Result<(), String>>,
}

#[derive(Default)]
struct State {
  presentation: Presentation,
  delivery: FrameDelivery,
  frame_requests: Vec<wl_callback::WlCallback>,
  buffer_release: BufferRelease,
  attached: Option<wl_buffer::WlBuffer>,
  watched_pixels: Vec<Point<u32>>,
  pixels: PixelSamples,
  pixel_waiter: Option<PixelWaiter>,
  pending_damage: Vec<Rectangle<i32>>,
  damage: Vec<Rectangle<i32>>,
  feedback: Vec<wp_presentation_feedback::WpPresentationFeedback>,
  surface: Option<wl_surface::WlSurface>,
  seat: Option<wl_seat::WlSeat>,
  pointer: Option<wl_pointer::WlPointer>,
  relative_pointer: Option<zwp_relative_pointer_v1::ZwpRelativePointerV1>,
  locked_pointer: Option<zwp_locked_pointer_v1::ZwpLockedPointerV1>,
  confined_pointer: Option<zwp_confined_pointer_v1::ZwpConfinedPointerV1>,
  keyboard: Option<wl_keyboard::WlKeyboard>,
  touch: Option<wl_touch::WlTouch>,
  serial: u32,
}

impl State {
  fn buffer_committed(&mut self) -> std::result::Result<(), Never> {
    let buffer = match self.attached.take() {
      Some(attached) => attached,
      None => {
        self.pending_damage.clear();
        return Ok(());
      }
    };
    core::mem::swap(&mut self.damage, &mut self.pending_damage);
    self.pending_damage.clear();
    let Ok(()) = self.buffer_committed_pixels(&buffer);

    let Ok(()) = self.notify_pixel_waiter();

    match &mut self.buffer_release {
      BufferRelease::Immediate => buffer.release(),
      BufferRelease::Deferred(buffers) => buffers.push(buffer),
    }

    Ok(())
  }

  fn buffer_committed_pixels(
    &mut self,
    buffer: &console_operating_system::wayland::server::protocol::wl_buffer::WlBuffer,
  ) -> core::result::Result<(), Never> {
    self.pixels = match (self.watched_pixels.as_slice(), buffer.data::<Buffer>()) {
      ([], _) => PixelSamples::Waiting,
      ([_, ..], None) => PixelSamples::Failed("host buffer storage missing".to_owned()),
      (points @ [_, ..], Some(storage)) => match points
        .iter()
        .map(|point| storage.pixel(*point))
        .collect::<io::Result<Vec<_>>>()
      {
        Ok(colors) => PixelSamples::Captured(colors),
        Err(fault) => PixelSamples::Failed(fault.to_string()),
      },
    };
    Ok(())
  }

  fn notify_pixel_waiter(&mut self) -> std::result::Result<(), Never> {
    let outcome = match (&self.pixel_waiter, &self.pixels) {
      (Some(waiter), PixelSamples::Captured(pixels)) => {
        let Ok(at) = index(waiter.slot);
        (pixels.get(at) == Some(&waiter.expected)).then_some(Ok(()))
      }
      (Some(_), PixelSamples::Failed(message)) => Some(Err(message.clone())),
      (Some(_), PixelSamples::Waiting) | (None, _) => None,
    };

    match outcome {
      Some(reply) => {
        let waiter = self.pixel_waiter.take();
        let _sent = waiter.map(|pending| pending.reply.send(reply));
      }
      None => {}
    }

    Ok(())
  }

  fn present(&mut self) -> std::result::Result<(), Never> {
    for frame in self.feedback.drain(..) {
      frame.presented(
        0,
        1,
        0,
        16_666_667,
        0,
        1,
        wp_presentation_feedback::Kind::Vsync,
      );
    }

    Ok(())
  }

  fn deliver(&mut self, event: Event) -> Result<()> {
    self.serial = self.serial.wrapping_add(1);
    let serial = self.serial;
    let surface = self.surface.as_ref().ok_or("nested window missing")?;
    let pointer = self.pointer.as_ref().ok_or("host pointer missing")?;
    let keyboard = self.keyboard.as_ref().ok_or("host keyboard missing")?;

    match event {
      Event::Enter { x, y } => {
        keyboard.enter(serial, surface, Vec::new());
        keyboard.modifiers(serial, 0, 0, 0, 0);
        pointer.enter(serial, surface, x, y);
        pointer.frame();
      }
      Event::Leave => {
        keyboard.leave(serial, surface);
        pointer.leave(serial, surface);
        pointer.frame();
      }
      Event::Motion { x, y } => {
        pointer.motion(serial, x, y);
        pointer.frame();
      }
      Event::RelativeMotion(motion) => {
        let relative = self
          .relative_pointer
          .as_ref()
          .ok_or("host relative pointer missing")?;
        let Ok(high) = console_core_number_conversion::fitted::<u64, u32>(
          motion.microseconds.wrapping_shr(u32::BITS),
        );
        let Ok(low) = console_core_number_conversion::fitted::<u64, u32>(
          motion.microseconds & u64::from(u32::MAX),
        );
        relative.relative_motion(
          high,
          low,
          motion.delta.x,
          motion.delta.y,
          motion.unaccelerated.x,
          motion.unaccelerated.y,
        );
      }
      Event::Click => {
        pointer.button(serial, serial, 272, wl_pointer::ButtonState::Pressed);
        pointer.button(
          serial.wrapping_add(1),
          serial,
          272,
          wl_pointer::ButtonState::Released,
        );
        pointer.frame();
      }
      Event::Button { code, press } => {
        let Ok(state) = Self::deliver_for_button(press);
        pointer.button(serial, serial, u32::from(code.0), state);
        pointer.frame();
      }
      Event::Key => {
        keyboard.key(serial, serial, 30, wl_keyboard::KeyState::Pressed);
        keyboard.key(
          serial.wrapping_add(1),
          serial,
          30,
          wl_keyboard::KeyState::Released,
        );
      }
      Event::KeyEdge { code, press } => {
        let Ok(state) = Self::deliver_for_key_edge(press);
        keyboard.key(serial, serial, u32::from(code.0), state);
      }
      Event::TouchDown { id, x, y } => {
        let touch = self.touch.as_ref().ok_or("host touchscreen missing")?;
        touch.down(serial, serial, surface, id, x, y);
      }
      Event::TouchMotion { id, x, y } => {
        let touch = self.touch.as_ref().ok_or("host touchscreen missing")?;
        touch.motion(serial, id, x, y);
      }
      Event::TouchUp(id) => {
        let touch = self.touch.as_ref().ok_or("host touchscreen missing")?;
        touch.up(serial, serial, id);
      }
      Event::TouchFrame => {
        let touch = self.touch.as_ref().ok_or("host touchscreen missing")?;
        touch.frame();
      }
      Event::TouchCancel => {
        let touch = self.touch.as_ref().ok_or("host touchscreen missing")?;
        touch.cancel();
      }
      Event::Quit
      | Event::Present
      | Event::HoldPresentation(_)
      | Event::HoldFrames(_)
      | Event::ReleaseFrames
      | Event::ReportDamage(_)
      | Event::HoldBuffers(_)
      | Event::ReleaseBuffers
      | Event::WatchPixels(_, _)
      | Event::AwaitPixel { .. }
      | Event::ReportFrame(_)
      | Event::ReportPointerCapture(_)
      | Event::ReleasePointerCapture
      | Event::RemovePointerCapability => {}
    }

    Ok(())
  }

  fn deliver_for_button(
    press: Press,
  ) -> core::result::Result<
    console_operating_system::wayland::server::protocol::wl_pointer::ButtonState,
    Never,
  > {
    Ok(match press {
      Press::Down => wl_pointer::ButtonState::Pressed,
      Press::Up => wl_pointer::ButtonState::Released,
    })
  }

  fn deliver_for_key_edge(
    press: Press,
  ) -> core::result::Result<
    console_operating_system::wayland::server::protocol::wl_keyboard::KeyState,
    Never,
  > {
    Ok(match press {
      Press::Down => wl_keyboard::KeyState::Pressed,
      Press::Up => wl_keyboard::KeyState::Released,
    })
  }
}

trait Global: Resource + 'static {
  fn bound(&self, _: &mut State) -> std::result::Result<(), Never> {
    Ok(())
  }
}

impl Global for wl_compositor::WlCompositor {}

impl Global for wp_viewporter::WpViewporter {}

impl Global for zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1 {}

impl Global for zwp_pointer_constraints_v1::ZwpPointerConstraintsV1 {}

impl Global for wp_presentation::WpPresentation {
  fn bound(&self, _: &mut State) -> std::result::Result<(), Never> {
    self.clock_id(1);
    Ok(())
  }
}

impl Global for xdg_wm_base::XdgWmBase {}

impl Global for wl_shm::WlShm {
  fn bound(&self, _: &mut State) -> std::result::Result<(), Never> {
    self.format(wl_shm::Format::Argb8888);
    self.format(wl_shm::Format::Xrgb8888);
    Ok(())
  }
}

impl Global for wl_seat::WlSeat {
  fn bound(&self, state: &mut State) -> std::result::Result<(), Never> {
    state.seat = Some(self.clone());
    self.capabilities(
      wl_seat::Capability::Keyboard | wl_seat::Capability::Pointer | wl_seat::Capability::Touch,
    );
    Ok(())
  }
}

impl<R: Global> GlobalDispatch<R, ()> for State
where
  Self: Dispatch<R, ()>,
{
  fn bind(
    state: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    id: New<R>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let Ok(()) = data.init(id, ()).bound(state);
  }
}

#[doc = "Implement the Wayland request trait for one protocol object in the nested test host."]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "the fixture shares the Wayland Dispatch signature across its protocol objects and keeps their request handlers together"
  )
)]
macro_rules! requests {
  ($interface:ty, $data:ty, |$state:ident, $resource:ident, $request:ident, $user:ident, $init:ident| $body:block) => {
    impl Dispatch<$interface, $data> for State {
      fn request(
        $state: &mut Self,
        _: &Client,
        $resource: &$interface,
        $request: <$interface as Resource>::Request,
        $user: &$data,
        _: &DisplayHandle,
        $init: &mut DataInit<'_, Self>,
      ) $body
    }
  };
}

requests!(
  zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
  (),
  |state, _wire, request, _user, init| {
    match (request.opcode(), request) {
      (
        zwp_pointer_constraints_v1::REQ_LOCK_POINTER_OPCODE,
        zwp_pointer_constraints_v1::Request::LockPointer { id, .. },
      ) => {
        let locked = init.init(id, ());
        locked.locked();
        state.locked_pointer = Some(locked);
      }
      (
        zwp_pointer_constraints_v1::REQ_CONFINE_POINTER_OPCODE,
        zwp_pointer_constraints_v1::Request::ConfinePointer { id, .. },
      ) => {
        let confined = init.init(id, ());
        confined.confined();
        state.confined_pointer = Some(confined);
      }
      (_, _) => {}
    }
  }
);
requests!(
  zwp_locked_pointer_v1::ZwpLockedPointerV1,
  (),
  |state, wire, request, _user, _init| {
    use zwp_locked_pointer_v1::{REQ_DESTROY_OPCODE, Request};

    match (
      request.opcode(),
      request,
      Equality::from(state.locked_pointer.as_ref() == Some(wire)),
    ) {
      (REQ_DESTROY_OPCODE, Request::Destroy, Equality::Equal) => state.locked_pointer = None,
      (_, _, _) => {}
    }
  }
);
requests!(
  zwp_confined_pointer_v1::ZwpConfinedPointerV1,
  (),
  |state, wire, request, _user, _init| {
    use zwp_confined_pointer_v1::{REQ_DESTROY_OPCODE, Request};

    match (
      request.opcode(),
      request,
      Equality::from(state.confined_pointer.as_ref() == Some(wire)),
    ) {
      (REQ_DESTROY_OPCODE, Request::Destroy, Equality::Equal) => state.confined_pointer = None,
      (_, _, _) => {}
    }
  }
);
requests!(
  zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
  (),
  |state, _wire, request, _user, init| {
    use zwp_relative_pointer_manager_v1::{REQ_GET_RELATIVE_POINTER_OPCODE, Request};

    match (request.opcode(), request) {
      (REQ_GET_RELATIVE_POINTER_OPCODE, Request::GetRelativePointer { id, .. }) => {
        state.relative_pointer = Some(init.init(id, ()));
      }
      (_, _) => {}
    }
  }
);
requests!(
  zwp_relative_pointer_v1::ZwpRelativePointerV1,
  (),
  |_state, _wire, _request, _user, _init| {}
);
requests!(
  wl_compositor::WlCompositor,
  (),
  |_state, _wire, request, _user, init| {
    match (request.opcode(), request) {
      (
        wl_compositor::REQ_CREATE_SURFACE_OPCODE,
        wl_compositor::Request::CreateSurface { id },
      ) => {
        let _surface = init.init(id, ());
      }
      (wl_compositor::REQ_CREATE_REGION_OPCODE, wl_compositor::Request::CreateRegion { id }) => {
        let _region = init.init(id, ());
      }
      (_, _) => {}
    }
  }
);
requests!(
  wl_surface::WlSurface,
  (),
  |state, _wire, request, _user, init| {
    match (request.opcode(), request) {
      (wl_surface::REQ_COMMIT_OPCODE, wl_surface::Request::Commit) => {
        let Ok(()) = state.buffer_committed();

        for callback in state.frame_requests.drain(..) {
          match &mut state.delivery {
            FrameDelivery::Immediate => callback.done(1),
            FrameDelivery::Deferred(callbacks) => callbacks.push(callback),
          }
        }

        match state.presentation {
          Presentation::Automatic => {
            let Ok(()) = state.present();
          }
          Presentation::Deferred => {}
        }
      }
      (wl_surface::REQ_ATTACH_OPCODE, wl_surface::Request::Attach { buffer, .. }) => {
        state.attached = buffer
      }
      (
        wl_surface::REQ_DAMAGE_BUFFER_OPCODE,
        wl_surface::Request::DamageBuffer {
          x,
          y,
          width,
          height,
        },
      ) => {
        state.pending_damage.push(Rectangle {
          origin: Point { x, y },
          size: Size { width, height },
        });
      }
      (wl_surface::REQ_FRAME_OPCODE, wl_surface::Request::Frame { callback }) => {
        state.frame_requests.push(init.init(callback, ()));
      }
      (_, _) => {}
    }
  }
);
requests!(wl_shm::WlShm, (), |_state, _wire, request, _user, init| {
  match (request.opcode(), request) {
    (wl_shm::REQ_CREATE_POOL_OPCODE, wl_shm::Request::CreatePool { id, fd, .. }) => {
      let _pool = init.init(id, File::from(fd));
    }
    (_, _) => {}
  }
});
requests!(
  wl_shm_pool::WlShmPool,
  File,
  |_state, wire, request, file, init| {
    match (request.opcode(), request) {
      (
        wl_shm_pool::REQ_CREATE_BUFFER_OPCODE,
        wl_shm_pool::Request::CreateBuffer {
          id,
          offset,
          width,
          height,
          stride,
          ..
        },
      ) => match file.try_clone() {
        Ok(file) => {
          let _buffer = init.init(
            id,
            Buffer {
              file,
              offset,
              size: Size { width, height },
              stride,
            },
          );
        }
        Err(fault) => wire.post_error(0_u32, format!("host pixel buffer unavailable: {fault}")),
      },
      (_, _) => {}
    }
  }
);
requests!(
  wp_viewporter::WpViewporter,
  (),
  |_state, _wire, request, _user, init| {
    match (request.opcode(), request) {
      (
        wp_viewporter::REQ_GET_VIEWPORT_OPCODE,
        wp_viewporter::Request::GetViewport { id, .. },
      ) => {
        let _viewport = init.init(id, ());
      }
      (_, _) => {}
    }
  }
);
requests!(
  xdg_wm_base::XdgWmBase,
  (),
  |state, _wire, request, _user, init| {
    match (request.opcode(), request) {
      (
        xdg_wm_base::REQ_GET_XDG_SURFACE_OPCODE,
        xdg_wm_base::Request::GetXdgSurface { id, surface },
      ) => {
        state.surface = Some(surface);
        let _xdg_surface = init.init(id, ());
      }
      (_, _) => {}
    }
  }
);
requests!(
  xdg_surface::XdgSurface,
  (),
  |_state, wire, request, _user, init| {
    match (request.opcode(), request) {
      (xdg_surface::REQ_GET_TOPLEVEL_OPCODE, xdg_surface::Request::GetToplevel { id }) => {
        init.init(id, ()).configure(400, 240, Vec::new());
        wire.configure(1);
      }
      (_, _) => {}
    }
  }
);
requests!(wl_seat::WlSeat, (), |state, wire, request, _user, init| {
  match (request.opcode(), request) {
    (wl_seat::REQ_GET_KEYBOARD_OPCODE, wl_seat::Request::GetKeyboard { id }) => {
      let keyboard = init.init(id, ());

      match keymap() {
        Ok((file, size)) => keyboard.keymap(wl_keyboard::KeymapFormat::XkbV1, file.as_fd(), size),
        Err(fault) => wire.post_error(0_u32, format!("test keymap unavailable: {fault}")),
      }

      keyboard.repeat_info(19, 470);
      state.keyboard = Some(keyboard);
    }
    (wl_seat::REQ_GET_POINTER_OPCODE, wl_seat::Request::GetPointer { id }) => {
      state.pointer = Some(init.init(id, ()))
    }
    (wl_seat::REQ_GET_TOUCH_OPCODE, wl_seat::Request::GetTouch { id }) => {
      state.touch = Some(init.init(id, ()))
    }
    (_, _) => {}
  }
});

requests!(
  wl_touch::WlTouch,
  (),
  |state, wire, request, _user, _init| {
    match (request, Equality::from(state.touch.as_ref() == Some(wire))) {
      (wl_touch::Request::Release, Equality::Equal) => state.touch = None,
      _ => {}
    }
  }
);

fn keymap() -> Result<(File, u32)> {
  let descriptor = console_operating_system_descriptors::memory::anonymous("test-host-keymap")?;
  let file = File::from(descriptor);
  file.write_all_at(KEYMAP, 0)?;
  let size = u32::try_from(KEYMAP.len())?;
  Ok((file, size))
}

requests!(
  wp_presentation::WpPresentation,
  (),
  |state, _wire, request, _user, init| {
    match (request.opcode(), request) {
      (
        wp_presentation::REQ_FEEDBACK_OPCODE,
        wp_presentation::Request::Feedback { callback, .. },
      ) => {
        state.feedback.push(init.init(callback, ()));
      }
      (_, _) => {}
    }
  }
);
requests!(
  wp_presentation_feedback::WpPresentationFeedback,
  (),
  |_state, _wire, _request, _user, _init| {}
);

requests!(
  wl_buffer::WlBuffer,
  Buffer,
  |_state, _wire, _request, _user, _init| {}
);

struct Buffer {
  file: File,
  offset: i32,
  size: Size<i32>,
  stride: i32,
}

impl Buffer {
  fn pixel(&self, point: Point<u32>) -> io::Result<[u8; 4]> {
    let width = u32::try_from(self.size.width).map_err(io::Error::other)?;
    let height = u32::try_from(self.size.height).map_err(io::Error::other)?;

    match (point.x.cmp(&width), point.y.cmp(&height)) {
      (Ordering::Less, Ordering::Less) => {}
      (Ordering::Equal | Ordering::Greater, _)
      | (Ordering::Less, Ordering::Equal | Ordering::Greater) => {
        return Err(io::Error::other("host sample is outside the buffer"));
      }
    }

    self.pixel_with_width(point, width)
  }

  fn pixel_with_width(&self, point: Point<u32>, width: u32) -> io::Result<[u8; 4]> {
    let stride = u64::try_from(self.stride).map_err(io::Error::other)?;
    let start = u64::try_from(self.offset).map_err(io::Error::other)?;

    match stride.cmp(&u64::from(width).within_limits_multiply(4)) {
      Ordering::Less => {
        return Err(io::Error::other(
          "host buffer stride is shorter than its row",
        ));
      }
      Ordering::Equal | Ordering::Greater => {}
    }

    let offset = start
      .within_limits_add(u64::from(point.y).within_limits_multiply(stride))
      .within_limits_add(u64::from(point.x).within_limits_multiply(4));
    let mut pixel = [0; 4];
    self.file.read_exact_at(&mut pixel, offset)?;

    Ok(pixel)
  }
}

requests!(
  wl_callback::WlCallback,
  (),
  |_state, _wire, _request, _user, _init| {}
);
requests!(
  wl_keyboard::WlKeyboard,
  (),
  |_state, _wire, _request, _user, _init| {}
);
requests!(
  wl_pointer::WlPointer,
  (),
  |_state, _wire, _request, _user, _init| {}
);
requests!(
  wl_region::WlRegion,
  (),
  |_state, _wire, _request, _user, _init| {}
);
requests!(
  wp_viewport::WpViewport,
  (),
  |_state, _wire, _request, _user, _init| {}
);
requests!(
  xdg_toplevel::XdgToplevel,
  (),
  |_state, _wire, _request, _user, _init| {}
);
