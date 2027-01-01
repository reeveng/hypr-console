//! Shared-memory display and window sessions for ext-image-copy-capture clients.

use crate::desktop::Desktop;
use crate::desktop::foreign_toplevels::{self, Mapping};
use crate::desktop::output::OutputBinding;
use crate::desktop::session_lock::LockStatus;
use crate::presentation::{Cursor, FrameLayout, paint_toplevel};
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use crate::screencopy::copy_output;
use console_compositor_core::output::OutputId;
use console_compositor_wayland_buffers::{Buffer, MAX_SIDE, PIXEL_BYTES, frame_pixels};
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_computer_concepts::Equality;
use console_core_effect_hosted::portable::run_shared;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_core_time::{Duration, MonotonicClock, monotonic_time};
use console_operating_system::wayland::protocols::ext::image_capture_source::v1::server::{
  ext_foreign_toplevel_image_capture_source_manager_v1, ext_image_capture_source_v1,
  ext_output_image_capture_source_manager_v1,
};
use console_operating_system::wayland::protocols::ext::image_copy_capture::v1::server::{
  ext_image_copy_capture_cursor_session_v1, ext_image_copy_capture_frame_v1,
  ext_image_copy_capture_manager_v1, ext_image_copy_capture_session_v1,
};
use console_operating_system::wayland::server::backend::{ClientId, ObjectId};
use console_operating_system::wayland::server::protocol::{wl_buffer, wl_shm};
use console_operating_system::wayland::server::{DisplayHandle, Resource, WEnum};
use ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1;
use ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use ext_image_copy_capture_cursor_session_v1::ExtImageCopyCaptureCursorSessionV1;
use ext_image_copy_capture_frame_v1::{ExtImageCopyCaptureFrameV1, FailureReason};
use ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options};
use ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1;
use ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1;
use std::{cmp::Ordering, io};

mod frame;
use frame::{ClientRequest, CopyOutcome, Frame};

const MAX_SESSIONS: u64 = 16;

#[derive(Default)]
pub struct Sessions(Vec<Session>);

struct Session {
  wire: ExtImageCopyCaptureSessionV1,
  source: Source,
  cursor: Cursor,
  size: Size<u32>,
  frame: Option<Frame>,
  delivered: Option<Revision>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
  Output(OutputBinding),
  Toplevel(Mapping),
}

enum Target<'desktop> {
  Output {
    binding: OutputBinding,
    size: Size<u32>,
    revision: u64,
    cursor: Cursor,
  },
  Toplevel(foreign_toplevels::Capture<'desktop>),
}

#[derive(PartialEq)]
enum Revision {
  Output(u64),
  Toplevel(foreign_toplevels::Revision),
}

impl Sessions {
  pub fn fulfill(
    &mut self,
    desktop: &mut Desktop,
    clock: &impl MonotonicClock<Instant = Duration>,
  ) -> Result<(), Never> {
    let Ok(status) = desktop.lock_status();

    match status {
      LockStatus::Unlocked => {}
      LockStatus::Locked => return self.stop(),
    }

    let Ok(()) = self.fulfill_desktop(desktop);

    self.0.retain_mut(|session| {
      let is_alive_equality = match Equality::from(session.wire.is_alive()) {
        Equality::Equal => Equality::Equal,
        Equality::Unequal => Equality::from(session.frame.is_some()),
      };

      match is_alive_equality {
        Equality::Equal => {}
        Equality::Unequal => return false,
      }

      let Ok(available) = session.source.target(desktop, session.cursor);
      let target = match available {
        Some(target) => target,
        None => {
          let Ok(()) = session.stop();

          return false;
        }
      };
      let Ok(()) = session.fulfill(desktop, target, clock);
      true
    });

    Ok(())
  }

  fn fulfill_desktop(&mut self, desktop: &mut Desktop) -> Result<(), Never> {
    match Equality::from(self.0.iter().any(|session| session.frame.is_some())) {
      Equality::Equal => {
        let Ok(()) = desktop.resolve_buffers();
      }
      Equality::Unequal => {}
    }

    Ok(())
  }

  fn stop(&mut self) -> Result<(), Never> {
    for mut session in self.0.drain(..) {
      let Ok(()) = session.stop();
    }

    Ok(())
  }

  pub fn retire(&mut self, output: OutputId) -> Result<(), Never> {
    for mut session in self.0.extract_if(
      ..,
      |session| matches!(session.source, Source::Output(binding) if binding.id == output),
    ) {
      let Ok(()) = session.stop();
    }

    Ok(())
  }

  pub fn retire_window(&mut self, mapping: Mapping) -> Result<(), Never> {
    for mut session in self
      .0
      .extract_if(.., |session| session.source == Source::Toplevel(mapping))
    {
      let Ok(()) = session.stop();
    }

    Ok(())
  }

  fn open(
    &mut self,
    wire: ExtImageCopyCaptureSessionV1,
    source: Source,
    size: Size<u32>,
    cursor: Cursor,
  ) -> core::result::Result<(), console_core_never::Never> {
    let session = Session {
      wire,
      source,
      cursor,
      size,
      frame: None,
      delivered: None,
    };
    let Ok(()) = session.announce_constraints();
    self.0.push(session);

    Ok(())
  }

  fn frame(
    &mut self,
    session: &ObjectId,
  ) -> core::result::Result<Option<(&mut Frame, Size<u32>)>, console_core_never::Never> {
    let owner = match self.0.iter_mut().find(|entry| entry.wire.id() == *session) {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some((
      (match owner.frame.as_mut() {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }),
      owner.size,
    )))
  }
}

impl Session {
  fn announce_constraints(&self) -> Result<(), Never> {
    self.wire.buffer_size(self.size.width, self.size.height);
    self.wire.shm_format(wl_shm::Format::Xrgb8888);
    self.wire.done();

    Ok(())
  }

  fn fulfill(
    &mut self,
    desktop: &Desktop,
    target: Target<'_>,
    clock: &impl MonotonicClock<Instant = Duration>,
  ) -> Result<(), Never> {
    let Ok(size) = self.fulfill_size(&target);

    let active = match &mut self.frame {
      Some(frame) => frame,
      None => return Ok(()),
    };
    let Ok(copy) = active.request(frame::Request::Present);
    let resource = match copy {
      Some(resource) => resource,
      None => return Ok(()),
    };
    let Ok(revision) = target.revision();
    let available = resource.data::<Buffer>().reject(|_| !resource.is_alive());
    let outcome = match available {
      Some(buffer) => match (
        buffer.check_capture(size),
        Equality::from(self.delivered.as_ref() == Some(&revision)),
      ) {
        (Err(_constraint), _) => CopyOutcome::Failed(FailureReason::BufferConstraints),
        (Ok(()), Equality::Equal) => CopyOutcome::AwaitingRevision(resource),
        (Ok(()), Equality::Unequal) => match target.copy(desktop, &resource, buffer) {
          Ok(()) => {
            let Ok(when) = run_shared(monotonic_time(), clock);
            self.delivered = Some(revision);

            CopyOutcome::Ready { when, size }
          }
          Err(fault) => {
            console_core_logging::debug!("compositor: could not write an image capture: {fault}");

            CopyOutcome::Failed(FailureReason::Unknown)
          }
        },
      },
      None => CopyOutcome::Failed(FailureReason::Unknown),
    };
    let Ok(_copy) = active.request(frame::Request::Copied(outcome));

    Ok(())
  }

  fn fulfill_size(&mut self, target: &Target<'_>) -> Result<Size<u32>, Never> {
    let Ok(size) = target.size();

    match Equality::from(size == self.size) {
      Equality::Equal => {}
      Equality::Unequal => {
        self.size = size;
        self.delivered = None;
        let Ok(()) = self.announce_constraints();
      }
    }

    Ok(size)
  }

  fn stop(&mut self) -> Result<(), Never> {
    match self.frame.take() {
      Some(mut frame) => {
        let Ok(_copy) = frame.request(frame::Request::Retire);
      }
      None => {}
    }

    self.wire.stopped();

    Ok(())
  }
}

impl Source {
  fn target(self, desktop: &Desktop, cursor: Cursor) -> Result<Option<Target<'_>>, Never> {
    match self {
      Self::Output(binding) => {
        let Ok(display) = desktop.bound_display(binding);
        let Ok(revision) = desktop.captures.revision(binding.id, cursor);
        Ok(display.map(|physical| Target::Output {
          binding,
          size: physical.geometry.pixels,
          revision,
          cursor,
        }))
      }
      Self::Toplevel(mapping) => {
        let Ok(capture) = desktop.window_capture(mapping, cursor);
        Ok(capture.map(Target::Toplevel))
      }
    }
  }
}

impl Target<'_> {
  fn size(&self) -> Result<Size<u32>, Never> {
    Ok(match self {
      Self::Output { size, .. } => *size,
      Self::Toplevel(capture) => capture.pixels,
    })
  }

  fn revision(&self) -> Result<Revision, Never> {
    Ok(match self {
      Self::Output { revision, .. } => Revision::Output(*revision),
      Self::Toplevel(capture) => {
        let Ok(revision) = capture.revision();
        Revision::Toplevel(revision)
      }
    })
  }

  fn copy(
    &self,
    desktop: &Desktop,
    wire: &wl_buffer::WlBuffer,
    buffer: &Buffer,
  ) -> io::Result<()> {
    match self {
      Self::Output {
        binding,
        size,
        cursor,
        ..
      } => {
        let bounds = Rectangle {
          origin: Point::default(),
          size: *size,
        };
        copy_output(desktop, *binding, wire, bounds, *cursor)
      }
      Self::Toplevel(capture) => {
        let extent = capture.pixels;
        let pitch = extent.width.within_limits_multiply(PIXEL_BYTES);
        let mut pixels = frame_pixels(extent)?;
        let Ok(()) = paint_toplevel(capture, &mut pixels, FrameLayout { extent, pitch });
        buffer.write_capture(&pixels, pitch, Point::default())
      }
    }
  }
}

pub fn register(display: &DisplayHandle) -> core::result::Result<(), console_core_never::Never> {
  {
    let _source =
      display.create_global::<Desktop, ExtOutputImageCaptureSourceManagerV1, ()>(1, ());
    let _toplevel =
      display.create_global::<Desktop, ExtForeignToplevelImageCaptureSourceManagerV1, ()>(1, ());
    let _capture = display.create_global::<Desktop, ExtImageCopyCaptureManagerV1, ()>(1, ());
  };

  Ok(())
}

impl crate::protocol::SimpleGlobal for ExtOutputImageCaptureSourceManagerV1 {}

impl HandleRequest<ExtOutputImageCaptureSourceManagerV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    manager: &ExtOutputImageCaptureSourceManagerV1,
    request: ext_output_image_capture_source_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use ext_output_image_capture_source_manager_v1::{
      REQ_CREATE_SOURCE_SINCE, REQ_DESTROY_SINCE, Request,
    };

    let opcode = request.opcode();

    match (manager.version(), request) {
      (REQ_CREATE_SOURCE_SINCE.., Request::CreateSource { source, output }) => {
        let Ok(binding) = desktop.output_binding(&output);
        let _source = data.init(source, binding.map(Source::Output));
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
      }
    }

    Ok(())
  }
}

impl crate::protocol::SimpleGlobal for ExtForeignToplevelImageCaptureSourceManagerV1 {}

impl HandleRequest<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for Desktop {
  fn request(
    _: &mut Self,
    manager: &ExtForeignToplevelImageCaptureSourceManagerV1,
    request: ext_foreign_toplevel_image_capture_source_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use ext_foreign_toplevel_image_capture_source_manager_v1::{
      REQ_CREATE_SOURCE_SINCE, REQ_DESTROY_SINCE, Request,
    };

    let opcode = request.opcode();

    match (manager.version(), request) {
      (
        REQ_CREATE_SOURCE_SINCE..,
        Request::CreateSource {
          source,
          toplevel_handle,
        },
      ) => {
        let mapping = toplevel_handle.data::<Mapping>().copied();
        let _source = data.init(source, mapping.map(Source::Toplevel));
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(manager, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<ExtImageCaptureSourceV1, Option<Source>> for Desktop {
  fn request(
    _: &mut Self,
    _: &ExtImageCaptureSourceV1,
    _: ext_image_capture_source_v1::Request,
    _: &Option<Source>,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }
}

impl crate::protocol::SimpleGlobal for ExtImageCopyCaptureManagerV1 {}

impl Desktop {
  fn open_image_session(
    &mut self,
    wire: ExtImageCopyCaptureSessionV1,
    requested: ExtImageCaptureSourceV1,
    options: Options,
  ) -> Result<(), Never> {
    let Ok(lock) = self.lock_status();
    let Ok(count) = fixed_index(self.image_sessions.0.len());

    match (lock, count.cmp(&MAX_SESSIONS)) {
      (LockStatus::Unlocked, Ordering::Less) => {}
      (LockStatus::Locked, _) | (LockStatus::Unlocked, Ordering::Equal | Ordering::Greater) => {
        wire.stopped();

        return Ok(());
      }
    }

    let Ok(cursor) = Self::open_cursor(options);
    let source = requested.data::<Option<Source>>().copied().flatten();
    let supported = source.and_then(|candidate| {
      let Ok(available) = candidate.target(self, cursor);
      let extent = available.map(|target| {
        let Ok(size) = target.size();

        size
      });

      extent
        .reject(|size| !matches!((size.width, size.height), (..=MAX_SIDE, ..=MAX_SIDE)))
        .map(|size| (candidate, size))
    });

    match supported {
      Some((candidate, size)) => self.image_sessions.open(wire, candidate, size, cursor),
      None => {
        wire.stopped();

        Ok(())
      }
    }
  }

  fn open_cursor(options: Options) -> Result<Cursor, Never> {
    Ok(
      match Equality::from(options.contains(Options::PaintCursors)) {
        Equality::Equal => Cursor::Visible,
        Equality::Unequal => Cursor::Hidden,
      },
    )
  }
}

impl HandleRequest<ExtImageCopyCaptureManagerV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &ExtImageCopyCaptureManagerV1,
    request: ext_image_copy_capture_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use ext_image_copy_capture_manager_v1::{
      REQ_CREATE_POINTER_CURSOR_SESSION_SINCE, REQ_CREATE_SESSION_SINCE, REQ_DESTROY_SINCE,
      Request,
    };

    let opcode = request.opcode();

    match (wire.version(), request) {
      (
        REQ_CREATE_SESSION_SINCE..,
        Request::CreateSession {
          session,
          source,
          options: WEnum::Value(options),
        },
      ) => {
        let response = data.init(session, ());
        let Ok(()) = desktop.open_image_session(response, source, options);
      }
      (
        REQ_CREATE_SESSION_SINCE..,
        Request::CreateSession {
          options: WEnum::Unknown(_),
          ..
        },
      ) => wire.post_error(
        ext_image_copy_capture_manager_v1::Error::InvalidOption,
        "unsupported image capture option",
      ),
      (
        REQ_CREATE_POINTER_CURSOR_SESSION_SINCE..,
        Request::CreatePointerCursorSession {
          session,
          source: _,
          pointer: _,
        },
      ) => {
        let _cursor = data.init(session, CursorSession::default());
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<ExtImageCopyCaptureSessionV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &ExtImageCopyCaptureSessionV1,
    request: ext_image_copy_capture_session_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use ext_image_copy_capture_session_v1::{REQ_CREATE_FRAME_SINCE, REQ_DESTROY_SINCE, Request};

    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_CREATE_FRAME_SINCE.., Request::CreateFrame { frame }) => {
        let session = desktop
          .image_sessions
          .0
          .iter_mut()
          .find(|session| session.wire == *wire);

        match session {
          Some(owner) => match &mut owner.frame {
            slot @ None => {
              let Ok(new_frame) = Frame::new(data.init(frame, wire.id()));
              *slot = Some(new_frame);
            }
            Some(_outstanding) => wire.post_error(
              ext_image_copy_capture_session_v1::Error::DuplicateFrame,
              "destroy the previous frame first",
            ),
          },
          None => data.init(frame, wire.id()).failed(FailureReason::Stopped),
        }
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<ExtImageCopyCaptureFrameV1, ObjectId> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &ExtImageCopyCaptureFrameV1,
    request: ext_image_copy_capture_frame_v1::Request,
    session: &ObjectId,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use ext_image_copy_capture_frame_v1::{
      REQ_ATTACH_BUFFER_SINCE, REQ_CAPTURE_SINCE, REQ_DAMAGE_BUFFER_SINCE, REQ_DESTROY_SINCE,
      Request,
    };

    let Ok(frame) = desktop.image_sessions.frame(session);
    let (active, size) = match frame.reject(|(active, _)| active.wire != *wire) {
      Some(pair) => pair,
      None => return Ok(()),
    };
    let opcode = request.opcode();
    let client = match (wire.version(), request) {
      (REQ_ATTACH_BUFFER_SINCE.., Request::AttachBuffer { buffer }) => {
        ClientRequest::Attach(buffer)
      }
      (
        REQ_DAMAGE_BUFFER_SINCE..,
        Request::DamageBuffer {
          x,
          y,
          width,
          height,
        },
      ) => ClientRequest::Damage(Rectangle {
        origin: Point { x, y },
        size: Size { width, height },
      }),
      (REQ_CAPTURE_SINCE.., Request::Capture) => ClientRequest::Capture(size),
      (REQ_DESTROY_SINCE.., Request::Destroy) => return Ok(()),
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);

        return Ok(());
      }
    };
    let Ok(_copy) = active.request(frame::Request::Client(client));

    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    wire: &ExtImageCopyCaptureFrameV1,
    session: &ObjectId,
  ) -> Result<(), Never> {
    {
      match desktop
        .image_sessions
        .0
        .iter_mut()
        .find(|entry| entry.wire.id() == *session)
      {
        Some(session_2) => {
          let _frame = session_2.frame.take_if(|frame| frame.wire == *wire);
        }
        ::core::option::Option::None => {}
      };
    }

    Ok(())
  }
}

#[derive(Default)]
pub struct CursorSession(std::sync::OnceLock<()>);

impl HandleRequest<ExtImageCopyCaptureCursorSessionV1, CursorSession> for Desktop {
  fn request(
    _: &mut Self,
    wire: &ExtImageCopyCaptureCursorSessionV1,
    request: ext_image_copy_capture_cursor_session_v1::Request,
    cursor: &CursorSession,
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use ext_image_copy_capture_cursor_session_v1::{
      REQ_DESTROY_SINCE, REQ_GET_CAPTURE_SESSION_SINCE, Request,
    };

    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_GET_CAPTURE_SESSION_SINCE.., Request::GetCaptureSession { session }) => {
        match cursor.0.set(()) {
          Ok(()) => data.init(session, ()).stopped(),
          Err(()) => wire.post_error(
            ext_image_copy_capture_cursor_session_v1::Error::DuplicateSession,
            "cursor capture can create one session",
          ),
        }
      }
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }
}
