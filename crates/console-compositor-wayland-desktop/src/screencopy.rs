//! Shared-memory output captures used by screenshot and screen-sharing clients.

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_iteration::reject::*;
mod frame;

use crate::desktop::Desktop;
use crate::desktop::output::OutputBinding;
use crate::desktop::session_lock::LockStatus;
use crate::presentation::{Cursor, capture_source, paint_region};
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_compositor_core::output::{OutputGeometry, OutputId};
use console_compositor_wayland_buffers::{Buffer, MAX_SIDE, PIXEL_BYTES, frame_pixels};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index};
use console_core_screen_orientation::Transform;
use console_core_state_machine::{SingleEffectMachine, SingleTransition};
use console_core_time::Duration;
use console_operating_system::wayland::protocols_wlr::screencopy::v1::server::{
  zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1,
};
use console_operating_system::wayland::server::backend::{ClientId, ObjectId};
use console_operating_system::wayland::server::protocol::{wl_buffer, wl_shm};
use console_operating_system::wayland::server::{
  Client, DataInit, DisplayHandle, GlobalDispatch, New, Resource,
};
use std::collections::HashMap;
use std::io;
use std::sync::Mutex;
use zwlr_screencopy_frame_v1::{Error, Flags, ZwlrScreencopyFrameV1};
use zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;

use frame::{
  AdmissionFault, CopyFault, Effect, Frame, Notice, OutputFault, Presentation, Request, State,
  Work,
};

const MAX_PENDING: u64 = 16;

#[derive(Default)]
pub struct Captures {
  frames: HashMap<ObjectId, State>,
  pending: Vec<Capture>,
  revisions: HashMap<OutputId, Revisions>,
}

#[derive(Clone, Copy)]
pub enum Damage {
  Scene,
  Cursor,
}

#[derive(Clone, Copy, Default)]
struct Revisions {
  scene: u64,
  with_cursor: u64,
}

impl Revisions {
  fn changed(&mut self, damage: Damage) -> Result<(), Never> {
    self.with_cursor = self.with_cursor.wrapping_add(1);

    match damage {
      Damage::Scene => self.scene = self.scene.wrapping_add(1),
      Damage::Cursor => {}
    }

    Ok(())
  }

  fn revision(self, cursor: Cursor) -> Result<u64, Never> {
    Ok(match cursor {
      Cursor::Hidden => self.scene,
      Cursor::Visible => self.with_cursor,
    })
  }
}

type Manager = Mutex<HashMap<(OutputId, Cursor), (OutputBinding, u64)>>;

pub struct Configuration {
  manager: ZwlrScreencopyManagerV1,
  output: OutputBinding,
  bounds: Rectangle<u32>,
  geometry: OutputGeometry,
  transform: Transform,
  cursor: Cursor,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Timing {
  NextFrame,
  Damaged,
}

struct Capture {
  wire: ZwlrScreencopyFrameV1,
  buffer: wl_buffer::WlBuffer,
  spec: Configuration,
  timing: Timing,
}

impl Captures {
  pub fn retire(&mut self, output: OutputId) -> Result<(), Never> {
    for capture in self
      .pending
      .extract_if(.., |capture| capture.spec.output.id == output)
    {
      let Ok(()) = capture.finished(&mut self.frames, Err(CopyFault::OutputUnavailable));
    }

    let _revision = self.revisions.remove(&output);

    Ok(())
  }

  pub fn revision(&self, output: OutputId, cursor: Cursor) -> Result<u64, Never> {
    revision(&self.revisions, output, cursor)
  }

  pub fn changed(&mut self, output: OutputId, damage: Damage) -> Result<(), Never> {
    self.revisions.entry(output).or_default().changed(damage)
  }

  pub fn fulfill(
    &mut self,
    desktop: &mut Desktop,
    now: Duration,
  ) -> core::result::Result<(), console_core_never::Never> {
    match self.pending.as_slice() {
      [] => return Ok(()),
      [_, ..] => {
        let Ok(()) = desktop.resolve_buffers();
      }
    }

    let frames = &mut self.frames;
    let revisions = &self.revisions;
    let Ok(lock) = desktop.lock_status();

    for capture in self.pending.extract_if(.., |capture| {
      let Ok(current) = revision(revisions, capture.spec.output.id, capture.spec.cursor);
      let Ok(previous) = capture.spec.last_capture();

      match (lock, capture.timing, previous == Some(current)) {
        (LockStatus::Unlocked, Timing::Damaged, true) => match capture.spec.check_output(desktop)
        {
          Ok(()) => !capture.buffer.is_alive(),
          Err(OutputFault::NotFound | OutputFault::GeometryChanged) => true,
        },
        _ => true,
      }
    }) {
      match lock {
        LockStatus::Locked => {
          let Ok(()) = capture.finished(frames, Err(CopyFault::OutputUnavailable));
          continue;
        }
        LockStatus::Unlocked => {}
      }

      match capture.copy(desktop) {
        Ok(()) => {}
        Err(fault) => {
          let Ok(()) = Self::fulfill_for_fault(&fault);

          let Ok(()) = capture.finished(frames, Err(fault));
          continue;
        }
      }

      let Ok(copied) = revision(revisions, capture.spec.output.id, capture.spec.cursor);
      let Ok(()) = capture.spec.record_capture(copied);
      let Ok(damage) = Self::fulfill_for_capture(&capture);
      let Ok(()) = capture.finished(frames, Ok(Presentation { time: now, damage }));
    }

    Ok(())
  }

  fn fulfill_for_fault(fault: &CopyFault) -> Result<(), Never> {
    match fault {
      CopyFault::OutputUnavailable => {}
      CopyFault::Output(output) => {
        console_core_logging::debug!("could not copy the compositor output: {output:?}");
      }
      CopyFault::CopyFailed(error) => {
        console_core_logging::debug!("could not copy the compositor output: {error}");
      }
    }

    Ok(())
  }

  fn fulfill_for_capture(capture: &Capture) -> Result<Option<Size<u32>>, Never> {
    Ok(match capture.timing {
      Timing::Damaged => Some(capture.spec.bounds.size),
      Timing::NextFrame => None,
    })
  }

  fn forget(&mut self, id: &ObjectId) -> core::result::Result<(), console_core_never::Never> {
    let _frame = self.frames.remove(id);
    self.pending.retain(|capture| capture.wire.id() != *id);

    Ok(())
  }
}

fn revision(
  revisions: &HashMap<OutputId, Revisions>,
  output: OutputId,
  cursor: Cursor,
) -> Result<u64, Never> {
  match revisions.get(&output) {
    Some(known) => known.revision(cursor),
    None => Revisions::default().revision(cursor),
  }
}

impl Capture {
  fn finished(
    self,
    frames: &mut HashMap<ObjectId, State>,
    result: Result<Presentation, CopyFault>,
  ) -> Result<(), Never> {
    let Ok(effect) = advance(frames, &self.wire, Request::Presented(result));
    notify(&self.wire, effect)
  }

  fn copy(&self, desktop: &Desktop) -> Result<(), CopyFault> {
    let ready = self.spec.check_output(desktop).map_err(CopyFault::Output);
    ready?;

    copy_output(
      desktop,
      self.spec.output,
      &self.buffer,
      self.spec.bounds,
      self.spec.cursor,
    )
    .map_err(CopyFault::CopyFailed)
  }
}

fn advance(
  frames: &mut HashMap<ObjectId, State>,
  wire: &ZwlrScreencopyFrameV1,
  request: Request,
) -> Result<Option<Effect>, Never> {
  let phase = match frames.get_mut(&wire.id()) {
    Some(phase) => phase,
    None => {
      wire.failed();
      return Ok(None);
    }
  };
  let previous = core::mem::take(phase);
  let Ok(SingleTransition { state, effect }) = Frame::handle(previous, request);
  *phase = state;

  Ok(effect)
}

fn notify(wire: &ZwlrScreencopyFrameV1, effect: Option<Effect>) -> Result<(), Never> {
  match effect {
    Some(Effect::Notify(Notice::Ready(presentation))) => {
      wire.flags(Flags::empty());

      let Ok(seconds) = notify_seconds(wire, &presentation);
      let Ok(high) = fitted::<u64, u32>(seconds.wrapping_shr(u32::BITS));
      let Ok(low) = fitted::<u64, u32>(seconds & u64::from(u32::MAX));
      wire.ready(high, low, presentation.time.subsec_nanos());
    }
    Some(Effect::Notify(Notice::Failed)) => wire.failed(),
    Some(Effect::Notify(Notice::AlreadyUsed)) => {
      wire.post_error(Error::AlreadyUsed, "capture already used");
    }
    Some(Effect::Notify(Notice::InvalidBuffer)) => {
      wire.post_error(
        Error::InvalidBuffer,
        "capture needs the offered XRGB8888 buffer",
      );
    }
    None => {}
    Some(Effect::Queue(_)) => wire.failed(),
  }

  Ok(())
}

fn notify_seconds(
  wire: &ZwlrScreencopyFrameV1,
  presentation: &Presentation,
) -> Result<u64, Never> {
  match presentation.damage {
    Some(size) => wire.damage(0, 0, size.width, size.height),
    None => {}
  }

  Ok(presentation.time.as_secs())
}

pub fn copy_output(
  desktop: &Desktop,
  output: OutputBinding,
  resource: &wl_buffer::WlBuffer,
  bounds: Rectangle<u32>,
  cursor: Cursor,
) -> io::Result<()> {
  let Ok(display) = desktop.bound_display(output);
  let available = display.ok_or_else(|| io::Error::other("capture output disappeared"));
  let bound = available?;
  let pixels = bound.geometry.pixels;
  let Ok(end) = bounds.end();
  let within_output = [(end.x, pixels.width), (end.y, pixels.height)]
    .into_iter()
    .all(|(lower, upper)| lower <= upper)
    .then_some(());
  let checked =
    within_output.ok_or_else(|| io::Error::other("capture exceeds the output bounds"));
  checked?;

  let pitch = bounds.size.width.within_limits_multiply(PIXEL_BYTES);
  let available_buffer = resource
    .data::<Buffer>()
    .reject(|_| !resource.is_alive())
    .ok_or_else(|| io::Error::other("capture buffer disappeared"));
  let backing = available_buffer?;

  match Equality::from(bounds.size == pixels) {
    Equality::Equal => {
      let Ok(source) = capture_source(desktop, bound, cursor);

      let supported = source.reject(|frame| match Equality::from(frame.size == pixels) {
        Equality::Equal => false,
        Equality::Unequal => match backing.check_packed_capture(pixels) {
          Ok(()) => false,
          Err(_requires_compositing) => true,
        },
      });

      match supported {
        Some(frame) => match Equality::from(frame.size == pixels) {
          Equality::Equal => return backing.write_opaque_frame(frame),
          Equality::Unequal => return backing.write_scaled_frame(frame),
        },
        None => {}
      }
    }
    Equality::Unequal => {}
  }

  let allocation = frame_pixels(bounds.size);
  let mut scene = allocation?;
  let Ok(()) = paint_region(desktop, bound, &mut scene, bounds, cursor);
  backing.write_capture(&scene, pitch, Point::default())
}

impl Configuration {
  fn last_capture(&self) -> Result<Option<u64>, Never> {
    Ok(match self.manager.data::<Manager>() {
      Some(manager) => match manager.try_lock() {
        Ok(history) => history
          .get(&(self.output.id, self.cursor))
          .reject(|(binding, _)| *binding != self.output)
          .map(|(_, revision)| *revision),
        Err(_unavailable_history) => None,
      },
      None => None,
    })
  }

  fn record_capture(&self, revision: u64) -> Result<(), Never> {
    match self.manager.data::<Manager>() {
      Some(manager) => match manager.try_lock() {
        Ok(mut history) => {
          let _previous = history.insert((self.output.id, self.cursor), (self.output, revision));
        }
        Err(fault) => {
          console_core_logging::debug!("could not record the last capture revision: {fault}")
        }
      },
      None => {}
    }

    Ok(())
  }

  fn check_output(&self, desktop: &Desktop) -> Result<(), OutputFault> {
    let Ok(output) = desktop.bound_display(self.output);

    match output {
      Some(display) => match Equality::from(
        (&self.geometry, &self.transform) == (&display.geometry, &display.transform),
      ) {
        Equality::Equal => Ok(()),
        Equality::Unequal => Err(OutputFault::GeometryChanged),
      },
      None => Err(OutputFault::NotFound),
    }
  }

  #[must_use]
  fn clip(
    output: OutputGeometry,
    region: Option<Rectangle<i32>>,
  ) -> core::result::Result<Option<Rectangle<u32>>, console_core_never::Never> {
    match (output.pixels.width, output.pixels.height) {
      (..=MAX_SIDE, ..=MAX_SIDE) => {}
      (_, _) => return Ok(None),
    }

    match region {
      Some(logical) => output.pixel_region(logical),
      None => Ok(Some(Rectangle {
        origin: Point::default(),
        size: output.pixels,
      })),
    }
  }
}

pub fn register(display: &DisplayHandle) -> core::result::Result<(), console_core_never::Never> {
  {
    let _global = display.create_global::<Desktop, ZwlrScreencopyManagerV1, ()>(3, ());
  };

  Ok(())
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, ()> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<ZwlrScreencopyManagerV1>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let _bound = data.init(resource, Manager::default());
  }
}

impl HandleRequest<ZwlrScreencopyManagerV1, Manager> for Desktop {
  fn request(
    state: &mut Self,
    manager: &ZwlrScreencopyManagerV1,
    request: zwlr_screencopy_manager_v1::Request,
    _: &Manager,
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwlr_screencopy_manager_v1::{
      REQ_CAPTURE_OUTPUT_REGION_SINCE, REQ_CAPTURE_OUTPUT_SINCE, REQ_DESTROY_SINCE, Request,
    };

    let opcode = request.opcode();
    let (frame, cursor, output, region) = match (manager.version(), request) {
      (
        REQ_CAPTURE_OUTPUT_SINCE..,
        Request::CaptureOutput {
          frame,
          overlay_cursor,
          output,
        },
      ) => (frame, overlay_cursor, output, None),
      (
        REQ_CAPTURE_OUTPUT_REGION_SINCE..,
        Request::CaptureOutputRegion {
          frame,
          overlay_cursor,
          output,
          x,
          y,
          width,
          height,
        },
      ) => (
        frame,
        overlay_cursor,
        output,
        Some(Rectangle {
          origin: Point { x, y },
          size: Size { width, height },
        }),
      ),
      (REQ_DESTROY_SINCE.., Request::Destroy) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
        return Ok(());
      }
    };
    let Ok(binding) = state.output_binding(&output);
    let clip = binding.and_then(|binding_2| {
      let Ok(display) = state.bound_display(binding_2);
      let display_2 = display?;
      let Ok(bounds) = Configuration::clip(display_2.geometry, region);
      bounds.map(|area| (binding_2, display_2, area))
    });

    match clip.reject(|_| !matches!(state.lock_status(), Ok(LockStatus::Unlocked))) {
      Some((output_2, display, bounds)) => {
        let Ok(cursor_2) = Self::request_for_bounds(cursor);
        let offered = State::Offered(Configuration {
          manager: manager.clone(),
          output: output_2,
          bounds,
          geometry: display.geometry,
          transform: display.transform,
          cursor: cursor_2,
        });
        let wire = data.init(frame, ());
        let _previous = state.captures.frames.insert(wire.id(), offered);
        let size = bounds.size;
        wire.buffer(
          wl_shm::Format::Xrgb8888,
          size.width,
          size.height,
          size.width.within_limits_multiply(PIXEL_BYTES),
        );

        let Ok(()) = Self::request_on_bounds(&wire);
      }
      None => {
        let wire = data.init(frame, ());
        let _previous = state.captures.frames.insert(wire.id(), State::Failed);
        wire.failed();
      }
    }

    Ok(())
  }
}

impl Desktop {
  fn request_for_bounds(cursor: i32) -> Result<Cursor, Never> {
    Ok(match cursor {
      0 => Cursor::Hidden,
      _ => Cursor::Visible,
    })
  }

  fn request_on_bounds(wire: &ZwlrScreencopyFrameV1) -> Result<(), Never> {
    match wire.version() {
      zwlr_screencopy_frame_v1::EVT_BUFFER_DONE_SINCE.. => wire.buffer_done(),
      _ => {}
    }

    Ok(())
  }
}

impl HandleRequest<ZwlrScreencopyFrameV1, ()> for Desktop {
  fn request(
    state: &mut Self,
    wire: &ZwlrScreencopyFrameV1,
    request: zwlr_screencopy_frame_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwlr_screencopy_frame_v1::{
      REQ_COPY_SINCE, REQ_COPY_WITH_DAMAGE_SINCE, REQ_DESTROY_SINCE,
    };

    let opcode = request.opcode();
    let (buffer, timing) = match (wire.version(), request) {
      (REQ_COPY_SINCE.., zwlr_screencopy_frame_v1::Request::Copy { buffer }) => {
        (buffer, Timing::NextFrame)
      }
      (
        REQ_COPY_WITH_DAMAGE_SINCE..,
        zwlr_screencopy_frame_v1::Request::CopyWithDamage { buffer },
      ) => (buffer, Timing::Damaged),
      (REQ_DESTROY_SINCE.., zwlr_screencopy_frame_v1::Request::Destroy) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
        return Ok(());
      }
    };

    let Ok(effect) = advance(
      &mut state.captures.frames,
      wire,
      Request::Copy { buffer, timing },
    );

    match effect {
      Some(Effect::Queue(work)) => {
        let queued = queue(state, wire, work);
        let Ok(next) = advance(&mut state.captures.frames, wire, Request::Admitted(queued));
        let Ok(()) = notify(wire, next);
      }
      notice @ (Some(Effect::Notify(_)) | None) => {
        let Ok(()) = notify(wire, notice);
      }
    }

    Ok(())
  }

  fn destroyed(
    state: &mut Self,
    _: ClientId,
    wire: &ZwlrScreencopyFrameV1,
    _: &(),
  ) -> Result<(), Never> {
    let Ok(()) = state.captures.forget(&wire.id());

    Ok(())
  }
}

fn queue(
  desktop: &mut Desktop,
  wire: &ZwlrScreencopyFrameV1,
  work: Work,
) -> Result<(), AdmissionFault> {
  let Work {
    buffer,
    spec,
    timing,
  } = work;

  match buffer
    .data::<Buffer>()
    .map(|backing| backing.check_packed_capture(spec.bounds.size))
  {
    Some(Ok(())) => {}
    Some(Err(_constraints)) => return Err(AdmissionFault::InvalidBuffer),
    None => return Err(AdmissionFault::InvalidBuffer),
  }

  let output = queue_check_output(desktop, &spec)?;
  output?;
  desktop.captures.pending.push(Capture {
    wire: wire.clone(),
    buffer,
    spec,
    timing,
  });
  Ok(())
}

fn queue_check_output(
  desktop: &mut Desktop,
  spec: &Configuration,
) -> Result<Result<(), AdmissionFault>, AdmissionFault> {
  let Ok(count) = fixed_index(desktop.captures.pending.len());

  match (desktop.lock_status(), count) {
    (Ok(LockStatus::Unlocked), ..MAX_PENDING) => {}
    (Ok(LockStatus::Locked), _) | (_, MAX_PENDING..) => return Err(AdmissionFault::Unavailable),
  }

  Ok(
    spec
      .check_output(desktop)
      .map_err(|_output| AdmissionFault::Unavailable),
  )
}
