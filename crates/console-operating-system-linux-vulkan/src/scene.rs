//! Validated input for the compositor compute shader.

use console_core_geometry::{Bounds, Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{checked_index, fixed_index, index};
use console_core_screen_orientation::{PictureTransform, Reflection};
use std::io;

const WORDS_PER_LAYER: u32 = 15;

pub enum Alpha {
  Opaque,
  Premultiplied,
}

pub struct Image<'pixels> {
  pub pixels: &'pixels [[u8; 4]],
  pub size: Size<u32>,
  pub bounds: Bounds<u32>,
  pub transform: PictureTransform,
  pub columns: &'pixels [u32],
  pub rows: &'pixels [u32],
  pub alpha: Alpha,
}

pub struct Scene {
  clip: Bounds<u32>,
  layers: Vec<[u32; 15]>,
  data: Vec<u32>,
  limit: u32,
}

impl Scene {
  pub(super) fn new(clip: Bounds<u32>, limit: u32) -> Result<Self, Never> {
    Ok(Self { clip, layers: Vec::new(), data: Vec::new(), limit })
  }

  #[doc = "Start a new frame while retaining the scene's layer and sample allocations."]
  pub fn reset(&mut self, clip: Bounds<u32>) -> Result<(), Never> {
    self.clip = clip;
    self.layers.clear();
    self.data.clear();

    Ok(())
  }

  pub fn fill(&mut self, bounds: Bounds<u32>, channels: [u8; 3]) -> io::Result<()> {
    let Ok(visible) = self.clip.intersect(bounds);
    let Ok(size) = visible.size();

    match (size.width, size.height) {
      (0, _) | (_, 0) => Ok(()),
      (1.., 1..) => {
        self.reserve(0)?;
        let [red, green, blue] = channels;
        let fill = u32::from_le_bytes([blue, green, red, 255]);
        self.layers.push([visible.x0, visible.y0, visible.x1, visible.y1, 0, fill, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

        Ok(())
      }
    }
  }

  pub fn image(&mut self, image: Image<'_>) -> io::Result<()> {
    let Ok(size) = image.bounds.size();
    let Ok(area) = image.size.area();
    let Ok(upright) = image.transform.picture_size(image.size);
    let Ok(pixels) = fixed_index(image.pixels.len());
    let Ok(columns) = fixed_index(image.columns.len());
    let Ok(rows) = fixed_index(image.rows.len());
    let valid = pixels == area
      && area > 0
      && columns == u64::from(size.width)
      && rows == u64::from(size.height)
      && image.columns.iter().all(|&x| x < upright.width)
      && image.rows.iter().all(|&y| y < upright.height);
    valid.then_some(()).ok_or_else(|| io::Error::other("invalid Vulkan image bounds or samples"))?;
    let (near_x, far_x) = extrema(image.columns)?;
    let (near_y, far_y) = extrema(image.rows)?;
    let Ok(first) = image.transform.pixel_on_storage(image.size, Point { x: near_x, y: near_y });
    let Ok(last) = image.transform.pixel_on_storage(image.size, Point { x: far_x, y: far_y });
    let left = first.x.min(last.x);
    let top = first.y.min(last.y);
    let right = first.x.max(last.x).saturating_add(1);
    let bottom = first.y.max(last.y).saturating_add(1);
    let storage_width = right.saturating_sub(left);
    let storage_height = bottom.saturating_sub(top);
    let uploaded = u64::from(storage_width).saturating_mul(u64::from(storage_height));
    let additional = u32::try_from(uploaded.saturating_add(columns).saturating_add(rows)).map_err(io::Error::other)?;
    self.reserve(additional)?;
    let start = u32::try_from(self.data.len()).map_err(io::Error::other)?;
    let Ok(source_stride) = index(image.size.width);
    let Ok(first_row) = index(top);
    let Ok(row_count) = index(storage_height);
    let Ok(first_column) = index(left);
    let Ok(past_column) = index(right);

    for row in image.pixels.chunks_exact(source_stride.max(1)).skip(first_row).take(row_count) {
      let part = row.get(first_column..past_column).ok_or_else(|| io::Error::other("Vulkan upload exceeds the source row"))?;
      self.data.extend(part.iter().copied().map(u32::from_le_bytes));
    }

    let horizontal = u32::try_from(self.data.len()).map_err(io::Error::other)?;
    self.data.extend_from_slice(image.columns);
    let vertical = u32::try_from(self.data.len()).map_err(io::Error::other)?;
    self.data.extend_from_slice(image.rows);
    let Ok(rotation) = image.transform.rotation.number();
    let turn = u32::try_from(rotation).map_err(io::Error::other)?;
    let reflected = match image.transform.reflection {
      Reflection::None => 0,
      Reflection::AcrossVerticalAxis => 1,
    };
    let operation = match image.alpha {
      Alpha::Opaque => 1,
      Alpha::Premultiplied => 2,
    };
    let Bounds { x0, y0, x1, y1 } = image.bounds;
    self.layers.push([x0, y0, x1, y1, operation, start, image.size.width, image.size.height, horizontal, vertical, turn, reflected, left, top, storage_width]);

    Ok(())
  }

  fn reserve(&mut self, additional: u32) -> io::Result<()> {
    let Ok(words) = fixed_index(self.data.len());
    let Ok(layers) = fixed_index(self.layers.len());
    let required = layers.saturating_add(1).saturating_mul(u64::from(WORDS_PER_LAYER))
      .saturating_add(words).saturating_add(u64::from(additional));
    (required <= u64::from(self.limit)).then_some(())
      .ok_or_else(|| io::Error::other("Vulkan scene exceeds the device storage limit"))?;
    let capacity = checked_index(u64::from(additional)).map_err(io::Error::other)?;
    #[cfg_attr(
      dylint_lib = "explicit088_no_arriving_length",
      expect(explicit088_no_arriving_length, reason = "the device storage limit bounds the complete upload above, including the additional words and the layer records")
    )]
    self.data.try_reserve(capacity).map_err(io::Error::other)?;
    self.layers.try_reserve(1).map_err(io::Error::other)?;

    Ok(())
  }

  pub(super) fn write(&self, output: &mut Vec<u32>) -> io::Result<[u32; 5]> {
    let layers = u32::try_from(self.layers.len()).map_err(io::Error::other)?;
    let prefix = layers.saturating_mul(WORDS_PER_LAYER);
    output.clear();
    output.try_reserve(self.layers.as_flattened().len().saturating_add(self.data.len()))
      .map_err(io::Error::other)?;

    for &[x0, y0, x1, y1, operation, first, width, height, columns, rows, turn, reflection, left, top, pitch] in &self.layers {
      let pointers = match operation {
        0 => [first, 0, 0],
        _ => [prefix.saturating_add(first), prefix.saturating_add(columns), prefix.saturating_add(rows)],
      };
      let [pixels, horizontal, vertical] = pointers;
      output.extend([x0, y0, x1, y1, operation, pixels, width, height, horizontal, vertical, turn, reflection, left, top, pitch]);
    }

    output.extend_from_slice(&self.data);

    match output.as_slice() {
      [] => {
        output.try_reserve(1).map_err(io::Error::other)?;
        output.push(0);
      }
      [_, ..] => {}
    }

    let Ok(extent) = self.clip.size();
    Ok([extent.width, extent.height, self.clip.x0, self.clip.y0, layers])
  }
}

fn extrema(axis: &[u32]) -> io::Result<(u32, u32)> {
  let minimum = axis.iter().copied().min().ok_or_else(|| io::Error::other("graphics image has no visible samples"))?;
  let maximum = axis.iter().copied().max().ok_or_else(|| io::Error::other("graphics image has no visible samples"))?;

  Ok((minimum, maximum))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn resetting_the_scene_keeps_storage_and_discards_the_previous_frame() -> io::Result<()> {
    let first = Bounds { x0: 0, y0: 0, x1: 1, y1: 1 };
    let Ok(mut scene) = Scene::new(first, 64);
    scene.image(Image {
      pixels: &[[10, 20, 30, 255]],
      size: Size { width: 1, height: 1 },
      bounds: first,
      transform: PictureTransform::NORMAL,
      columns: &[0],
      rows: &[0],
      alpha: Alpha::Opaque,
    })?;
    let layer_storage = scene.layers.as_ptr();
    let sample_storage = scene.data.as_ptr();

    let next = Bounds { x0: 2, y0: 3, x1: 6, y1: 8 };
    let Ok(()) = scene.reset(next);
    let mut output = Vec::new();
    let target = scene.write(&mut output)?;

    assert_eq!(scene.layers.as_ptr(), layer_storage);
    assert_eq!(scene.data.as_ptr(), sample_storage);
    assert_eq!(target, [4, 5, 2, 3, 0]);
    assert_eq!(output, [0]);

    Ok(())
  }
}
