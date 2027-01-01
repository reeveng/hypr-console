//! A scroll changes the shader's origin and extent. The uploaded layer list,
//! images and sample maps stay fixed until the caller releases this borrow.
//! The queue owns all buffers, including during a failed or timed-out submit.

use super::{Buffer, QueueResources, Scene, Vulkan, active_resources};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_geometry::Bounds;
use console_core_number_conversion::fixed_index;
use std::io;

pub struct ResidentScene<'queue> {
  pub(super) queue: &'queue mut QueueResources,
  original: [u32; 5],
}

impl Vulkan {
  #[doc = "Upload once for repeated views of the same scene. Drop the borrow to change content."]
  pub fn retain(&mut self, scene: &Scene) -> io::Result<ResidentScene<'_>> {
    let queue = active_resources(self.resources.as_mut())?;
    queue.commands.ready()?;
    let original = scene.write(&mut self.words)?;
    queue.upload_scene(&self.words)?;

    Ok(ResidentScene { queue, original })
  }
}

impl ResidentScene<'_> {
  #[doc = "Render a nonempty window in absolute scene coordinates to tightly packed pixels."]
  pub fn render(&mut self, window: Bounds<u32>, pixels: &mut [u32]) -> io::Result<()> {
    let dispatch = self.window(window)?;
    let Ok(count) = fixed_index(pixels.len());
    dispatch.check_length(count.within_limits_multiply(4))?;
    self.queue.commands.ready()?;
    self.queue.draw(dispatch, pixels, Buffer::read)
  }

  pub(super) fn window(&self, window: Bounds<u32>) -> io::Result<Dispatch> {
    let target = crop(self.original, window)?;
    self.queue.dispatch(target)
  }
}

pub(super) fn crop(original: [u32; 5], window: Bounds<u32>) -> io::Result<[u32; 5]> {
  let [width, height, left, top, layers] = original;
  let scene = Bounds {
    x0: left,
    y0: top,
    x1: left.within_limits_add(width),
    y1: top.within_limits_add(height),
  };
  let Ok(intersection) = scene.intersect(window);
  let Ok(size) = window.size();
  ((intersection, size.width.min(size.height) > 0) == (window, true))
    .then_some([size.width, size.height, window.x0, window.y0, layers])
    .ok_or_else(|| io::Error::other("viewport must be nonempty and inside the uploaded scene"))
}

pub(super) struct Dispatch {
  pub(super) target: [u32; 5],
  pub(super) bytes: u64,
}

impl Dispatch {
  pub(super) fn check_length(&self, supplied: u64) -> io::Result<()> {
    (self.bytes == supplied)
      .then_some(())
      .ok_or_else(|| io::Error::other("Vulkan output slice does not match the damage region"))
  }
}

impl QueueResources {
  pub(super) fn dispatch(&self, target: [u32; 5]) -> io::Result<Dispatch> {
    let [width, height, _, _, _] = target;
    let [columns, rows, _] = self.device.limits.max_compute_work_group_count;
    let bytes = u64::from(width)
      .within_limits_multiply(u64::from(height))
      .within_limits_multiply(4);

    match bytes {
      0 => {}
      1.. => {
        (matches!(
          (width.div_ceil(8) <= columns, height.div_ceil(8) <= rows),
          (true, true)
        ))
        .then_some(())
        .ok_or_else(|| io::Error::other("damage region exceeds Vulkan dispatch limits"))?;
        (bytes <= u64::from(self.device.limits.max_storage_buffer_range))
          .then_some(())
          .ok_or_else(|| io::Error::other("Vulkan output exceeds the device limit"))?;
      }
    }

    Ok(Dispatch { target, bytes })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn scrolling_never_exposes_unuploaded_pixels() -> io::Result<()> {
    let scene = [4, 3, 5, 6, 2];
    let last = Bounds {
      x0: 8,
      y0: 8,
      x1: 9,
      y1: 9,
    };
    let target = crop(scene, last)?;
    assert_eq!(target, [1, 1, 8, 8, 2]);

    for invalid in [
      Bounds { x0: 4, ..last },
      Bounds { y0: 5, ..last },
      Bounds { x1: 10, ..last },
      Bounds { y1: 10, ..last },
      Bounds { x0: 9, ..last },
      Bounds { y0: 9, ..last },
      Bounds {
        x0: u32::MAX,
        ..last
      },
    ] {
      assert_eq!(
        crop(scene, invalid).map_err(|fault| fault.kind()),
        Err(io::ErrorKind::Other)
      );
    }

    Ok(())
  }
}
