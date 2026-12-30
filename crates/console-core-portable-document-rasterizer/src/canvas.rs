//! CPU drawing for the PDF interpreter. Clips arrive in device coordinates.
//! Each isolated group owns its drawing surface until it is composited once
//! through the parent clip, group opacity and optional group mask.
//! The surface budget allows four bytes per pixel for the page, four
//! for its initial transparency group and one for the crop mask.
use crate::{MAX_VIEWPORT_PIXELS, RenderError};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply};
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::{fitted, nearest_f32_from_f64};
use console_core_path_rasterizer::{
  BlendMode, Color, CoverageMode, FillRule, FilterQuality, Mask, Paint, Path, PathBuilder,
  Pattern, Pixmap, PixmapPaint, Point, Shader, SpreadMode, Stroke, Transform,
};
use kurbo::{Affine, BezPath, PathEl};

pub(super) enum Brush {
  Solid(Color),
  Image {
    pixels: Pixmap,
    spread: SpreadMode,
    quality: FilterQuality,
  },
}

impl Brush {
  pub(super) fn tiled(pixels: Pixmap) -> Result<Self, Never> {
    Ok(Self::Image {
      pixels,
      spread: SpreadMode::Repeat,
      quality: FilterQuality::Bilinear,
    })
  }

  fn shader(&self, placement: Affine) -> Result<Shader<'_>, Never> {
    match self {
      Self::Solid(color) => Ok(Shader::SolidColor(*color)),
      Self::Image {
        pixels,
        spread,
        quality,
      } => {
        let Ok(view) = pixels.as_ref();
        let Ok(transform) = matrix(placement);
        Pattern::new(view, *spread, *quality, 1.0, transform)
      }
    }
  }
}

struct Layer {
  parent: Pixmap,
  clips: Vec<Mask>,
  paint: PixmapPaint,
  mask: Option<Mask>,
}

pub(super) enum Draw {
  Fill(FillRule),
  Stroke,
}

pub(super) struct Canvas {
  pub size: Size<u16>,
  pub transform: Affine,
  pub placement: Affine,
  pub stroke: Stroke,
  pub brush: Brush,
  pub blend: BlendMode,
  pub coverage: CoverageMode,
  target: Result<Pixmap, RenderError>,
  layers: Vec<Layer>,
  clips: Vec<Mask>,
  soft_mask: Option<Mask>,
  combined: Option<Mask>,
}

impl Canvas {
  pub fn new(size: Size<u16>) -> Result<Self, Never> {
    Ok(Self {
      size,
      transform: Affine::IDENTITY,
      placement: Affine::IDENTITY,
      stroke: Stroke::default(),
      brush: Brush::Solid(Color::TRANSPARENT),
      blend: BlendMode::SourceOver,
      coverage: CoverageMode::Antialiased,
      target: allocate(size),
      layers: Vec::new(),
      clips: Vec::new(),
      soft_mask: None,
      combined: None,
    })
  }

  pub fn fail(&mut self, error: RenderError) -> Result<(), Never> {
    self.target = Err(error);
    Ok(())
  }

  pub fn finish(self) -> Result<Pixmap, RenderError> {
    self.target
  }

  pub fn clear(&mut self, color: Color) -> Result<(), Never> {
    match &mut self.target {
      Ok(pixels) => pixels.fill(color),
      Err(_allocation_failure) => Ok(()),
    }
  }

  pub fn set_mask(&mut self, mask: Option<Mask>) -> Result<(), Never> {
    self.soft_mask = mask;
    self.refresh_mask()
  }

  fn refresh_mask(&mut self) -> Result<(), Never> {
    self.combined = match (self.clips.last(), self.soft_mask.as_ref()) {
      (Some(clip), Some(mask)) => {
        let mut combined = mask.clone();
        let Ok(()) = intersect(&mut combined, clip);
        Some(combined)
      }
      _ => None,
    };
    Ok(())
  }

  pub fn push_clip(&mut self, path: &BezPath, rule: FillRule) -> Result<(), Never> {
    let mut mask = match self.clip_buffer() {
      Ok(buffer) => buffer,
      Err(error) => return self.fail(error),
    };
    let Ok(candidate) = outline(path);

    match candidate {
      Some(shape) => {
        let Ok(()) = mask.fill_path(
          &shape,
          rule,
          CoverageMode::Antialiased,
          Transform::default(),
        );
      }
      None => {}
    }

    let Ok(()) = intersect_masks(Some(&mut mask), self.clips.last());
    self.clips.push(mask);
    self.refresh_mask()
  }

  fn clip_buffer(&self) -> Result<Mask, RenderError> {
    let Ok(room) = self.has_room(1);

    match room {
      Room::Available => {}
      Room::Exhausted => return Err(RenderError::TooLarge),
    }

    let Ok(allocated) = Mask::new(u32::from(self.size.width), u32::from(self.size.height));
    allocated.ok_or(RenderError::TooLarge)
  }

  pub fn pop_clip(&mut self) -> Result<(), Never> {
    self.clips.pop();
    self.refresh_mask()
  }

  fn has_room(&self, extra: u64) -> Result<Room, Never> {
    match &self.target {
      Err(_allocation_failure) => return Ok(Room::Exhausted),
      Ok(_) => {}
    }

    let Ok(clips) = fitted::<_, u64>(self.clips.len());
    let mut channels = clips.within_limits_add(extra).within_limits_add(4);

    for layer in &self.layers {
      let Ok(saved) = fitted::<_, u64>(layer.clips.len());
      channels = channels.within_limits_add(saved).within_limits_add(4);
    }

    let pixels = u64::from(self.size.width).within_limits_multiply(u64::from(self.size.height));
    Ok(
      match pixels
        .within_limits_multiply(channels)
        .cmp(&MAX_VIEWPORT_PIXELS.within_limits_multiply(9))
      {
        core::cmp::Ordering::Greater => Room::Exhausted,
        core::cmp::Ordering::Less | core::cmp::Ordering::Equal => Room::Available,
      },
    )
  }

  pub fn push_layer(&mut self, paint: PixmapPaint, mask: Option<Mask>) -> Result<(), Never> {
    let Ok(room) = self.has_room(4);

    match room {
      Room::Available => {}
      Room::Exhausted => return self.fail(RenderError::TooLarge),
    }

    let parent = match core::mem::replace(&mut self.target, allocate(self.size)) {
      Ok(parent) => parent,
      Err(_allocation_failure) => return Ok(()),
    };
    self.layers.push(Layer {
      parent,
      clips: core::mem::take(&mut self.clips),
      paint,
      mask,
    });
    self.combined = None;
    Ok(())
  }

  pub fn pop_layer(&mut self) -> Result<(), Never> {
    let Layer {
      mut parent,
      clips,
      paint,
      mut mask,
    } = match self.layers.pop() {
      Some(layer) => layer,
      None => return Ok(()),
    };
    let pixels = match &self.target {
      Ok(pixels) => pixels,
      Err(_allocation_failure) => return Ok(()),
    };
    self.clips = clips;
    let clip = self.clips.last();

    let Ok(()) = intersect_masks(mask.as_mut(), clip);
    let Ok(source) = pixels.as_ref();
    let Ok(()) = parent.draw_pixmap(
      0,
      0,
      source,
      &paint,
      Transform::default(),
      mask.as_ref().or(clip),
    );
    self.target = Ok(parent);
    self.refresh_mask()
  }

  pub fn draw(&mut self, path: &BezPath, operation: Draw) -> Result<(), Never> {
    let Ok(candidate) = outline(path);

    match candidate {
      Some(geometry) => self.paint(&geometry, operation),
      None => Ok(()),
    }
  }

  fn paint(&mut self, geometry: &Path, operation: Draw) -> Result<(), Never> {
    let Ok(transform) = matrix(self.transform);
    let Ok(shader) = self.brush.shader(self.placement);
    let paint = Paint {
      shader,
      blend_mode: self.blend,
      coverage: self.coverage,
      ..Paint::default()
    };
    let mask = self
      .combined
      .as_ref()
      .or(self.soft_mask.as_ref())
      .or(self.clips.last());

    let target = match &mut self.target {
      Ok(pixels) => pixels,
      Err(_allocation_failure) => return Ok(()),
    };

    match operation {
      Draw::Fill(rule) => target.fill_path(geometry, &paint, rule, transform, mask),
      Draw::Stroke => target.stroke_path(geometry, &paint, &self.stroke, transform, mask),
    }
  }
}

enum Room {
  Available,
  Exhausted,
}

fn allocate(size: Size<u16>) -> Result<Pixmap, RenderError> {
  let Ok(target) = Pixmap::new(u32::from(size.width), u32::from(size.height));
  target.ok_or(RenderError::TooLarge)
}

fn intersect_masks(mask: Option<&mut Mask>, clip: Option<&Mask>) -> Result<(), Never> {
  match (mask, clip) {
    (Some(group), Some(outer)) => intersect(group, outer),
    _ => Ok(()),
  }
}

fn intersect(mask: &mut Mask, clip: &Mask) -> Result<(), Never> {
  let Ok(values) = mask.data_mut();
  let Ok(coverage) = clip.data();

  for (value, factor) in values.iter_mut().zip(coverage) {
    let product = u16::from(*value).within_limits_multiply(u16::from(*factor));
    let Ok(scaled) = fitted(product.within_limits_add(127).within_limits_divide(255));
    *value = scaled;
  }

  Ok(())
}

fn matrix(affine: Affine) -> Result<Transform, Never> {
  let [sx, ky, kx, sy, tx, ty] = affine.as_coeffs().map(|value| {
    let Ok(component) = nearest_f32_from_f64(value);
    component
  });
  Ok(Transform {
    sx,
    ky,
    kx,
    sy,
    tx,
    ty,
  })
}

fn point(value: kurbo::Point) -> Result<Point, Never> {
  let Ok(x) = nearest_f32_from_f64(value.x);
  let Ok(y) = nearest_f32_from_f64(value.y);
  Ok(Point { x, y })
}

fn outline(path: &BezPath) -> Result<Option<Path>, Never> {
  let Ok(mut builder) = PathBuilder::new();

  for element in path.elements() {
    let Ok(()) = append(&mut builder, *element);
  }

  builder.finish()
}

fn append(builder: &mut PathBuilder, element: PathEl) -> Result<(), Never> {
  match element {
    PathEl::MoveTo(p) => {
      let Ok(to) = point(p);
      builder.move_to_pt(to)
    }
    PathEl::LineTo(p) => {
      let Ok(to) = point(p);
      builder.line_to_pt(to)
    }
    PathEl::QuadTo(a, p) => {
      let Ok(control) = point(a);
      let Ok(to) = point(p);
      builder.quad_to_pt(control, to)
    }
    PathEl::CurveTo(a, b, p) => {
      let Ok(first) = point(a);
      let Ok(second) = point(b);
      let Ok(to) = point(p);
      builder.cubic_to_pt(first, second, to)
    }
    PathEl::ClosePath => builder.close(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use kurbo::{Rect, Shape};

  #[test]
  fn a_group_intersects_the_parent_clip_once_and_restores_it()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(mut canvas) = Canvas::new(Size {
      width: 3,
      height: 1,
    });
    let parent = Rect::new(0.0, 0.0, 2.0, 1.0).to_path(0.1);
    let whole = Rect::new(0.0, 0.0, 3.0, 1.0).to_path(0.1);
    let Ok(()) = canvas.push_clip(&parent, FillRule::Winding);
    let Ok(dimensions) = console_core_path_rasterizer::IntSize::from_wh(3, 1);
    let extent = dimensions.ok_or("invalid mask dimensions")?;
    let Ok(allocated) = Mask::from_vec(vec![128, 0, 255], extent);
    let group = allocated.ok_or("invalid mask coverage")?;
    let Ok(()) = canvas.push_layer(PixmapPaint::default(), Some(group));
    canvas.brush = Brush::Solid(Color::WHITE);
    let Ok(()) = canvas.draw(&whole, Draw::Fill(FillRule::Winding));
    let Ok(()) = canvas.draw(&whole, Draw::Fill(FillRule::Winding));
    let Ok(()) = canvas.pop_layer();
    let right = Rect::new(1.0, 0.0, 3.0, 1.0).to_path(0.1);
    canvas.brush = Brush::Solid(Color::BLACK);
    let Ok(()) = canvas.draw(&right, Draw::Fill(FillRule::Winding));
    let Ok(()) = canvas.pop_clip();
    let pixels = canvas.finish()?;
    let Ok(bytes) = pixels.data();

    assert_eq!(bytes, [128, 128, 128, 128, 0, 0, 0, 255, 0, 0, 0, 0]);
    Ok(())
  }
}
