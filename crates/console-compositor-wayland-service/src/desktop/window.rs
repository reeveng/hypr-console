//! Translate protocol requests into portable window transitions.

use super::*;
use console_compositor_core::window::ManagedWindow;
use console_operating_system::wayland::surface::standing::UploadedFrame;
use std::os::fd::BorrowedFd;

pub(super) enum Protocol {
  Xdg {
    shell: xdg_surface::XdgSurface,
    toplevel: xdg_toplevel::XdgToplevel,
  },
  X11 {
    xid: u32,
    close: Option<xwayland::Close>,
  },
}

#[derive(Clone, Copy)]
pub(super) enum ReadTiming {
  OnCommit,
  OnDraw,
}

impl ReadTiming {
  pub(super) fn for_update(
    self,
    previous: Option<&Frame>,
    dimensions: Option<Size<u32>>,
    damage: Option<PixelRegions>,
  ) -> Result<Self, Never> {
    let (frame, size) = match (self, previous, dimensions) {
      (Self::OnDraw, Some(frame), Some(size)) => (frame, size),
      _ => return Ok(Self::OnCommit),
    };

    let single = match damage {
      Some(PixelRegions::Pair(_)) => return Ok(Self::OnCommit),
      Some(PixelRegions::One(bounds)) => {
        let Ok(origin) = bounds.top_left();
        let Ok(extent) = bounds.size();
        Some(Rectangle {
          origin,
          size: extent,
        })
      }
      None => None,
    };
    let Ok(full) = Self::for_update_full(single, frame, size);

    Self::for_update_with_full(full)
  }

  fn for_update_full(
    damage: Option<Rectangle<u32>>,
    frame: &Frame,
    size: Size<u32>,
  ) -> Result<Equality, Never> {
    Ok(match Equality::from(frame.size == size) {
      Equality::Equal => Equality::from(damage.is_none_or(|area| {
        (
          area.origin,
          area.size.width >= size.width,
          area.size.height >= size.height,
        ) == (Point::default(), true, true)
      })),
      Equality::Unequal => Equality::Unequal,
    })
  }

  fn for_update_with_full(full: Equality) -> Result<Self, Never> {
    Ok(match full {
      Equality::Equal => Self::OnDraw,
      Equality::Unequal => Self::OnCommit,
    })
  }
}

pub(super) enum PendingBuffer {
  Client(ClientBuffer),
  Uploaded(UploadedFrame),
}

pub(super) struct ClientBuffer {
  buffer: wl_buffer::WlBuffer,
  encoding: color::Encoding,
}

impl Drop for ClientBuffer {
  fn drop(&mut self) {
    self.buffer.release();
  }
}

pub(super) struct Window {
  pub(super) pending_buffer: Option<PendingBuffer>,
  pub(super) managed: ManagedWindow,
  pub(super) surface: wl_surface::WlSurface,
  pub(super) protocol: Protocol,
  pub(super) phase: Phase,
  pub(super) frame: Option<Frame>,
  pub(super) revision: u64,
  #[cfg(feature = "kms")]
  pub(super) scanout: Option<crate::graphics_buffers::scanout::Lease>,
}

pub(super) struct BufferRead<'buffer> {
  buffer: &'buffer wl_buffer::WlBuffer,
  encoding: color::Encoding,
  damage: Option<PixelRegions>,
  conversion: &'buffer color::Conversion,
}

impl Window {
  pub(super) fn request_close(&mut self) -> Result<(), Never> {
    let Ok(result) = Toplevel::handle(self.phase, Request::Close);
    self.phase = result.state;
    let Ok(_) = self.perform(result.effect, None);

    Ok(())
  }

  pub(super) fn commit(
    &mut self,
    timing: ReadTiming,
    incoming: Attachment,
    damage: Option<PixelRegions>,
    conversion: &color::Conversion,
  ) -> Result<(MappingChange, BufferUpdate), Never> {
    let Ok((before, request)) = self.commit_frame(&incoming);

    let Ok(result) = Toplevel::handle(self.phase, request);
    self.phase = result.state;

    let pending = match (incoming, result.effect) {
      (Attachment::Buffer(attached), Some(Effect::ReadBuffer)) => {
        let repeated = self
          .pending_buffer
          .as_mut()
          .and_then(|pending| match pending {
            PendingBuffer::Client(held) => Some(held),
            PendingBuffer::Uploaded(_) => None,
          })
          .reject(|held| held.buffer != attached);

        match (timing, repeated) {
          (_, Some(previous)) => {
            let Ok(encoding) = color::Encoding::committed(&self.surface);
            previous.encoding = encoding;
            return Ok((MappingChange::Unchanged, BufferUpdate::Updated(None)));
          }
          (ReadTiming::OnDraw, None) => {
            let Ok(encoding) = color::Encoding::committed(&self.surface);
            self.pending_buffer = Some(PendingBuffer::Client(ClientBuffer {
              buffer: attached,
              encoding,
            }));
            return Ok((MappingChange::Unchanged, BufferUpdate::Updated(None)));
          }
          (ReadTiming::OnCommit, None) => {
            let Ok(()) = self.resolve_buffers(conversion);
            Attachment::Buffer(attached)
          }
        }
      }
      (Attachment::Unchanged, _) => Attachment::Unchanged,
      (other @ (Attachment::Detach | Attachment::Buffer(_)), _) => {
        self.pending_buffer = None;
        other
      }
    };

    let Ok(update) = self.commit_update(damage, conversion, &result, &pending);

    #[cfg(feature = "kms")]
    let to_release = match (&pending, &update, self.managed.desired.mode) {
      (Attachment::Buffer(candidate), BufferUpdate::Updated(_), WindowMode::Fullscreen) => {
        let Ok(encoding) = color::Encoding::committed(&self.surface);
        let Ok(lease) = crate::graphics_buffers::scanout::Lease::acquire(candidate, encoding);
        self.scanout = lease;

        match Presence::from(self.scanout.is_some()) {
          Presence::Present => Attachment::Unchanged,
          Presence::Absent => pending,
        }
      }
      (Attachment::Unchanged, _, _) => pending,
      (Attachment::Detach | Attachment::Buffer(_), _, _) => {
        self.scanout = None;
        pending
      }
    };
    #[cfg(not(feature = "kms"))]
    let to_release = pending;
    let Ok(()) = release(to_release);
    let after = Presence::from(self.frame.is_some());
    Self::commit_with_update(before, update, after)
  }

  fn commit_frame(
    &mut self,
    incoming: &Attachment,
  ) -> Result<(Presence, console_compositor_core::SurfaceRequest<Configure>), Never> {
    let before = Presence::from(self.frame.is_some());
    let request = match incoming {
      Attachment::Unchanged => Request::Commit,
      Attachment::Detach => Request::Detach,
      Attachment::Buffer(_) => Request::Attach,
    };

    match (&self.protocol, request) {
      (Protocol::X11 { .. }, Request::Attach) => self.phase = Phase::Ready(self.managed.desired),
      _ => {}
    }

    Ok((before, request))
  }

  fn commit_update(
    &mut self,
    damage: Option<PixelRegions>,
    conversion: &color::Conversion,
    result: &console_core_state_machine::SingleTransition<
      Phase,
      console_compositor_core::SurfaceEffect<Configure>,
    >,
    pending: &Attachment,
  ) -> Result<BufferUpdate, Never> {
    let buffer = match pending {
      Attachment::Buffer(attached) => {
        let Ok(encoding) = color::Encoding::committed(&self.surface);

        Some(BufferRead {
          buffer: attached,
          encoding,
          damage,
          conversion,
        })
      }
      Attachment::Detach | Attachment::Unchanged => None,
    };
    self.perform(result.effect, buffer)
  }

  fn commit_with_update(
    before: Presence,
    update: BufferUpdate,
    after: Presence,
  ) -> Result<(MappingChange, BufferUpdate), Never> {
    let mapping = match (before, after) {
      (Presence::Absent, Presence::Present) => MappingChange::Mapped,
      (Presence::Present, Presence::Absent) => MappingChange::Unmapped,
      (Presence::Absent, Presence::Absent) | (Presence::Present, Presence::Present) => {
        MappingChange::Unchanged
      }
    };

    Ok((mapping, update))
  }

  pub(super) fn resolve_buffers(&mut self, conversion: &color::Conversion) -> Result<(), Never> {
    let pending = match self.pending_buffer.take() {
      Some(PendingBuffer::Client(pending)) => pending,
      Some(PendingBuffer::Uploaded(upload)) => {
        let Ok(()) = self.resolve_uploaded(&upload);

        return Ok(());
      }
      None => return Ok(()),
    };
    let Ok(_) = self.copy(BufferRead {
      buffer: &pending.buffer,
      encoding: pending.encoding,
      damage: None,
      conversion,
    });

    Ok(())
  }

  fn resolve_uploaded(&mut self, upload: &UploadedFrame) -> Result<(), Never> {
    match self.frame.as_mut() {
      Some(frame) => match upload.read(&mut frame.pixels) {
        Ok(()) => {}
        Err(fault) => {
          frame.pixels.fill(0);
          console_core_logging::warn!("could not read back the submitted frame: {fault}");
        }
      },
      None => {}
    }

    Ok(())
  }

  fn copy(&mut self, read: BufferRead<'_>) -> Result<BufferUpdate, Never> {
    let Ok(update) = copy_encoded_buffer(
      &self.surface,
      read.buffer,
      read.encoding,
      &mut self.frame,
      read.damage,
      read.conversion,
    );

    match update {
      BufferUpdate::Updated(_) => {
        self.revision = self.revision.wrapping_add(1);
      }
      BufferUpdate::Unchanged => {}
    }

    Ok(update)
  }

  pub(super) fn acknowledge(&mut self, serial: u32) -> Result<(), Never> {
    let Ok(result) = Toplevel::handle(self.phase, Request::Acknowledge(serial));
    self.phase = result.state;
    let Ok(_) = self.perform(result.effect, None);

    Ok(())
  }

  pub(super) fn configure(&mut self, state: WindowState, serial: &mut u32) -> Result<(), Never> {
    let Ok(()) = self.managed.place(state);

    match self.protocol {
      Protocol::X11 { .. } => {
        self.phase = Phase::Ready(state);
        return Ok(());
      }
      Protocol::Xdg { .. } => {}
    }

    let configure = Configure {
      serial: serial.wrapping_add(1),
      window: state,
    };
    let Ok(result) = Toplevel::handle(self.phase, Request::OfferConfigure(configure));
    self.phase = result.state;

    match result.effect {
      Some(Effect::Configure(issued)) => *serial = issued.serial,
      Some(
        Effect::ReadBuffer
        | Effect::Unmap
        | Effect::UnconfiguredBuffer
        | Effect::InvalidSerial
        | Effect::Close,
      )
      | None => {}
    }

    let Ok(_) = self.perform(result.effect, None);

    Ok(())
  }

  pub(super) fn perform(
    &mut self,
    effect: Option<Effect>,
    buffer: Option<BufferRead<'_>>,
  ) -> Result<BufferUpdate, Never> {
    let (shell, toplevel) = match &mut self.protocol {
      Protocol::Xdg { shell, toplevel } => (shell, toplevel),
      Protocol::X11 { close, .. } => {
        match (effect, buffer) {
          (Some(Effect::Close), _) => *close = Some(xwayland::Close::Request),
          (Some(Effect::ReadBuffer), Some(read)) => return self.copy(read),
          (Some(Effect::Unmap), _) => self.frame = None,
          _ => {}
        }

        return Ok(BufferUpdate::Unchanged);
      }
    };

    match effect {
      Some(Effect::Configure(configure)) => {
        let fullscreen = match configure.window.mode {
          WindowMode::Tiled => None,
          WindowMode::Fullscreen => Some(xdg_toplevel::State::Fullscreen),
        };
        let active = match configure.window.activation {
          Activation::Active => Some(xdg_toplevel::State::Activated),
          Activation::Inactive => None,
        };
        let states = fullscreen
          .into_iter()
          .chain(active)
          .flat_map(|state| {
            let word = u32::from(state);

            match WAYLAND_ORDER {
              ByteOrder::Little => word.to_le_bytes(),
              ByteOrder::Big => word.to_be_bytes(),
            }
          })
          .collect();

        toplevel.configure(
          configure.window.area.size.width,
          configure.window.area.size.height,
          states,
        );
        shell.configure(configure.serial);
      }
      Some(Effect::ReadBuffer) => match buffer {
        Some(attached) => return self.copy(attached),
        None => {
          console_core_logging::warn!("compositor: buffer read requested without an attachment")
        }
      },
      Some(Effect::Unmap) => {
        self.frame = None;
        let Ok(()) = self.managed.remember_mode(WindowMode::Tiled);
      }
      Some(Effect::UnconfiguredBuffer) => shell.post_error(
        xdg_surface::Error::UnconfiguredBuffer,
        "acknowledge the initial configure before attaching a buffer",
      ),
      Some(Effect::InvalidSerial) => shell.post_error(
        xdg_surface::Error::InvalidSerial,
        "configure serial is not outstanding",
      ),
      Some(Effect::Close) => toplevel.close(),
      None => {}
    }

    Ok(BufferUpdate::Unchanged)
  }
}

impl Desktop {
  #[doc = "A single full-size pending XRGB replacement can go to the host before"]
  #[doc = "reading its pixels into the local scene. Other windows may need their"]
  #[doc = "last submitted pixels to survive a workspace change."]
  pub fn pending_opaque(
    &self,
    extent: Size<u32>,
  ) -> Result<Option<(BorrowedFd<'_>, u64)>, Never> {
    let window = match self.windows.as_slice() {
      [window] => window,
      _ => return Ok(None),
    };
    let pending = match (&window.pending_buffer, self.gains) {
      (Some(PendingBuffer::Client(client)), [256, 256, 256]) => client,
      _ => return Ok(None),
    };
    let buffer = match (pending.encoding, pending.buffer.data::<Buffer>()) {
      (color::Encoding::Srgb, Some(buffer)) => buffer,
      _ => return Ok(None),
    };
    let source = match buffer.packed_opaque(extent) {
      Ok(Some(source)) => source,
      Ok(None) => return Ok(None),
    };

    let Ok(display) = self.primary_display();
    let Ok(cursor) = self.cursor_image_on(display);

    match cursor {
      CursorImage::Hidden => {}
      CursorImage::Default(_) | CursorImage::Themed(..) | CursorImage::Surface(_) => {
        return Ok(None);
      }
    }

    let Ok(scene) = self.pictures_on(display.id);
    let picture = match &*scene {
      [picture] => picture,
      _ => return Ok(None),
    };
    let Ok(area) = display.area();
    let eligible = (
      &picture.surface,
      &picture.area,
      &picture.frame.size,
      &picture.frame.format,
      &picture.transform,
      picture.source.is_none(),
      picture.border.is_none(),
    ) == (
      &(&window.surface),
      &area,
      &extent,
      &crate::buffers::PixelFormat::Opaque,
      &PictureTransform::NORMAL,
      true,
      true,
    );

    Ok(eligible.then_some(source))
  }

  #[doc = "Keep the host copy until a full replacement supersedes it or the"]
  #[doc = "next partial update, capture or composited frame needs the pixels."]
  pub fn uploaded(&mut self, upload: UploadedFrame) -> Result<(), Never> {
    match self.windows.as_mut_slice() {
      [window] => {
        window.pending_buffer = Some(PendingBuffer::Uploaded(upload));
        window.revision = window.revision.wrapping_add(1);
      }
      _ => {}
    }

    Ok(())
  }
}

#[cfg(feature = "kms")]
impl Desktop {
  pub(crate) fn retire_unused_buffers(
    &mut self,
    waiting: impl Iterator<Item = OutputId>,
  ) -> Result<(), Never> {
    let deferred: BTreeSet<_> = waiting.collect();
    let mut keep = BTreeSet::new();

    for window in self
      .windows
      .iter()
      .reject(|window| window.scanout.is_none())
    {
      let Ok(output) = self.window_display(window.managed.id);

      match Equality::from(deferred.contains(&output.id)) {
        Equality::Equal => {
          let _new = keep.insert(window.managed.id);
        }
        Equality::Unequal => {}
      }
    }

    for window in &mut self.windows {
      window.scanout = window
        .scanout
        .take()
        .reject(|_| !keep.contains(&window.managed.id));
    }

    Ok(())
  }

  pub(crate) fn plane_origin(&self, output: OutputId) -> Result<Option<Point<u32>>, Never> {
    let display = match self.display(output) {
      Ok(Some(display)) => display,
      Ok(None) => return Ok(None),
    };
    let Ok(cursor) = self.cursor_image_on(display);

    match (self.lock_status(), cursor, display.transform, self.gains) {
      (
        Ok(LockStatus::Unlocked),
        CursorImage::Themed(area, _),
        console_core_screen_orientation::Transform::Normal,
        [256, 256, 256],
      ) if display.geometry.logical == display.geometry.pixels => {
        crate::presentation::default_cursor_position(
          display.geometry.logical,
          display.geometry.pixels,
          area.origin,
        )
      }
      (
        Ok(LockStatus::Unlocked),
        CursorImage::Default(at),
        console_core_screen_orientation::Transform::Normal,
        [256, 256, 256],
      ) => crate::presentation::default_cursor_position(
        display.geometry.logical,
        display.geometry.pixels,
        at,
      ),
      _ => Ok(None),
    }
  }

  pub(crate) fn take_scanout(
    &mut self,
    output: OutputId,
    primary_cursor: crate::presentation::Cursor,
  ) -> Result<Option<crate::graphics_buffers::scanout::Lease>, Never> {
    use console_core_screen_orientation::Transform;
    let display = match self.display(output) {
      Ok(Some(display)) => display,
      Ok(None) => return Ok(None),
    };
    let Ok(cursor) = self.primary_cursor(display, primary_cursor);

    match (self.lock_status(), cursor, display.transform, self.gains) {
      (Ok(LockStatus::Unlocked), CursorImage::Hidden, Transform::Normal, [256, 256, 256]) => {}
      _ => return Ok(None),
    }

    let Ok(scene) = self.pictures_on(output);
    let picture = match scene.last() {
      Some(picture) => picture,
      None => return Ok(None),
    };
    let window = match picture.root {
      PictureRoot::Window(window) => window,
      PictureRoot::Surface(_) => return Ok(None),
    };
    let Ok(area) = display.area();

    let equality = match Equality::from(
      (
        &window.managed.desired.mode,
        &picture.surface,
        &picture.frame.size,
        &picture.area,
        &picture.transform,
      ) == (
        &WindowMode::Fullscreen,
        &(&window.surface),
        &display.panel_size,
        &area,
        &PictureTransform::NORMAL,
      ),
    ) {
      Equality::Equal => match Equality::from(picture.source.is_none()) {
        Equality::Equal => Equality::from(picture.border.is_none()),
        Equality::Unequal => Equality::Unequal,
      },
      Equality::Unequal => Equality::Unequal,
    };

    match equality {
      Equality::Unequal => return Ok(None),
      Equality::Equal => {}
    }

    let id = window.managed.id;
    Ok(
      self
        .windows
        .iter_mut()
        .find(|candidate| candidate.managed.id == id)
        .and_then(|owner| owner.scanout.take()),
    )
  }
}
