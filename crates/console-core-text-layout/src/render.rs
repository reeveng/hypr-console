use crate::{Color, DecorationSpan, LayoutRun, PhysicalGlyph, UnderlineStyle};
use crate::{FontSystem, GlyphCache};

use console_core_arithmetic::WithinLimitsAdd;

pub trait Renderer {
  fn rectangle(&mut self, x: i32, y: i32, w: u32, h: u32, color: Color);

  fn glyph(&mut self, physical_glyph: PhysicalGlyph, color: Color);
}

pub fn render_decoration<R: Renderer>(
  renderer: &mut R,
  run: &LayoutRun,
  default_color: Color,
) -> Result<(), console_core_never::Never> {
  {
    for span in run.decorations {
      let Ok(()) = draw_decoration_span(renderer, run, span, default_color);
    }

    Ok(())
  }
}

fn draw_decoration_span<R: Renderer>(
  renderer: &mut R,
  run: &LayoutRun,
  span: &DecorationSpan,
  default_color: Color,
) -> Result<(), console_core_never::Never> {
  {
    let Ok(glyphs) = span_glyphs(run, span);

    match glyphs {
      Some(glyphs_2) => draw_nonempty_span(SpanDraw {
        renderer,
        run,
        span,
        default_color,
        glyphs: glyphs_2,
      }),
      None => Ok(()),
    }
  }
}

fn span_glyphs<'a>(
  run: &'a LayoutRun,
  span: &DecorationSpan,
) -> Result<Option<&'a [crate::LayoutGlyph]>, console_core_never::Never> {
  Ok(match (run.glyphs).get({
    let core::ops::Range { start, end } = span.glyph_range.clone();
    (match console_core_number_conversion::index(start) {
      Ok(position) => position,
    })..(match console_core_number_conversion::index(end) {
      Ok(position) => position,
    })
  }) {
    Some(value) => match value.len() {
      0 => None,
      1.. => Some(value),
    },
    None => None,
  })
}

struct SpanDraw<'a, R> {
  renderer: &'a mut R,
  run: &'a LayoutRun<'a>,
  span: &'a DecorationSpan,
  default_color: Color,
  glyphs: &'a [crate::LayoutGlyph],
}

fn draw_nonempty_span<R: Renderer>(
  draw: SpanDraw<'_, R>,
) -> Result<(), console_core_never::Never> {
  let Ok(bounds) = decoration_bounds(draw.glyphs);
  let width = bounds.width.0;

  match ::core::cmp::PartialOrd::partial_cmp(&(width), &(0.0)) {
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => Ok(()),
    Some(::core::cmp::Ordering::Greater) | None => draw_span_lines(draw, bounds),
  }
}

struct DecorationBounds {
  x_start: crate::HorizontalPosition,
  width: crate::UsedWidth,
}

fn decoration_bounds(
  glyphs: &[crate::LayoutGlyph],
) -> Result<DecorationBounds, console_core_never::Never> {
  let mut x_min = f32::INFINITY;
  let mut x_max = f32::NEG_INFINITY;

  for g in glyphs {
    x_min = x_min.min(g.x);
    x_max = x_max.max(g.x + g.w);
  }

  Ok(DecorationBounds {
    x_start: crate::HorizontalPosition(x_min),
    width: crate::UsedWidth(x_max - x_min),
  })
}

fn draw_span_lines<R: Renderer>(
  draw: SpanDraw<'_, R>,
  DecorationBounds { x_start, width }: DecorationBounds,
) -> Result<(), console_core_never::Never> {
  let Ok(w) = console_core_number_conversion::toward_zero_u32(f64::from(width.0));

  match w {
    0 => Ok(()),
    _ => draw_visible_lines(LineDraw {
      renderer: draw.renderer,
      run: draw.run,
      span: draw.span,
      default_color: draw.default_color,
      x_start,
      w,
    }),
  }
}

struct LineDraw<'a, R> {
  renderer: &'a mut R,
  run: &'a LayoutRun<'a>,
  span: &'a DecorationSpan,
  default_color: Color,
  x_start: crate::HorizontalPosition,
  w: u32,
}

fn draw_visible_lines<R: Renderer>(
  mut draw: LineDraw<'_, R>,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = draw_underline(&mut draw);
  let Ok(()) = draw_strikethrough(&mut draw);

  draw_overline(&mut draw)
}

fn decoration_color(
  primary: Option<Color>,
  span: Option<Color>,
  default_color: Color,
) -> Result<Color, console_core_never::Never> {
  Ok(match primary.or(span) {
    Some(present) => present,
    None => default_color,
  })
}

fn pixel(
  crate::SubpixelPosition(value): crate::SubpixelPosition,
) -> Result<i32, console_core_never::Never> {
  console_core_number_conversion::toward_zero_i32(f64::from(value))
}

fn pixels(crate::LineHeight(value): crate::LineHeight) -> Result<u32, console_core_never::Never> {
  console_core_number_conversion::toward_zero_u32(f64::from(value))
}

fn draw_underline<R: Renderer>(
  draw: &mut LineDraw<'_, R>,
) -> Result<(), console_core_never::Never> {
  let deco = &draw.span.data;
  let td = &deco.text_decoration;

  match td.underline {
    UnderlineStyle::None => Ok(()),
    UnderlineStyle::Single | UnderlineStyle::Double => draw_underline_style(draw, td.underline),
  }
}

fn draw_underline_style<R: Renderer>(
  draw: &mut LineDraw<'_, R>,
  style: UnderlineStyle,
) -> Result<(), console_core_never::Never> {
  let deco = &draw.span.data;
  let td = &deco.text_decoration;
  let Ok(color) = decoration_color(
    td.underline_color_opt,
    draw.span.color_opt,
    draw.default_color,
  );
  let thickness = (deco.underline_metrics.thickness * draw.span.font_size)
    .max(1.0)
    .ceil();
  let y = draw.run.line_y - deco.underline_metrics.offset * draw.span.font_size;
  let Ok(x) = pixel(crate::SubpixelPosition(draw.x_start.0));
  let Ok(top) = pixel(crate::SubpixelPosition(y));
  let Ok(thick) = pixels(crate::LineHeight(thickness));
  draw.renderer.rectangle(x, top, draw.w, thick, color);

  match style {
    UnderlineStyle::Double => {
      let Ok(second) = pixel(crate::SubpixelPosition(y + thickness + thickness));
      draw.renderer.rectangle(x, second, draw.w, thick, color);

      Ok(())
    }
    UnderlineStyle::None | UnderlineStyle::Single => Ok(()),
  }
}

fn draw_strikethrough<R: Renderer>(
  draw: &mut LineDraw<'_, R>,
) -> Result<(), console_core_never::Never> {
  let deco = &draw.span.data;
  let td = &deco.text_decoration;

  match td.strikethrough {
    crate::DecorationLine::Visible => {
      let Ok(color) = decoration_color(
        td.strikethrough_color_opt,
        draw.span.color_opt,
        draw.default_color,
      );
      let thickness = (deco.strikethrough_metrics.thickness * draw.span.font_size)
        .max(1.0)
        .ceil();
      let y = draw.run.line_y - deco.strikethrough_metrics.offset * draw.span.font_size;
      let Ok(x) = pixel(crate::SubpixelPosition(draw.x_start.0));
      let Ok(top) = pixel(crate::SubpixelPosition(y));
      let Ok(thick) = pixels(crate::LineHeight(thickness));
      draw.renderer.rectangle(x, top, draw.w, thick, color);

      Ok(())
    }
    crate::DecorationLine::Hidden => Ok(()),
  }
}

fn draw_overline<R: Renderer>(
  draw: &mut LineDraw<'_, R>,
) -> Result<(), console_core_never::Never> {
  let deco = &draw.span.data;
  let td = &deco.text_decoration;

  match td.overline {
    crate::DecorationLine::Visible => {
      let Ok(color) = decoration_color(
        td.overline_color_opt,
        draw.span.color_opt,
        draw.default_color,
      );
      let thickness = (deco.underline_metrics.thickness * draw.span.font_size)
        .max(1.0)
        .ceil();
      let y = (draw.run.line_y - deco.ascent * draw.span.font_size).max(draw.run.line_top);
      let Ok(x) = pixel(crate::SubpixelPosition(draw.x_start.0));
      let Ok(top) = pixel(crate::SubpixelPosition(y));
      let Ok(thick) = pixels(crate::LineHeight(thickness));
      draw.renderer.rectangle(x, top, draw.w, thick, color);

      Ok(())
    }
    crate::DecorationLine::Hidden => Ok(()),
  }
}

#[derive(Debug)]
pub struct LegacyRenderer<'a, State, F: FnMut(&mut State, i32, i32, u32, u32, Color)> {
  pub font_system: &'a mut FontSystem,
  pub cache: &'a mut GlyphCache,
  pub state: &'a mut State,
  pub callback: F,
}

impl<'a, State, F: FnMut(&mut State, i32, i32, u32, u32, Color)> Renderer
  for LegacyRenderer<'a, State, F>
{
  fn rectangle(&mut self, x: i32, y: i32, w: u32, h: u32, color: Color) {
    (self.callback)(self.state, x, y, w, h, color);
  }

  fn glyph(&mut self, physical_glyph: PhysicalGlyph, color: Color) {
    let Ok(()) = self.cache.with_pixels(crate::glyphs::PixelRequest {
      font_system: self.font_system,
      cache_key: physical_glyph.cache_key,
      base: color,
      state: &mut (&mut self.callback, &mut *self.state),
      each: |state: &mut (&mut F, &mut State), x, y, pixel_color| {
        (state.0)(
          state.1,
          i32::within_limits_add(physical_glyph.x, x),
          i32::within_limits_add(physical_glyph.y, y),
          1,
          1,
          pixel_color,
        );
      },
    });
  }
}
