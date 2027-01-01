//! Validated input for the compositor compute shader.

use super::LinearLayout;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_geometry::{Bounds, Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{checked_index, fixed_index, index};
use console_core_screen_orientation::{PictureTransform, Reflection};
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};

pub enum PixelOrder {
  BlueFirst,
  RedFirst,
  BlueFirstInverted,
  RedFirstInverted,
}

impl PixelOrder {
  fn shader_flags(self) -> Result<u32, Never> {
    Ok(match self {
      Self::BlueFirst => 0,
      Self::RedFirst => 4,
      Self::BlueFirstInverted => 8,
      Self::RedFirstInverted => 12,
    })
  }
}

pub struct Plane<'buffer> {
  pub descriptor: BorrowedFd<'buffer>,
  pub layout: LinearLayout,
  pub order: PixelOrder,
}

pub(super) struct Source {
  identity: super::display::Identity,
  pub(super) descriptor: OwnedFd,
  pub(super) layout: LinearLayout,
}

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

impl Image<'_> {
  fn sampled_bounds(&self, pixels: u64) -> io::Result<Bounds<u32>> {
    let Ok(size) = self.bounds.size();
    let Ok(area) = self.size.area();
    let Ok(upright) = self.transform.picture_size(self.size);

    let Ok(columns) = fixed_index(self.columns.len());
    let Ok(rows) = fixed_index(self.rows.len());
    let valid = match (
      pixels == area,
      area,
      columns == u64::from(size.width),
      rows == u64::from(size.height),
    ) {
      (true, 1.., true, true) => [(self.columns, upright.width), (self.rows, upright.height)]
        .into_iter()
        .all(|(samples, bound)| samples.iter().all(|&sample| sample < bound)),
      _ => false,
    };
    valid
      .then_some(())
      .ok_or_else(|| io::Error::other("invalid Vulkan image bounds or samples"))?;
    self.sampled_bounds_pixel_on_storage()
  }

  fn sampled_bounds_pixel_on_storage(&self) -> io::Result<Bounds<u32>> {
    let (near_x, far_x) = extrema(self.columns)?;
    let (near_y, far_y) = extrema(self.rows)?;
    let Ok(first) = self.transform.pixel_on_storage(
      self.size,
      Point {
        x: near_x,
        y: near_y,
      },
    );
    let Ok(last) = self
      .transform
      .pixel_on_storage(self.size, Point { x: far_x, y: far_y });

    Ok(Bounds {
      x0: first.x.min(last.x),
      y0: first.y.min(last.y),
      x1: first.x.max(last.x).within_limits_add(1),
      y1: first.y.max(last.y).within_limits_add(1),
    })
  }
}

pub struct Scene {
  pub(super) clip: Bounds<u32>,
  layers: Vec<[u32; 15]>,
  data: Vec<u32>,
  limit: u32,
  pub(super) sources: Vec<Source>,
}

impl Scene {
  pub(super) fn new(clip: Bounds<u32>, limit: u32) -> Result<Self, Never> {
    Ok(Self {
      clip,
      layers: Vec::new(),
      data: Vec::new(),
      limit,
      sources: Vec::new(),
    })
  }

  #[doc = "Start a new frame while retaining the scene's layer and sample allocations."]
  pub fn reset(&mut self, clip: Bounds<u32>) -> Result<(), Never> {
    self.clip = clip;
    self.layers.clear();
    self.data.clear();
    self.sources.clear();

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
        self.layers.push([
          visible.x0, visible.y0, visible.x1, visible.y1, 0, fill, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);

        Ok(())
      }
    }
  }

  /// Apply 8.8 RGB gains to the composed scene before adding cursor layers.
  pub fn gains(&mut self, bounds: Bounds<u32>, gains: [u16; 3]) -> io::Result<()> {
    if gains == [256; 3] {
      return Ok(());
    }
    self.reserve(0)?;
    let [red, green, blue] = gains.map(u32::from);
    let Bounds { x0, y0, x1, y1 } = bounds;
    self
      .layers
      .push([x0, y0, x1, y1, 3, blue, green, red, 0, 0, 0, 0, 0, 0, 0]);
    Ok(())
  }

  pub fn image(&mut self, image: Image<'_>) -> io::Result<()> {
    let Ok(pixels) = fixed_index(image.pixels.len());
    let storage = image.sampled_bounds(pixels)?;
    let Ok(extent) = storage.size();
    let Ok(uploaded) = extent.area();
    let Ok(columns) = fixed_index(image.columns.len());
    let Ok(rows) = fixed_index(image.rows.len());
    let additional = u32::try_from(uploaded.within_limits_add(columns).within_limits_add(rows))
      .map_err(io::Error::other)?;
    let (start, horizontal) = self.image_horizontal(&image, storage, extent, additional)?;
    self.layer(image, start, horizontal, storage, extent.width, 0)
  }

  #[doc = "Retain the producer lease until the display submission completes. Only the sample axes are staged."]
  pub fn imported_image(&mut self, image: Image<'_>, plane: Plane<'_>) -> io::Result<()> {
    let Plane {
      descriptor,
      layout,
      order,
    } = plane;
    let Ok(flags) = order.shader_flags();

    (image.size == layout.size)
      .then_some(())
      .ok_or_else(|| io::Error::other("imported image dimensions changed"))?;
    let Ok(pixels) = layout.size.area();
    let _bounds = image.sampled_bounds(pixels)?;
    let plan = super::display::storage_plan(layout)?;
    let identity = super::display::Identity::of(descriptor, plan.required)?;
    let existing = self
      .sources
      .iter()
      .position(|source| source.identity == identity);
    let (binding, new_source) = match existing {
      Some(0) => (1, None),
      Some(1) => (2, None),
      Some(_) => return Err(io::Error::other("invalid Vulkan image binding")),
      None => {
        let binding = match self.sources.len() {
          0 => 1,
          1 => 2,
          _ => return Err(io::Error::other("no free Vulkan image binding")),
        };
        let descriptor = descriptor.try_clone_to_owned()?;
        (
          binding,
          Some(Source {
            identity,
            descriptor,
            layout,
          }),
        )
      }
    };
    let Ok(extent) = image.bounds.size();
    self.reserve(extent.width.within_limits_add(extent.height))?;
    let horizontal = u32::try_from(self.data.len()).map_err(io::Error::other)?;
    self.layer(
      image,
      layout.offset / 4,
      horizontal,
      Bounds::default(),
      layout.stride / 4,
      binding | flags,
    )?;
    self.sources.extend(new_source);
    Ok(())
  }

  fn layer(
    &mut self,
    image: Image<'_>,
    start: u32,
    horizontal: u32,
    storage: Bounds<u32>,
    pitch: u32,
    binding: u32,
  ) -> io::Result<()> {
    self.data.extend_from_slice(image.columns);
    let vertical = u32::try_from(self.data.len()).map_err(io::Error::other)?;
    self.data.extend_from_slice(image.rows);
    let Ok(rotation) = image.transform.rotation.number();
    let turn = u32::try_from(rotation).map_err(io::Error::other)?;
    let Ok((reflected, operation)) = Self::image_reflected(&image);
    let Bounds { x0, y0, x1, y1 } = image.bounds;
    self.layers.push([
      x0,
      y0,
      x1,
      y1,
      operation | (binding << 2),
      start,
      image.size.width,
      image.size.height,
      horizontal,
      vertical,
      turn,
      reflected,
      storage.x0,
      storage.y0,
      pitch,
    ]);

    Ok(())
  }

  fn image_horizontal(
    &mut self,
    image: &Image<'_>,
    storage: Bounds<u32>,
    extent: Size<u32>,
    additional: u32,
  ) -> io::Result<(u32, u32)> {
    self.reserve(additional)?;
    let start = u32::try_from(self.data.len()).map_err(io::Error::other)?;
    let Ok(source_stride) = index(image.size.width);
    let Ok(first_row) = index(storage.y0);
    let Ok(row_count) = index(extent.height);
    let Ok(first_column) = index(storage.x0);
    let Ok(past_column) = index(storage.x1);

    for row in image
      .pixels
      .chunks_exact(source_stride.max(1))
      .skip(first_row)
      .take(row_count)
    {
      let part = row
        .get(first_column..past_column)
        .ok_or_else(|| io::Error::other("Vulkan upload exceeds the source row"))?;
      self
        .data
        .extend(part.iter().copied().map(u32::from_le_bytes));
    }

    let horizontal = u32::try_from(self.data.len()).map_err(io::Error::other)?;
    Ok((start, horizontal))
  }

  fn image_reflected(image: &Image<'_>) -> core::result::Result<(u32, u32), Never> {
    let reflected = match image.transform.reflection {
      Reflection::None => 0,
      Reflection::AcrossVerticalAxis => 1,
    };
    let operation = match image.alpha {
      Alpha::Opaque => 1,
      Alpha::Premultiplied => 2,
    };
    Ok((reflected, operation))
  }

  fn reserve(&mut self, additional: u32) -> io::Result<()> {
    let Ok(words) = fixed_index(self.data.len());
    let Ok(layers) = fixed_index(self.layers.len());
    let required = layers
      .within_limits_add(1)
      .within_limits_multiply(u64::from(WORDS_PER_LAYER))
      .within_limits_add(words)
      .within_limits_add(u64::from(additional));
    (required <= u64::from(self.limit))
      .then_some(())
      .ok_or_else(|| io::Error::other("Vulkan scene exceeds the device storage limit"))?;
    let capacity = checked_index(u64::from(additional)).map_err(io::Error::other)?;
    self.data.try_reserve(capacity).map_err(io::Error::other)?;
    self.layers.try_reserve(1).map_err(io::Error::other)?;

    Ok(())
  }

  pub(super) fn write(&self, output: &mut Vec<u32>) -> io::Result<[u32; 5]> {
    match self.sources.as_slice() {
      [] => self.write_display(output),
      [_, ..] => Err(io::Error::other(
        "imported images need a display submission",
      )),
    }
  }

  pub(super) fn write_display(&self, output: &mut Vec<u32>) -> io::Result<[u32; 5]> {
    let layers = u32::try_from(self.layers.len()).map_err(io::Error::other)?;
    let prefix = layers.within_limits_multiply(WORDS_PER_LAYER);
    output.clear();
    output
      .try_reserve(
        self
          .layers
          .as_flattened()
          .len()
          .within_limits_add(self.data.len()),
      )
      .map_err(io::Error::other)?;

    for &[
      x0,
      y0,
      x1,
      y1,
      operation,
      first,
      width,
      height,
      columns,
      rows,
      turn,
      reflection,
      left,
      top,
      pitch,
    ] in &self.layers
    {
      let pointers = match operation {
        0 | 3 => [first, 0, 0],
        _ => [
          match operation >> 2 {
            0 => prefix.within_limits_add(first),
            _ => first,
          },
          prefix.within_limits_add(columns),
          prefix.within_limits_add(rows),
        ],
      };
      let [pixels, horizontal, vertical] = pointers;
      output.extend([
        x0, y0, x1, y1, operation, pixels, width, height, horizontal, vertical, turn, reflection,
        left, top, pitch,
      ]);
    }

    output.extend_from_slice(&self.data);

    self.write_layers(output, layers)
  }

  fn write_layers(&self, output: &mut Vec<u32>, layers: u32) -> io::Result<[u32; 5]> {
    match output.as_slice() {
      [] => {
        output.try_reserve(1).map_err(io::Error::other)?;
        output.push(0);
      }
      [_, ..] => {}
    }

    let Ok(extent) = self.clip.size();
    Ok([
      extent.width,
      extent.height,
      self.clip.x0,
      self.clip.y0,
      layers,
    ])
  }
}

fn extrema(axis: &[u32]) -> io::Result<(u32, u32)> {
  let minimum = axis
    .iter()
    .copied()
    .min()
    .ok_or_else(|| io::Error::other("graphics image has no visible samples"))?;
  let maximum = axis
    .iter()
    .copied()
    .max()
    .ok_or_else(|| io::Error::other("graphics image has no visible samples"))?;

  Ok((minimum, maximum))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_screen_orientation::Transform;

  #[test]
  fn rotated_image_uploads_only_the_sampled_storage_rectangle() -> io::Result<()> {
    let bounds = Bounds {
      x0: 0,
      y0: 0,
      x1: 2,
      y1: 2,
    };
    let Ok(mut scene) = Scene::new(bounds, 23);
    let pixels = [0_u32, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map(u32::to_le_bytes);
    scene.image(Image {
      pixels: &pixels,
      size: Size {
        width: 4,
        height: 3,
      },
      bounds,
      transform: PictureTransform {
        rotation: Transform::Degrees90,
        reflection: Reflection::None,
      },
      columns: &[0, 1],
      rows: &[1, 2],
      alpha: Alpha::Opaque,
    })?;

    assert_eq!(scene.data, [5, 6, 9, 10, 0, 1, 1, 2]);
    Ok(())
  }

  #[test]
  fn resetting_the_scene_keeps_storage_and_discards_the_previous_frame() -> io::Result<()> {
    let first = Bounds {
      x0: 0,
      y0: 0,
      x1: 1,
      y1: 1,
    };
    let Ok(mut scene) = Scene::new(first, 64);
    scene.image(Image {
      pixels: &[[10, 20, 30, 255]],
      size: Size {
        width: 1,
        height: 1,
      },
      bounds: first,
      transform: PictureTransform::NORMAL,
      columns: &[0],
      rows: &[0],
      alpha: Alpha::Opaque,
    })?;
    let layer_storage = scene.layers.as_ptr();
    let sample_storage = scene.data.as_ptr();

    let next = Bounds {
      x0: 2,
      y0: 3,
      x1: 6,
      y1: 8,
    };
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
