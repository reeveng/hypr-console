use crate::{
  RenderError, ScaleFactor,
  canvas::{Brush, Canvas, Draw},
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_computer_concepts::Equality;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::{
  fitted, index, nearest_f32_from_f64, nearest_f32_from_u64, toward_zero_u8, toward_zero_u16,
  toward_zero_u32, whole_u16,
};
use console_core_path_rasterizer::{
  Color, CoverageMode, FilterQuality, IntSize, LineCap, LineJoin, Mask, Pixmap, PixmapPaint,
  SpreadMode, Stroke, StrokeDash,
};
use console_core_picture_scaling::{Channels, catmull_rom};
use console_core_portable_document_interpreter::encode::EncodedShadingPattern;
use console_core_portable_document_interpreter::font::Glyph;
use console_core_portable_document_interpreter::pattern::{
  Pattern, ShadingPattern, TilingPattern,
};
use console_core_portable_document_interpreter::{
  BlendMode, CacheKey, ClipPath, Device, FillRule, GlyphDrawMode, ImageData, Interpolation,
  LumaData, MaskType, Paint, PaintOperation, PathDrawMode, RgbData, SoftMask, StrokeProps,
};
use kurbo::{Affine, BezPath, Point, Rect, Shape, Vec2};
use std::cmp::Ordering;
use std::collections::HashMap;

const MAX_IMAGE_PIXELS: u64 = 1 << 28;

struct GlyphPlacement {
  transform: Affine,
  glyph_transform: Affine,
}

enum StrokeTarget<'a> {
  Text(&'a StrokeProps),
  Path(&'a StrokeProps),
}

impl<'a> StrokeTarget<'a> {
  fn parameters(self) -> Result<(&'a StrokeProps, f32), Never> {
    Ok(match self {
      Self::Text(props) => (props, 0.25),
      Self::Path(props) => (props, 1.0),
    })
  }
}

fn join(value: kurbo::Join) -> Result<LineJoin, Never> {
  Ok(match value {
    kurbo::Join::Round => LineJoin::Round,
    kurbo::Join::Miter => LineJoin::Miter,
    kurbo::Join::Bevel => LineJoin::Bevel,
  })
}

fn cap(value: kurbo::Cap) -> Result<LineCap, Never> {
  Ok(match value {
    kurbo::Cap::Round => LineCap::Round,
    kurbo::Cap::Square => LineCap::Square,
    kurbo::Cap::Butt => LineCap::Butt,
  })
}

fn dash_pattern(props: &StrokeProps) -> Result<Option<StrokeDash>, Never> {
  let mut lengths = props.dash_array.clone();

  match lengths.chunks_exact(2).remainder() {
    [] => {}
    [_last, ..] => lengths.extend_from_within(..),
  }

  StrokeDash::new(lengths, props.dash_offset)
}

enum Surface {
  Canvas,
  PatternCell,
}

enum GlyphContext {
  Ordinary,
  Type3,
}

enum AlphaLayout {
  Inline,
  SeparateMask,
}

impl From<bool> for AlphaLayout {
  fn from(separate: bool) -> Self {
    match separate {
      true => Self::SeparateMask,
      false => Self::Inline,
    }
  }
}

enum Resampling {
  Downsample(Size<u32>),
  Original,
}

struct Samples {
  size: Size<u32>,
  channels: Channels,
  bytes: Vec<u8>,
}

impl Samples {
  fn validated(data: ImageData, alpha: Option<LumaData>) -> Result<Option<Self>, Never> {
    let Ok(width) = data.width();
    let Ok(height) = data.height();
    let size = Size { width, height };
    let Ok(area) = image_area(size);
    let count = match area {
      Some(pixels) => u64::from(pixels),
      None => return Ok(None),
    };
    let Ok(source) = Self::source(data, size, count);

    match (source, alpha) {
      (Some(samples), Some(mask)) => samples.with_alpha(mask, count),
      (Some(samples), None) => Ok(Some(samples)),
      (None, _) => Ok(None),
    }
  }

  fn source(data: ImageData, size: Size<u32>, count: u64) -> Result<Option<Self>, Never> {
    let (channels, bytes, expected) = match data {
      ImageData::Rgb(rgb) => (Channels::Rgb, rgb.data, count.within_limits_multiply(3)),
      ImageData::Luma(luma) => (Channels::Grey, luma.data, count),
    };
    let Ok(length) = fitted::<_, u64>(bytes.len());

    match length.cmp(&expected) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => return Ok(None),
    }

    Ok(Some(Self {
      channels,
      bytes,
      size,
    }))
  }

  fn with_alpha(self, mask: LumaData, count: u64) -> Result<Option<Self>, Never> {
    let Ok(length) = fitted::<_, u64>(mask.data.len());

    match length.cmp(&count) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => return Ok(None),
    }

    let bytes = match self.channels {
      Channels::Rgb => self
        .bytes
        .as_chunks::<3>()
        .0
        .iter()
        .zip(mask.data)
        .flat_map(|(&[r, g, b], a)| [r, g, b, a])
        .collect(),
      Channels::Grey => self
        .bytes
        .into_iter()
        .zip(mask.data)
        .flat_map(|(grey, a)| [grey, grey, grey, a])
        .collect(),
      Channels::Rgba => return Ok(None),
    };
    Ok(Some(Self {
      channels: Channels::Rgba,
      bytes,
      size: self.size,
    }))
  }

  fn plan(&self, transform: Affine) -> Result<Option<Resampling>, Never> {
    let Ok((x, y)) = x_y_advances(&transform);
    let Ok(x_scale) = nearest_f32_from_f64(x.length());
    let Ok(y_scale) = nearest_f32_from_f64(y.length());

    match x_scale.min(y_scale).partial_cmp(&1.0) {
      Some(Ordering::Less) => {}
      Some(Ordering::Equal | Ordering::Greater) => return Ok(Some(Resampling::Original)),
      None => return Ok(None),
    }

    let Ok(width) = nearest_f32_from_u64(u64::from(self.size.width));
    let Ok(height) = nearest_f32_from_u64(u64::from(self.size.height));
    const MAX_DOWNSAMPLED_DIMENSION: u16 = u16::MAX / 2;
    let maximum = f32::from(MAX_DOWNSAMPLED_DIMENSION);
    let Ok(w) = toward_zero_u32(f64::from((width * x_scale).ceil().max(1.0).min(maximum)));
    let Ok(h) = toward_zero_u32(f64::from((height * y_scale).ceil().max(1.0).min(maximum)));
    let target = Size {
      width: w,
      height: h,
    };
    let Ok(area) = image_area(target);
    Ok(area.map(|_| Resampling::Downsample(target)))
  }

  fn rasterize(
    self,
    target: Size<u32>,
    glyph: &GlyphContext,
  ) -> Result<Option<(Pixmap, Affine)>, Never> {
    let bytes = match catmull_rom(self.bytes, self.size, target, self.channels) {
      Ok(pixels) => pixels,
      Err(_invalid_image) => return Ok(None),
    };
    let Ok(rgba) = Self::rgba(self.channels, bytes);
    Self::positioned(self.channels, rgba, target, glyph)
  }

  fn rgba(channels: Channels, bytes: Vec<u8>) -> Result<Vec<u8>, Never> {
    Ok(match channels {
      Channels::Grey => bytes
        .into_iter()
        .flat_map(|grey| [grey, grey, grey, 255])
        .collect(),
      Channels::Rgb => bytes
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 255])
        .collect(),
      Channels::Rgba => bytes,
    })
  }

  fn positioned(
    channels: Channels,
    rgba: Vec<u8>,
    target: Size<u32>,
    glyph: &GlyphContext,
  ) -> Result<Option<(Pixmap, Affine)>, Never> {
    let (pixels, size, offset) = match glyph {
      GlyphContext::Ordinary => (rgba, target, Affine::IDENTITY),
      GlyphContext::Type3 => {
        let Ok(prepared) = padded_glyph(&rgba, target);

        match prepared {
          Some(image) => (image.pixels, image.size, Affine::translate((-2.0, -2.0))),
          None => return Ok(None),
        }
      }
    };
    let Ok(image) = Self::pixmap_data(channels, size, pixels);
    Ok(image.map(|pixmap| (pixmap, offset)))
  }

  fn pixmap_data(
    channels: Channels,
    size: Size<u32>,
    pixels: Vec<u8>,
  ) -> Result<Option<Pixmap>, Never> {
    let Ok(dimensions) = IntSize::from_wh(size.width, size.height);
    let extent = match dimensions {
      Some(value) => value,
      None => return Ok(None),
    };

    match channels {
      Channels::Rgba => Pixmap::from_rgba8(pixels, extent),
      Channels::Rgb | Channels::Grey => Pixmap::from_vec(pixels, extent),
    }
  }
}

enum Compositing {
  Layered,
  Direct,
}

impl From<bool> for Compositing {
  fn from(layered: bool) -> Self {
    match layered {
      true => Self::Layered,
      false => Self::Direct,
    }
  }
}

pub(crate) struct Renderer<'cache> {
  pub(crate) ctx: Canvas,
  surface: Surface,
  soft_mask_cache: HashMap<u128, Mask>,
  outlines: &'cache mut HashMap<u128, BezPath>,
  glyph: GlyphContext,
}

impl<'cache> Renderer<'cache> {
  pub(crate) fn new(
    size: Size<u16>,
    outlines: &'cache mut HashMap<u128, BezPath>,
  ) -> Result<Self, Never> {
    let Ok(ctx) = Canvas::new(size);
    Ok(Self {
      ctx,
      surface: Surface::Canvas,
      soft_mask_cache: HashMap::default(),
      outlines,
      glyph: GlyphContext::Ordinary,
    })
  }

  fn set_stroke_properties(&mut self, target: StrokeTarget<'_>) -> Result<(), Never> {
    let Ok((stroke_props, threshold)) = target.parameters();
    let Ok(factor) = max_factor(&self.ctx.transform);
    let min_factor = factor.0;
    let mut line_width = stroke_props.line_width.max(0.01);
    let transformed_width = line_width * min_factor;

    match (
      transformed_width.partial_cmp(&threshold),
      &self.surface,
      &self.glyph,
    ) {
      (Some(Ordering::Less), Surface::Canvas, GlyphContext::Ordinary) => {
        line_width /= transformed_width;
        line_width *= threshold;
      }
      _ => {}
    }

    let widest = 4.0 * (f32::from(self.ctx.size.width) + f32::from(self.ctx.size.height));

    match (
      min_factor.is_finite(),
      min_factor.partial_cmp(&0.0),
      (line_width * min_factor).partial_cmp(&widest),
    ) {
      (true, Some(Ordering::Greater), Some(Ordering::Greater)) => {
        line_width = widest / min_factor;
      }
      _ => {}
    }

    let Ok(line_join) = join(stroke_props.line_join);
    let Ok(line_cap) = cap(stroke_props.line_cap);
    let Ok(dash) = dash_pattern(stroke_props);
    self.ctx.stroke = Stroke {
      width: line_width,
      line_join,
      line_cap,
      miter_limit: stroke_props.miter_limit,
      dash,
    };

    Ok(())
  }

  fn draw_image_with_alpha_mask(
    &mut self,
    image: ImageData,
    alpha: LumaData,
  ) -> Result<(), Never> {
    let Ok(rgb) = mask_color(&alpha, 0);
    let rgb_3 = match rgb {
      Some(rgb_2) => rgb_2,
      None => return Ok(()),
    };
    let Ok(width) = image.width();
    let Ok(height) = image.height();
    let transform = self.ctx.transform
      * Affine::scale_non_uniform(
        f64::from(width) / f64::from(alpha.width),
        f64::from(height) / f64::from(alpha.height),
      );
    let Ok(mut renderer) = Renderer::new(self.ctx.size, self.outlines);
    renderer.ctx.transform = transform;
    let Ok(()) = renderer.draw_pixels(rgb_3, Some(alpha));
    let mask_pix = match renderer.ctx.finish() {
      Ok(pixmap) => pixmap,
      Err(error) => return self.ctx.fail(error),
    };
    let Ok(mask) = draw_rendered_mask(&mask_pix, MaskType::Alpha);
    let Ok(()) = self.ctx.push_layer(PixmapPaint::default(), Some(mask));
    let Ok(()) = self.draw_pixels(image, None);
    let Ok(()) = self.ctx.pop_layer();

    Ok(())
  }

  fn draw_decoded(
    &mut self,
    decoded: Option<(ImageData, Option<LumaData>)>,
    transform: Affine,
  ) -> Result<(), Never> {
    let (data, alpha) = match decoded {
      Some(samples) => samples,
      None => return Ok(()),
    };
    let Ok((sx, sy)) = data.scale_factors();
    self.ctx.transform = transform * Affine::scale_non_uniform(f64::from(sx), f64::from(sy));
    self.draw_image(data, alpha)
  }

  fn draw_image(&mut self, image: ImageData, alpha: Option<LumaData>) -> Result<(), Never> {
    let Ok(width) = image.width();
    let Ok(height) = image.height();
    let Ok(interpolation) = image.interpolate();

    match alpha {
      Some(alpha_2) => match AlphaLayout::from(
        (&alpha_2.width, &alpha_2.height, &alpha_2.interpolation)
          != (&width, &height, &interpolation),
      ) {
        AlphaLayout::Inline => self.draw_pixels(image, Some(alpha_2)),
        AlphaLayout::SeparateMask => self.draw_image_with_alpha_mask(image, alpha_2),
      },
      None => self.draw_pixels(image, None),
    }
  }

  fn draw_pixels(
    &mut self,
    image_data: ImageData,
    alpha_data: Option<LumaData>,
  ) -> Result<(), Never> {
    let Ok(interpolation) = image_data.interpolate();
    let Ok(quality) = Self::draw_quality(interpolation);
    let Ok(validated) = Samples::validated(image_data, alpha_data);
    let samples = match validated {
      Some(input) => input,
      None => return Ok(()),
    };
    self.paint_samples(samples, quality)
  }

  fn paint_samples(&mut self, samples: Samples, mut quality: FilterQuality) -> Result<(), Never> {
    let Ok(plan) = samples.plan(self.ctx.transform);
    let (size, transform) = match plan {
      Some(Resampling::Original) => (samples.size, self.ctx.transform),
      Some(Resampling::Downsample(target)) => {
        let Ok(()) = self.adjust_glyph_quality(&mut quality);
        let placement = self.ctx.transform
          * Affine::scale_non_uniform(
            f64::from(samples.size.width) / f64::from(target.width),
            f64::from(samples.size.height) / f64::from(target.height),
          );
        (target, placement)
      }
      None => return Ok(()),
    };
    let Ok(image) = samples.rasterize(size, &self.glyph);

    match image {
      Some((pixmap, offset)) => self.draw_pixmap(pixmap, quality, transform * offset),
      None => Ok(()),
    }
  }

  fn draw_quality(interpolation: Interpolation) -> Result<FilterQuality, Never> {
    Ok(match interpolation {
      Interpolation::Smooth => FilterQuality::Bilinear,
      Interpolation::Nearest => FilterQuality::Nearest,
    })
  }

  fn adjust_glyph_quality(&mut self, quality: &mut FilterQuality) -> Result<(), Never> {
    match self.glyph {
      GlyphContext::Type3 => *quality = FilterQuality::Bicubic,
      GlyphContext::Ordinary => {}
    }

    Ok(())
  }

  fn with_paint_clip(
    &mut self,
    clip: Option<BezPath>,
    fill: FillRule,
    draw: impl FnOnce(&mut Canvas) -> Result<(), Never>,
  ) -> Result<(), Never> {
    match clip {
      Some(path) => {
        let Ok(()) = self.push_clip_path_inner(&path, fill);
        let Ok(()) = draw(&mut self.ctx);
        let Ok(()) = self.ctx.pop_clip();
      }
      None => return draw(&mut self.ctx),
    }

    Ok(())
  }

  fn push_clip_path_inner(&mut self, clip_path: &BezPath, fill: FillRule) -> Result<(), Never> {
    let Ok(rule) = convert_fill_rule(fill);
    self.ctx.push_clip(clip_path, rule)
  }

  fn draw_pixmap(
    &mut self,
    pixmap: Pixmap,
    quality: FilterQuality,
    transform: Affine,
  ) -> Result<(), Never> {
    let Ok(width) = pixmap.width();
    let Ok(height) = pixmap.height();
    self.ctx.transform = transform;
    self.ctx.placement = Affine::IDENTITY;
    self.ctx.brush = Brush::Image {
      pixels: pixmap,
      spread: SpreadMode::Pad,
      quality,
    };
    let rect = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    self.ctx.draw(
      &rect.to_path(0.1),
      Draw::Fill(console_core_path_rasterizer::FillRule::Winding),
    )
  }

  fn draw_stencil(
    &mut self,
    stencil: LumaData,
    paint: &Paint<'_>,
    transform: Affine,
  ) -> Result<(), Never> {
    let displayed = transform
      * Affine::scale_non_uniform(
        <f64 as ::core::convert::From<::core::primitive::f32>>::from(stencil.scale_factors.0),
        <f64 as ::core::convert::From<::core::primitive::f32>>::from(stencil.scale_factors.1),
      );

    match paint {
      Paint::Color(c) => {
        let Ok(rgba) = c.to_rgba();
        let Ok([red, green, blue, alpha]) = rgba.to_rgba8();
        self.solid_stencil(stencil, [red, green, blue, alpha], displayed)
      }
      Paint::Pattern(_) => self.pattern_stencil(stencil, paint, displayed),
    }
  }

  fn solid_stencil(
    &mut self,
    stencil: LumaData,
    [red, green, blue, alpha]: [u8; 4],
    displayed: Affine,
  ) -> Result<(), Never> {
    let rgb_bytes = stencil
      .data
      .iter()
      .flat_map(|_| [red, green, blue])
      .collect();
    let blend_mode = self.ctx.blend;
    let compositing = Compositing::from(
      (alpha, blend_mode) != (255, console_core_path_rasterizer::BlendMode::SourceOver),
    );
    self.ctx.transform = displayed;

    match compositing {
      Compositing::Layered => {
        let paint = PixmapPaint {
          blend_mode,
          opacity: f32::from(alpha) / 255.0,
          ..PixmapPaint::default()
        };
        let Ok(()) = self.ctx.push_layer(paint, None);
      }
      Compositing::Direct => {}
    }

    let rgb_data = ImageData::Rgb(RgbData {
      data: rgb_bytes,
      width: stencil.width,
      height: stencil.height,
      interpolation: stencil.interpolation,
      scale_factors: stencil.scale_factors,
    });
    let Ok(()) = self.draw_image(rgb_data, Some(stencil));

    match compositing {
      Compositing::Layered => {
        let Ok(()) = self.ctx.pop_layer();
      }
      Compositing::Direct => {}
    }

    Ok(())
  }

  fn pattern_stencil(
    &mut self,
    stencil: LumaData,
    paint: &Paint<'_>,
    displayed: Affine,
  ) -> Result<(), Never> {
    let stencil_rect = Rect::new(
      0.0,
      0.0,
      <f64 as ::core::convert::From<::core::primitive::u32>>::from(stencil.width),
      <f64 as ::core::convert::From<::core::primitive::u32>>::from(stencil.height),
    );
    let mask_pix = {
      let Ok(colored) = mask_color(&stencil, 255);
      let rgb_bytes = match colored {
        Some(rgb) => rgb,
        None => return Ok(()),
      };
      let Ok(mut sub_renderer) = Renderer::new(self.ctx.size, self.outlines);
      sub_renderer.ctx.transform = displayed;
      let Ok(()) = sub_renderer.draw_pixels(rgb_bytes, Some(stencil));

      match sub_renderer.ctx.finish() {
        Ok(pixmap) => pixmap,
        Err(error) => return self.ctx.fail(error),
      }
    };
    let Ok(mask) = draw_rendered_mask(&mask_pix, MaskType::Luminosity);
    let style = PixmapPaint {
      blend_mode: self.ctx.blend,
      ..PixmapPaint::default()
    };
    let Ok(()) = self.ctx.push_layer(style, Some(mask));
    self.ctx.transform = displayed;

    let Ok(clip_path) = self.set_paint(paint, &stencil_rect.to_path(0.1), PaintOperation::Stroke);

    let Ok(()) = self.with_paint_clip(clip_path, FillRule::NonZero, |ctx| {
      ctx.draw(
        &stencil_rect.to_path(0.1),
        Draw::Fill(console_core_path_rasterizer::FillRule::Winding),
      )
    });

    let Ok(()) = self.ctx.pop_layer();

    Ok(())
  }

  fn set_paint(
    &mut self,
    paint: &Paint<'_>,
    path: &BezPath,
    operation: PaintOperation,
  ) -> Result<Option<BezPath>, Never> {
    let Ok(prepared) = match paint {
      Paint::Color(color) => {
        let Ok(rgba) = color.to_rgba();
        let Ok([red, green, blue, alpha]) = rgba.to_rgba8();
        Ok(PreparedPaint {
          brush: Brush::Solid({
            let Ok(solid) = Color::from_rgba8(red, green, blue, alpha);
            solid
          }),
          transform: Affine::IDENTITY,
          clip: None,
        })
      }
      Paint::Pattern(pattern) => match pattern.as_ref() {
        Pattern::Shading(pattern_2) => self.shading_paint(pattern_2, path, operation),
        Pattern::Tiling(pattern_3) => self.tiling_paint(pattern_3, operation),
      },
    };
    self.ctx.placement = prepared.transform;
    self.ctx.brush = prepared.brush;

    Ok(prepared.clip)
  }

  fn shading_paint(
    &self,
    pattern: &ShadingPattern,
    path: &BezPath,
    operation: PaintOperation,
  ) -> Result<PreparedPaint, Never> {
    let transform = &self.ctx.transform;
    let mut bbox = (*transform * path.clone()).bounding_box();

    match operation {
      PaintOperation::Stroke => {
        let Ok((x, y)) = x_y_advances(transform);
        let expansion = x.length().max(y.length()) * f64::from(self.ctx.stroke.width);
        bbox = bbox.inflate(expansion, expansion);
      }
      PaintOperation::Fill => {}
    }

    let clipped = bbox.intersect(Rect::new(
      0.0,
      0.0,
      f64::from(self.ctx.size.width),
      f64::from(self.ctx.size.height),
    ));
    let Ok(encoded) = pattern.encode();
    let Ok(texture) = render_shading_texture(clipped, &encoded);
    let clip = pattern.shading.clip_path.clone();

    match texture {
      Some(pixmap) => {
        let placement = Affine::translate((clipped.x0, clipped.y0));
        let Ok(brush) = Brush::tiled(pixmap);

        Ok(PreparedPaint {
          brush,
          transform: transform.inverse() * placement,
          clip,
        })
      }
      None => Ok(PreparedPaint {
        brush: Brush::Solid(Color::TRANSPARENT),
        transform: Affine::IDENTITY,
        clip,
      }),
    }
  }

  fn tiling_paint(
    &mut self,
    pattern: &TilingPattern<'_>,
    operation: PaintOperation,
  ) -> Result<PreparedPaint, Never> {
    let bbox = pattern.bbox;
    let Ok((x, y)) = x_y_advances(&pattern.matrix);
    let Ok(horizontal) = pattern_axis(PatternAxis {
      bounds: PatternPoints(bbox.width()),
      advance: x,
      step: PatternStep(pattern.x_step),
    });
    let Ok(vertical) = pattern_axis(PatternAxis {
      bounds: PatternPoints(bbox.height()),
      advance: y,
      step: PatternStep(pattern.y_step),
    });
    let size = Size {
      width: horizontal.pixels,
      height: vertical.pixels,
    };

    match (size.width, size.height) {
      (0, _) | (_, 0) => {
        return Ok(PreparedPaint {
          brush: Brush::Solid(Color::TRANSPARENT),
          transform: Affine::IDENTITY,
          clip: None,
        });
      }
      _ => {}
    }

    let transform = self.ctx.transform;
    let Ok(mut renderer) = Renderer::new(size, self.outlines);
    renderer.surface = Surface::PatternCell;
    let initial =
      Affine::scale_non_uniform(f64::from(horizontal.scale.0), f64::from(vertical.scale.0))
        * Affine::translate((-bbox.x0, -bbox.y0));
    let Ok(_) = pattern.interpret(&mut renderer, initial, operation);
    let pixmap = match renderer.ctx.finish() {
      Ok(pixels) => pixels,
      Err(error) => {
        let Ok(()) = self.ctx.fail(error);
        return Ok(PreparedPaint {
          brush: Brush::Solid(Color::TRANSPARENT),
          transform: Affine::IDENTITY,
          clip: None,
        });
      }
    };

    let Ok(placement) = tile_placement(initial, horizontal, vertical);
    let Ok(brush) = Brush::tiled(pixmap);

    Ok(PreparedPaint {
      brush,
      transform: transform.inverse() * pattern.matrix * placement.inverse(),
      clip: None,
    })
  }

  fn stroke_path(
    &mut self,
    path: &BezPath,
    transform: Affine,
    paint: &Paint<'_>,
    target: StrokeTarget<'_>,
  ) -> Result<(), Never> {
    self.ctx.transform = transform;
    let Ok(()) = self.set_stroke_properties(target);

    let Ok(clip_path) = self.set_paint(paint, path, PaintOperation::Stroke);

    let Ok(()) = self.with_paint_clip(clip_path, FillRule::NonZero, |ctx| {
      ctx.draw(path, Draw::Stroke)
    });

    Ok(())
  }

  fn fill_path(
    &mut self,
    path: &BezPath,
    transform: Affine,
    paint: &Paint<'_>,
    fill_rule: FillRule,
  ) -> Result<(), Never> {
    let Ok(rule) = convert_fill_rule(fill_rule);

    self.ctx.transform = transform;

    let Ok(clip_path) = self.set_paint(paint, path, PaintOperation::Fill);

    let Ok(()) =
      self.with_paint_clip(clip_path, fill_rule, |ctx| ctx.draw(path, Draw::Fill(rule)));

    Ok(())
  }

  fn fill_glyph<'a>(
    &mut self,
    glyph: &Glyph<'a>,
    transform: Affine,
    glyph_transform: Affine,
    paint: &Paint<'a>,
  ) -> Result<(), Never> {
    match glyph {
      Glyph::Outline(o) => {
        let Ok(base_outline) = self.cached_outline(o);

        let Ok(()) = self.fill_path(
          &base_outline,
          transform * glyph_transform,
          paint,
          FillRule::NonZero,
        );
      }
      Glyph::Type3(s) => {
        self.glyph = GlyphContext::Type3;
        let ::core::result::Result::Ok(()) = s.interpret(self, transform, glyph_transform, paint);
        self.glyph = GlyphContext::Ordinary;
      }
    }

    Ok(())
  }

  fn stroke_glyph<'a>(
    &mut self,
    glyph: &Glyph<'a>,
    placement: GlyphPlacement,
    paint: &Paint<'a>,
    stroke_props: &StrokeProps,
  ) -> Result<(), Never> {
    let GlyphPlacement {
      transform,
      glyph_transform,
    } = placement;

    match glyph {
      Glyph::Outline(o) => {
        let Ok(base_outline) = self.cached_outline(o);

        let Ok(()) = self.stroke_path(
          &(glyph_transform * base_outline),
          transform,
          paint,
          StrokeTarget::Text(stroke_props),
        );
      }
      Glyph::Type3(s) => {
        let ::core::result::Result::Ok(()) = s.interpret(self, transform, glyph_transform, paint);
      }
    }

    Ok(())
  }

  fn cached_outline(
    &mut self,
    glyph: &console_core_portable_document_interpreter::font::OutlineGlyph,
  ) -> Result<BezPath, Never> {
    let Ok(identifier) = glyph.identifier();
    let id = identifier.cache_key();
    let outline = self.outlines.entry(id).or_insert_with(|| {
      let Ok(path) = glyph.outline();

      path
    });

    Ok(outline.clone())
  }

  fn cached_mask(&mut self, mask: Option<SoftMask<'_>>) -> Result<Option<Mask>, Never> {
    let source = match mask {
      Some(value) => value,
      None => return Ok(None),
    };
    self.mask_pixels(&source)
  }

  fn mask_pixels(&mut self, source: &SoftMask<'_>) -> Result<Option<Mask>, Never> {
    let key = source.cache_key();

    match self.soft_mask_cache.get(&key) {
      Some(held) => return Ok(Some(held.clone())),
      None => {}
    }

    match draw_soft_mask(source, self.ctx.size) {
      Ok(raster) => {
        self.soft_mask_cache.insert(key, raster.clone());
        Ok(Some(raster))
      }
      Err(error) => {
        let Ok(()) = self.ctx.fail(error);
        Ok(None)
      }
    }
  }
}

impl<'a> Device<'a> for Renderer<'_> {
  fn draw_image(
    &mut self,
    image: console_core_portable_document_interpreter::Image<'a, '_>,
    transform: Affine,
  ) {
    self.ctx.placement = Affine::IDENTITY;
    self.ctx.coverage = CoverageMode::Binary;

    let Ok(image_width) = image.width();
    let Ok(target_width) = toward_zero_u32(
      (transform * Point::new(f64::from(image_width), 0.0))
        .to_vec2()
        .length()
        .ceil(),
    );
    let Ok(image_height) = image.height();
    let Ok(target_height) = toward_zero_u32(
      (transform * Point::new(0.0, f64::from(image_height)))
        .to_vec2()
        .length()
        .ceil(),
    );

    let target = Some((target_width, target_height));

    match image {
      console_core_portable_document_interpreter::Image::Stencil(stencil) => {
        let Ok(decoded) = stencil.decoded_stencil(target);

        match decoded {
          Some((samples, paint)) => {
            let Ok(()) = self.draw_stencil(samples, paint, transform);
          }
          None => {}
        }
      }
      console_core_portable_document_interpreter::Image::Raster(raster) => {
        let Ok(decoded) = raster.decoded_rgba(target);

        let Ok(()) = self.draw_decoded(decoded, transform);
      }
    }

    self.ctx.coverage = CoverageMode::Antialiased;
  }

  fn push_clip_path(&mut self, clip_path: &ClipPath) {
    let Ok(()) = self.push_clip_path_inner(&clip_path.path, clip_path.fill);
  }

  fn push_transparency_group(
    &mut self,
    opacity: f32,
    mask: Option<SoftMask<'_>>,
    blend_mode: BlendMode,
  ) {
    let Ok(layer_mask) = self.cached_mask(mask);
    let Ok(blend) = convert_blend_mode(blend_mode);
    let paint = PixmapPaint {
      opacity,
      blend_mode: blend,
      ..PixmapPaint::default()
    };
    let Ok(()) = self.ctx.push_layer(paint, layer_mask);
  }

  fn pop_clip_path(&mut self) {
    let Ok(()) = self.ctx.pop_clip();
  }

  fn pop_transparency_group(&mut self) {
    let Ok(()) = self.ctx.pop_layer();
  }

  fn set_soft_mask(&mut self, mask: Option<SoftMask<'_>>) {
    let Ok(current) = self.cached_mask(mask);
    let Ok(()) = self.ctx.set_mask(current);
  }

  fn draw_path(
    &mut self,
    path: &BezPath,
    transform: Affine,
    paint: &Paint<'_>,
    draw_mode: &PathDrawMode,
  ) {
    match draw_mode {
      PathDrawMode::Fill(f) => {
        let Ok(()) = Self::fill_path(self, path, transform, paint, *f);
      }
      PathDrawMode::Stroke(s) => {
        let Ok(()) = Self::stroke_path(self, path, transform, paint, StrokeTarget::Path(s));
      }
    }
  }

  fn draw_rect(
    &mut self,
    rect: &Rect,
    transform: Affine,
    paint: &Paint<'_>,
    draw_mode: &PathDrawMode,
  ) -> Result<(), console_core_never::Never> {
    self.draw_path(&rect.to_path(0.1), transform, paint, draw_mode);
    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit113_function_size",
    expect(
      explicit113_function_size,
      reason = "the interpreter Device trait supplies both transforms and the glyph painting instructions"
    )
  )]
  fn draw_glyph(
    &mut self,
    glyph: &Glyph<'a>,
    transform: Affine,
    glyph_transform: Affine,
    paint: &Paint<'a>,
    draw_mode: &GlyphDrawMode,
  ) {
    match draw_mode {
      GlyphDrawMode::Fill => {
        let Ok(()) = Self::fill_glyph(self, glyph, transform, glyph_transform, paint);
      }
      GlyphDrawMode::Stroke(s) => {
        let Ok(()) = self.stroke_glyph(
          glyph,
          GlyphPlacement {
            transform,
            glyph_transform,
          },
          paint,
          s,
        );
      }
      GlyphDrawMode::Invisible => {}
    }
  }

  fn set_blend_mode(&mut self, blend_mode: BlendMode) {
    let Ok(blend) = convert_blend_mode(blend_mode);
    self.ctx.blend = blend;
  }
}

fn image_area(size: Size<u32>) -> Result<Option<u32>, Never> {
  let count = u64::from(size.width).within_limits_multiply(u64::from(size.height));

  Ok(match count {
    1..=MAX_IMAGE_PIXELS => {
      let Ok(pixels) = fitted(count);

      Some(pixels)
    }
    _ => None,
  })
}

fn mask_color(mask: &LumaData, channel: u8) -> Result<Option<ImageData>, Never> {
  let Ok(area) = image_area(Size {
    width: mask.width,
    height: mask.height,
  });
  let Ok(length) = fitted::<_, u32>(mask.data.len());

  match area {
    Some(_area) => {}
    None => return Ok(None),
  }

  match Equality::from(Some(length) == area) {
    Equality::Equal => {}
    Equality::Unequal => return Ok(None),
  }

  Ok(Some(ImageData::Rgb(RgbData {
    data: mask.data.iter().flat_map(|_| [channel; 3]).collect(),
    width: mask.width,
    height: mask.height,
    interpolation: mask.interpolation,
    scale_factors: mask.scale_factors,
  })))
}

struct PaddedGlyph {
  pixels: Vec<u8>,
  size: Size<u32>,
}

fn padded_glyph(pixels: &[u8], size: Size<u32>) -> Result<Option<PaddedGlyph>, Never> {
  let padded = Size {
    width: size.width.within_limits_add(4),
    height: size.height.within_limits_add(4),
  };
  let Ok(area) = image_area(padded);

  match area {
    Some(_area) => {}
    None => return Ok(None),
  }

  let Ok(row_bytes) = index(size.width.within_limits_multiply(4));
  let first_row = match pixels.get(..row_bytes) {
    Some(row) => row,
    None => return Ok(None),
  };
  let mut output = Vec::new();
  let Ok(()) = pad_edge(&mut output, first_row);

  for row in pixels.chunks_exact(row_bytes.max(1)) {
    output.extend([0; 8]);
    output.extend_from_slice(row);
    output.extend([0; 8]);
  }

  let Ok(()) = pad_edge(&mut output, first_row);

  Ok(Some(PaddedGlyph {
    pixels: output,
    size: padded,
  }))
}

fn pad_edge(output: &mut Vec<u8>, row: &[u8]) -> Result<(), Never> {
  for _ in 0..2 {
    output.extend([0; 16]);
    output.extend(row.iter().map(|_| 0));
  }

  Ok(())
}

fn render_shading_texture(
  bounds: Rect,
  shading: &EncodedShadingPattern,
) -> Result<Option<Pixmap>, Never> {
  let Ok(span_width) = nearest_f32_from_f64(bounds.width());
  let Ok(span_height) = nearest_f32_from_f64(bounds.height());
  let Ok(width) = toward_zero_u16(f64::from(span_width.max(1.0).ceil()));
  let Ok(height) = toward_zero_u16(f64::from(span_height.max(1.0).ceil()));
  let Ok(area) = image_area(Size {
    width: u32::from(width),
    height: u32::from(height),
  });

  match area {
    Some(_nonempty) => {}
    None => return Ok(None),
  }

  let Ok(allocated) = Pixmap::new(u32::from(width), u32::from(height));
  let mut texture = match allocated {
    Some(value) => value,
    None => return Ok(None),
  };
  let Ok(()) = shade(&mut texture, shading, bounds);
  Ok(Some(texture))
}

fn shade(
  texture: &mut Pixmap,
  shading: &EncodedShadingPattern,
  bounds: Rect,
) -> Result<(), Never> {
  let Ok((x_advance, y_advance)) = x_y_advances(&shading.base_transform);
  let Ok(width) = texture.width();
  let Ok(pixels) = texture.pixels_mut();
  let Ok(row_width) = index(width);
  let mut start_point =
    shading.base_transform * Affine::translate((0.5, 0.5)) * Point::new(bounds.x0, bounds.y0);

  for row in pixels.chunks_exact_mut(row_width.max(1)) {
    let mut point = start_point;

    for output in row {
      let Ok(sample) = shading.sample(point);
      let Ok(pixel) = render_pixel(sample);
      *output = pixel;
      point += x_advance;
    }

    start_point += y_advance;
  }

  Ok(())
}

fn render_pixel(
  sample: [f32; 4],
) -> Result<console_core_path_rasterizer::PremultipliedColorU8, Never> {
  let [r, g, b, a] = sample.map(|channel| channel.clamp(0.0, 1.0));
  let Ok(candidate) = Color::from_rgba(r, g, b, a);
  let color = match candidate {
    Some(valid) => valid,
    None => Color::TRANSPARENT,
  };
  let Ok(pixel) = color.premultiply();
  pixel.to_color_u8()
}

struct PreparedPaint {
  brush: Brush,
  transform: Affine,
  clip: Option<BezPath>,
}

#[doc = "Space between repeats of a tiling pattern, in pattern-space points."]
#[derive(Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the wrapped float is a signed distance between pattern cells in PDF points"
  )
)]
pub struct PatternStep(#[doc = "The signed distance in points."] pub f32);

#[doc = "A tiling cell scale and its maximum image extent in device pixels."]
pub struct TileCell {
  #[doc = "Device pixels per pattern point."]
  pub scale: ScaleFactor,
  #[doc = "The signed spacing between cells in pattern points."]
  pub step: PatternStep,
  #[doc = "Maximum supported side length of the tile image, in pixels."]
  pub maximum_pixels: u16,
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the wrapped float measures a pattern-space extent in PDF points"
  )
)]
struct PatternPoints(f64);

struct PatternAxis {
  bounds: PatternPoints,
  advance: Vec2,
  step: PatternStep,
}

struct RasterAxis {
  scale: ScaleFactor,
  stride: crate::ViewOffset,
  scaled: crate::ViewOffset,
  pixels: u16,
}

fn tile_placement(
  mut initial: Affine,
  horizontal: RasterAxis,
  vertical: RasterAxis,
) -> Result<Affine, Never> {
  match ::core::cmp::PartialOrd::partial_cmp(&(horizontal.stride.0), &(0.0)) {
    Some(::core::cmp::Ordering::Less) => {
      initial *= Affine::new([-1.0, 0.0, 0.0, 1.0, f64::from(horizontal.scaled.0), 0.0])
    }
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
  }

  match ::core::cmp::PartialOrd::partial_cmp(&(vertical.stride.0), &(0.0)) {
    Some(::core::cmp::Ordering::Less) => {
      initial *= Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, f64::from(vertical.scaled.0)])
    }
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
  }

  Ok(initial)
}

fn pattern_axis(axis: PatternAxis) -> Result<RasterAxis, Never> {
  const MAXIMUM: u16 = 3000;
  let Ok(span) = nearest_f32_from_f64(axis.bounds.0);
  let Ok(advance) = nearest_f32_from_f64(axis.advance.length());
  let minimum_scale = 1.0 / span;
  let maximum_scale = f32::from(MAXIMUM) / span;
  let scale = ScaleFactor(advance.max(minimum_scale).min(maximum_scale));
  let Ok(scale_2) = tiling_cell_scale(TileCell {
    scale,
    step: axis.step,
    maximum_pixels: MAXIMUM,
  });
  let stride = crate::ViewOffset(scale_2.0 * axis.step.0);
  let scaled = crate::ViewOffset(span * scale_2.0);
  let Ok(pixels) = whole_u16(f64::from(stride.0.abs()));

  Ok(RasterAxis {
    scale: scale_2,
    stride,
    scaled,
    pixels,
  })
}

fn draw_soft_mask(mask: &SoftMask<'_>, size: Size<u16>) -> Result<Mask, RenderError> {
  let mut outlines = HashMap::new();
  let Ok(mut renderer) = Renderer::new(size, &mut outlines);
  let Ok(background_color) = mask.background_color();
  let Ok(bg_color) = background_color.to_rgba();
  let Ok(rgba8) = bg_color.to_rgba8();
  let compositing = Compositing::from(rgba8 != [0, 0, 0, 255]);

  match compositing {
    Compositing::Layered => {
      let [r, g, b, a] = rgba8;
      let Ok(color) = Color::from_rgba8(r, g, b, a);
      let Ok(()) = renderer.ctx.clear(color);
      let Ok(()) = renderer.ctx.push_layer(PixmapPaint::default(), None);
    }
    Compositing::Direct => {}
  }

  let ::core::result::Result::Ok(()) = mask.interpret(&mut renderer);

  match compositing {
    Compositing::Layered => {
      let Ok(()) = renderer.ctx.pop_layer();
    }
    Compositing::Direct => {}
  }

  let pix = renderer.ctx.finish()?;
  let Ok(mask_type) = mask.mask_type();
  let Ok(mut rendered_mask) = draw_rendered_mask(&pix, mask_type);

  let Ok(()) = draw_transfer_function(mask, &mut rendered_mask);

  Ok(rendered_mask)
}

fn draw_rendered_mask(pix: &Pixmap, mask_type: MaskType) -> Result<Mask, Never> {
  let Ok(view) = pix.as_ref();
  let channel = match mask_type {
    MaskType::Luminosity => console_core_path_rasterizer::MaskType::Luminance,
    MaskType::Alpha => console_core_path_rasterizer::MaskType::Alpha,
  };
  Mask::from_pixmap(view, channel)
}

fn draw_transfer_function(mask: &SoftMask<'_>, rendered_mask: &mut Mask) -> Result<(), Never> {
  let Ok(mask_transfer_function) = mask.transfer_function();

  match mask_transfer_function {
    Some(transfer_function) => {
      let Ok(values) = rendered_mask.data_mut();

      for value in values {
        let Ok(apply) = transfer_function.apply(f32::from(*value) / 255.0);
        let Ok(sample) = toward_zero_u8(f64::from(apply * 255.0 + 0.5));
        *value = sample;
      }
    }
    ::core::option::Option::None => {}
  }

  Ok(())
}

fn max_factor(transform: &Affine) -> Result<ScaleFactor, Never> {
  let Ok((x, y)) = x_y_advances(transform);
  let Ok(scale) = nearest_f32_from_f64(x.length().max(y.length()));

  Ok(ScaleFactor(scale))
}

fn x_y_advances(transform: &Affine) -> Result<(Vec2, Vec2), Never> {
  let [xx, xy, yx, yy, _, _] = transform.as_coeffs();
  let linear = Affine::new([xx, xy, yx, yy, 0.0, 0.0]);
  let x = linear * Point::new(1.0, 0.0);
  let y = linear * Point::new(0.0, 1.0);

  Ok((x.to_vec2(), y.to_vec2()))
}

fn convert_fill_rule(
  fill_rule: FillRule,
) -> Result<console_core_path_rasterizer::FillRule, Never> {
  Ok(match fill_rule {
    FillRule::NonZero => console_core_path_rasterizer::FillRule::Winding,
    FillRule::EvenOdd => console_core_path_rasterizer::FillRule::EvenOdd,
  })
}

#[cfg_attr(
  dylint_lib = "explicit113_function_size",
  expect(
    explicit113_function_size,
    reason = "each PDF blend mode has one corresponding rasterizer operation in this exhaustive conversion"
  )
)]
fn convert_blend_mode(
  blend_mode: BlendMode,
) -> Result<console_core_path_rasterizer::BlendMode, Never> {
  let mix = match blend_mode {
    BlendMode::Normal => console_core_path_rasterizer::BlendMode::SourceOver,
    BlendMode::Multiply => console_core_path_rasterizer::BlendMode::Multiply,
    BlendMode::Screen => console_core_path_rasterizer::BlendMode::Screen,
    BlendMode::Overlay => console_core_path_rasterizer::BlendMode::Overlay,
    BlendMode::Darken => console_core_path_rasterizer::BlendMode::Darken,
    BlendMode::Lighten => console_core_path_rasterizer::BlendMode::Lighten,
    BlendMode::ColorDodge => console_core_path_rasterizer::BlendMode::ColorDodge,
    BlendMode::ColorBurn => console_core_path_rasterizer::BlendMode::ColorBurn,
    BlendMode::HardLight => console_core_path_rasterizer::BlendMode::HardLight,
    BlendMode::SoftLight => console_core_path_rasterizer::BlendMode::SoftLight,
    BlendMode::Difference => console_core_path_rasterizer::BlendMode::Difference,
    BlendMode::Exclusion => console_core_path_rasterizer::BlendMode::Exclusion,
    BlendMode::Hue => console_core_path_rasterizer::BlendMode::Hue,
    BlendMode::Saturation => console_core_path_rasterizer::BlendMode::Saturation,
    BlendMode::Color => console_core_path_rasterizer::BlendMode::Color,
    BlendMode::Luminosity => console_core_path_rasterizer::BlendMode::Luminosity,
  };

  Ok(mix)
}

#[doc = "Lower the render scale of a tiling cell to fit its image limit without changing the geometry of the repeat."]
pub fn tiling_cell_scale(cell: TileCell) -> Result<ScaleFactor, Never> {
  let step = cell.step.0.abs();
  let cap = f32::from(cell.maximum_pixels);

  Ok(
    match (
      step.is_finite(),
      step.partial_cmp(&0.0),
      (cell.scale.0 * step).partial_cmp(&cap),
    ) {
      (true, Some(Ordering::Greater), Some(Ordering::Greater)) => ScaleFactor(cap / step),
      _ => cell.scale,
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn grayscale_samples_are_premultiplied_once_after_resizing()
  -> Result<(), Box<dyn std::error::Error>> {
    let row = |data| LumaData {
      data,
      width: 2,
      height: 1,
      interpolation: Interpolation::Smooth,
      scale_factors: (1.0, 1.0),
    };
    let Ok(validated) = Samples::validated(
      ImageData::Luma(row(vec![200, 200])),
      Some(row(vec![128, 128])),
    );
    let samples = validated.ok_or("invalid samples")?;
    let Ok(rendered) = samples.rasterize(
      Size {
        width: 1,
        height: 1,
      },
      &GlyphContext::Ordinary,
    );
    let (image, _) = rendered.ok_or("missing image")?;
    let Ok(data) = image.data();
    assert_eq!(data, [100, 100, 100, 128]);
    let Ok(truncated) =
      Samples::validated(ImageData::Luma(row(vec![200, 200])), Some(row(vec![128])));
    assert!(truncated.is_none());
    Ok(())
  }
}
