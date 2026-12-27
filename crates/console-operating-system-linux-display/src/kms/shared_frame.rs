//! Import a linear shared graphics buffer for direct scanout.

use super::DynamicRange;
use console_core_effect::portable::Effect;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_time::Duration;
use console_operating_system_linux_descriptor_polling::{Polling, Readiness, Wake, wait};
use drm::buffer::{DrmFourcc, DrmModifier, Handle, PlanarBuffer};
use drm::control::{Device, FbCmd2Flags, framebuffer};
use console_operating_system_linux_descriptor_polling::{WatchSource, Conditions};
use std::cmp::Ordering;
use std::io;
use std::os::fd::BorrowedFd;

pub struct SharedFrame<'buffer> {
  pub descriptor: BorrowedFd<'buffer>,
  pub size: Size<u32>,
  pub stride: u32,
  pub offset: u32,
  pub range: DynamicRange,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Producer {
  Ready,
  Writing,
  Interrupted,
}

impl SharedFrame<'_> {
  #[doc = "Check whether the buffer's writer has finished, without waiting. The caller can poll the descriptor for read readiness before retrying a buffer whose writer is still running."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn producer<Poll: Polling>(&self) -> impl Effect<Producer, io::Error, Poll> + '_ {
    move |polling: &mut Poll| {
      let mut watched = [WatchSource::borrowed(self.descriptor, Conditions::READABLE)];
      let wake = wait(&mut watched, Some(Duration::ZERO)).run(polling)?;
      let [descriptor] = &watched;

      match wake {
        Wake::Ready => match Readiness::from(descriptor.observed()) {
          Readiness::Readable => Ok(Producer::Ready),
          Readiness::Idle => Ok(Producer::Writing),
          Readiness::Failed => Err(io::Error::other(
            "the shared graphics buffer became unavailable",
          )),
        },
        Wake::TimedOut => Ok(Producer::Writing),
        Wake::Interrupted => Ok(Producer::Interrupted),
      }
    }
  }

  #[doc = "Import one linear plane in the DRM format for the selected signal. Row padding is permitted."]
  pub(super) fn import(
    self,
    card: &impl Device,
    mut owned_handles: impl Iterator<Item = Handle>,
  ) -> io::Result<framebuffer::Handle> {
    self.validate()?;
    let handle = card.prime_fd_to_buffer(self.descriptor)?;
    let plane = ImportedPlane {
      size: self.size,
      stride: self.stride,
      offset: self.offset,
      range: self.range,
      handle,
    };
    let framebuffer = card.add_planar_framebuffer(&plane, FbCmd2Flags::MODIFIERS);

    match owned_handles.find(|&owned| owned == handle) {
      Some(_software_buffer) => framebuffer,
      None => match (framebuffer, card.close_buffer(handle)) {
        (registration, Ok(())) => registration,
        (Ok(unused), Err(fault)) => {
          let Ok(()) = destroy(card, unused);

          Err(fault)
        }
        (Err(registration), Err(release)) => {
          console_core_logging::warn!(
            "could not close the rejected shared buffer handle: {release}"
          );

          Err(registration)
        }
      },
    }
  }

  fn validate(&self) -> io::Result<()> {
    let row = self.size.width.checked_mul(4);
    let valid = match (row, self.size.height) {
      (Some(bytes @ 1..), 1..) => bytes.cmp(&self.stride),
      (Some(0) | None, _) | (_, 0) => Ordering::Greater,
    };

    match valid {
      Ordering::Less | Ordering::Equal => Ok(()),
      Ordering::Greater => Err(io::Error::other("invalid shared display buffer layout")),
    }
  }
}

struct ImportedPlane {
  size: Size<u32>,
  stride: u32,
  offset: u32,
  range: DynamicRange,
  handle: Handle,
}

impl PlanarBuffer for ImportedPlane {
  fn size(&self) -> (u32, u32) {
    (self.size.width, self.size.height)
  }

  fn format(&self) -> DrmFourcc {
    match self.range {
      DynamicRange::Sdr => DrmFourcc::Xrgb8888,
      DynamicRange::Hdr10 => DrmFourcc::Xrgb2101010,
    }
  }

  fn modifier(&self) -> Option<DrmModifier> {
    Some(DrmModifier::Linear)
  }

  fn pitches(&self) -> [u32; 4] {
    [self.stride, 0, 0, 0]
  }

  fn handles(&self) -> [Option<Handle>; 4] {
    [Some(self.handle), None, None, None]
  }

  fn offsets(&self) -> [u32; 4] {
    [self.offset, 0, 0, 0]
  }
}

#[derive(Default)]
pub(super) enum Displayed {
  #[default]
  Software,
  Shared(framebuffer::Handle),
}

#[derive(Default)]
pub(super) struct Presentation {
  visible: Displayed,
  submitted: Option<Displayed>,
}

impl Presentation {
  pub(super) fn queued(&mut self, next: Displayed) -> Result<(), Never> {
    self.submitted = Some(next);

    Ok(())
  }

  pub(super) fn completed(&mut self) -> Result<Displayed, Never> {
    Ok(match self.submitted.take() {
      Some(next) => core::mem::replace(&mut self.visible, next),
      None => Displayed::Software,
    })
  }

  pub(super) fn clear(&mut self, card: &impl Device) -> Result<(), Never> {
    let Ok(()) = core::mem::take(&mut self.visible).release(card);

    match self.submitted.take() {
      Some(frame) => frame.release(card),
      None => Ok(()),
    }
  }
}

impl Displayed {
  pub(super) fn release(self, card: &impl Device) -> Result<(), Never> {
    match self {
      Self::Software => Ok(()),
      Self::Shared(framebuffer) => destroy(card, framebuffer),
    }
  }
}

pub(super) fn destroy(card: &impl Device, framebuffer: framebuffer::Handle) -> Result<(), Never> {
  match card.destroy_framebuffer(framebuffer) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("could not remove the shared display framebuffer: {fault}")
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use rustix::event::{EventfdFlags, eventfd};
  use std::cell::Cell;
  use std::os::fd::{AsFd, OwnedFd};

  #[derive(Debug, PartialEq, Eq)]
  enum Operation {
    Import,
    Register,
    Close(Handle),
    Remove(framebuffer::Handle),
  }

  struct Card {
    descriptor: OwnedFd,
    handle: Handle,
    framebuffer: Option<framebuffer::Handle>,
    operations: Cell<Vec<Operation>>,
  }

  impl Card {
    fn new(framebuffer: Option<framebuffer::Handle>) -> io::Result<Self> {
      let descriptor = eventfd(0, EventfdFlags::CLOEXEC)?;
      let handle =
        drm::control::from_u32(7).ok_or_else(|| io::Error::other("missing test handle"))?;

      Ok(Self {
        descriptor,
        handle,
        framebuffer,
        operations: Cell::default(),
      })
    }

    fn record(&self, operation: Operation) -> Result<(), Never> {
      let mut history = self.operations.take();
      history.push(operation);
      self.operations.set(history);

      Ok(())
    }
  }

  impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
      self.descriptor.as_fd()
    }
  }

  impl drm::Device for Card {}

  impl Device for Card {
    fn prime_fd_to_buffer(&self, _: BorrowedFd<'_>) -> io::Result<Handle> {
      let Ok(()) = self.record(Operation::Import);

      Ok(self.handle)
    }

    fn add_planar_framebuffer<Plane: PlanarBuffer + ?Sized>(
      &self,
      plane: &Plane,
      flags: FbCmd2Flags,
    ) -> io::Result<framebuffer::Handle> {
      let Ok(()) = self.record(Operation::Register);
      assert_eq!(plane.size(), (4, 3));
      assert_eq!(plane.format(), DrmFourcc::Xrgb8888);
      assert_eq!(plane.modifier(), Some(DrmModifier::Linear));
      assert_eq!(plane.pitches(), [64, 0, 0, 0]);
      assert_eq!(plane.offsets(), [128, 0, 0, 0]);
      assert_eq!(plane.handles(), [Some(self.handle), None, None, None]);
      assert_eq!(flags, FbCmd2Flags::MODIFIERS);

      self
        .framebuffer
        .ok_or_else(|| io::Error::other("driver rejected framebuffer"))
    }

    fn close_buffer(&self, handle: Handle) -> io::Result<()> {
      let Ok(()) = self.record(Operation::Close(handle));

      Ok(())
    }

    fn destroy_framebuffer(&self, handle: framebuffer::Handle) -> io::Result<()> {
      let Ok(()) = self.record(Operation::Remove(handle));

      Ok(())
    }
  }

  fn test_frame(card: &Card) -> Result<SharedFrame<'_>, Never> {
    Ok(SharedFrame {
      descriptor: card.as_fd(),
      size: Size {
        width: 4,
        height: 3,
      },
      stride: 64,
      offset: 128,
      range: DynamicRange::Sdr,
    })
  }

  #[test]
  fn an_unfinished_producer_can_be_retried_without_blocking() -> io::Result<()> {
    use console_operating_system_linux_descriptor_polling::LocalPolling;

    let card = Card::new(None)?;
    let Ok(source) = test_frame(&card);
    let mut polling = LocalPolling;
    let initial = source.producer().run(&mut polling)?;
    assert_eq!(initial, Producer::Writing);

    #[cfg(target_endian = "little")]
    const SIGNAL: [u8; 8] = 1_u64.to_le_bytes();
    #[cfg(target_endian = "big")]
    const SIGNAL: [u8; 8] = 1_u64.to_be_bytes();
    assert_eq!(
      rustix::io::write(&card.descriptor, &SIGNAL),
      Ok(SIGNAL.len())
    );

    let ready = source.producer().run(&mut polling)?;
    assert_eq!(ready, Producer::Ready);

    Ok(())
  }

  #[test]
  fn importing_a_frame_closes_only_the_handle_owned_by_that_import() -> io::Result<()> {
    let framebuffer =
      drm::control::from_u32(20).ok_or_else(|| io::Error::other("missing test framebuffer"))?;
    let card = Card::new(Some(framebuffer))?;
    let Ok(source) = test_frame(&card);
    let imported = source.import(&card, core::iter::empty())?;

    assert_eq!(imported, framebuffer);
    assert_eq!(
      card.operations.take(),
      [
        Operation::Import,
        Operation::Register,
        Operation::Close(card.handle)
      ]
    );
    let Ok(alias) = test_frame(&card);
    let imported_alias = alias.import(&card, [card.handle].into_iter())?;

    assert_eq!(imported_alias, framebuffer);
    assert_eq!(
      card.operations.take(),
      [Operation::Import, Operation::Register]
    );

    Ok(())
  }

  #[test]
  fn registration_failure_drops_the_import_and_invalid_layout_never_reaches_the_card()
  -> io::Result<()> {
    let card = Card::new(None)?;
    let Ok(source) = test_frame(&card);
    let invalid = SharedFrame {
      stride: 15,
      ..source
    };

    assert!(matches!(
      invalid.import(&card, core::iter::empty()),
      Err(_invalid)
    ));
    assert!(card.operations.take().is_empty());

    let Ok(valid) = test_frame(&card);
    assert!(matches!(
      valid.import(&card, core::iter::empty()),
      Err(_registration)
    ));
    assert_eq!(
      card.operations.take(),
      [
        Operation::Import,
        Operation::Register,
        Operation::Close(card.handle)
      ]
    );

    Ok(())
  }

  #[test]
  fn replacing_a_shared_frame_releases_it_only_after_the_flip() -> io::Result<()> {
    let card = Card::new(None)?;
    let first =
      drm::control::from_u32(20).ok_or_else(|| io::Error::other("missing test framebuffer"))?;
    let second =
      drm::control::from_u32(21).ok_or_else(|| io::Error::other("missing test framebuffer"))?;
    let mut presentation = Presentation::default();
    let Ok(()) = presentation.queued(Displayed::Shared(first));
    let Ok(before) = presentation.completed();
    let Ok(()) = before.release(&card);
    let Ok(()) = presentation.queued(Displayed::Shared(second));

    assert!(card.operations.take().is_empty());
    let Ok(replaced) = presentation.completed();
    let Ok(()) = replaced.release(&card);
    assert_eq!(card.operations.take(), [Operation::Remove(first)]);

    let Ok(()) = presentation.queued(Displayed::Software);
    let Ok(last) = presentation.completed();
    let Ok(()) = last.release(&card);
    let Ok(()) = presentation.clear(&card);
    assert_eq!(card.operations.take(), [Operation::Remove(second)]);

    Ok(())
  }
}
