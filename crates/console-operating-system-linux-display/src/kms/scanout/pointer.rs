//! One compositor-owned ARGB pointer per single-head card. Never displace
//! another plane or export the cursor buffer to a client.

use super::*;
use console_core_geometry::Point;
use drm::control::plane;

const SIDE: u32 = 64;
const SOURCE: u32 = SIDE << 16;
const ARGB: u32 = u32::from_le_bytes(*b"AR24");

#[derive(Default)]
pub(super) enum Pointer {
  #[default]
  Available,
  Unsupported,
  Showing {
    plane: plane::Handle,
    controller: crtc::Handle,
    frame: Frame,
    position: Point<i32>,
  },
}

impl Pointer {
  pub(super) fn hide(&mut self, card: &Card) -> io::Result<()> {
    if let Self::Showing {
      plane,
      controller,
      frame,
      ..
    } = self
    {
      card.set_plane(*plane, *controller, None, 0, (0, 0, 0, 0), (0, 0, 0, 0))?;
      let Ok(()) = frame.release(card);
      *self = Self::Available;
    }
    Ok(())
  }
}

fn above(primary: Option<u64>, overlay: Option<u64>) -> bool {
  matches!((primary, overlay), (Some(base), Some(top)) if top > base)
}

fn available(card: &Card, controller: crtc::Handle) -> io::Result<plane::Handle> {
  drm::Device::set_client_capability(card, drm::ClientCapability::UniversalPlanes, true)?;
  let resources = card.resource_handles()?;
  let mut primary = None;
  let mut overlay = None;
  for handle in card.plane_handles()? {
    let info = card.get_plane(handle)?;
    let kind = signal::plane_value(card, handle, "type")?;
    match (kind, info.crtc(), info.framebuffer()) {
      (1, Some(active), _) if active == controller => {
        primary = signal::plane_value(card, handle, "zpos").ok();
      }
      (0 | 2, None, None)
        if info.formats().contains(&ARGB)
          && resources
            .filter_crtcs(info.possible_crtcs())
            .contains(&controller) =>
      {
        match kind {
          2 => return Ok(handle),
          _ => overlay = Some(handle),
        }
      }
      _ => {}
    }
  }

  overlay
    .filter(|handle| above(primary, signal::plane_value(card, *handle, "zpos").ok()))
    .ok_or_else(|| io::Error::from(io::ErrorKind::Unsupported))
}

fn show(
  card: &Card,
  plane: plane::Handle,
  controller: crtc::Handle,
  frame: &Frame,
  position: Point<i32>,
) -> io::Result<()> {
  card.set_plane(
    plane,
    controller,
    Some(frame.framebuffer),
    0,
    (position.x, position.y, SIDE, SIDE),
    (0, 0, SOURCE, SOURCE),
  )
}

impl Scanout {
  /// Install the fixed pointer once, then move it without rewriting its pixels.
  /// None requests software composition. A failed removal must stop submission.
  pub fn place_pointer(
    &mut self,
    connector: Connector,
    origin: Option<Point<u32>>,
    paint: impl FnOnce(&mut [u8], Size<u32>, u32) -> Result<(), Never>,
  ) -> io::Result<Option<()>> {
    let target = match (self.outputs.as_slice(), origin) {
      ([head], Some(point))
        if head.output.connector == connector
          && head.power == Power::On
          && matches!(head.signal.color, signal::AppliedColor::Sdr) =>
      {
        let Ok(size) = head.output.size();
        match (i32::try_from(point.x), i32::try_from(point.y)) {
          (Ok(x), Ok(y)) if point.x < size.width && point.y < size.height => {
            Some((head.controller, Point { x, y }))
          }
          _ => None,
        }
      }
      _ => None,
    };
    let Some((controller, position)) = target else {
      self.pointer.hide(&self.card)?;
      return Ok(None);
    };

    let attempt = match &mut self.pointer {
      pointer::Pointer::Unsupported => return Ok(None),
      pointer::Pointer::Showing {
        plane,
        frame,
        position: old,
        ..
      } => {
        if *old == position {
          return Ok(Some(()));
        }
        show(&self.card, *plane, controller, frame, position).map(|()| *old = position)
      }
      pointer::Pointer::Available => {
        install(&self.card, controller, position, paint).map(|active| self.pointer = active)
      }
    };
    match attempt {
      Ok(()) => Ok(Some(())),
      Err(fault) => {
        console_core_logging::debug!("using software cursor: {fault}");
        self.pointer.hide(&self.card)?;
        self.pointer = Pointer::Unsupported;
        Ok(None)
      }
    }
  }
}

fn install(
  card: &Card,
  controller: crtc::Handle,
  position: Point<i32>,
  paint: impl FnOnce(&mut [u8], Size<u32>, u32) -> Result<(), Never>,
) -> io::Result<Pointer> {
  let plane = available(card, controller)?;
  let size = Size {
    width: SIDE,
    height: SIDE,
  };
  let mut frame = Frame::open_pixels(card, size, DrmFourcc::Argb8888, 32)?;
  let pitch = frame.buffer.pitch();
  let placed = card
    .map_dumb_buffer(&mut frame.buffer)
    .map(|mut bytes| {
      let Ok(()) = paint(&mut bytes, size, pitch);
    })
    .and_then(|()| show(card, plane, controller, &frame, position));
  match placed {
    Ok(()) => Ok(Pointer::Showing {
      plane,
      controller,
      frame,
      position,
    }),
    Err(fault) => {
      let Ok(()) = frame.release(card);
      Err(fault)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn overlay_must_be_provably_above_primary() {
    assert!(above(Some(1), Some(2)));
    assert!(!above(Some(1), Some(1)));
    assert!(!above(Some(2), Some(1)));
    assert!(!above(None, Some(1)));
    assert!(!above(Some(0), None));
  }
}
