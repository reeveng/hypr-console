//! Layout and interaction for native Console screens.
//!
//! A canvas records logical shapes and input targets from the same placement.
//! `console-draw-painting` rasterizes the shapes, and `console-draw-surface`
//! presents the pixels on a Wayland surface.
//! Scroll viewports clip drawing and pointer input while keeping controls in
//! the keyboard tab order. `Targets::focus_scroll` gives the offset that
//! brings a keyboard target into its viewport.

use console_core_arithmetic::{WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use std::cmp::Ordering;

use console_core_color::Oklch;
use console_core_color::palette::Wearing;
use console_core_fonts::{EM, ICONS, LETTERS, MONOSPACED, SERIF};
use console_core_geometry::{Bounds, Containment, CropMinimum, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_shapes::{
  Clip, Cropped, Edge, Font, Panel, Picture, Pixels, Round, Shape, Text, Weight, hover_indicator,
};
use console_draw_painting::{Lines, Run, at_most, measure_text};
use console_draw_surface::{PointerCursor, Surface, SurfaceError, Visible};

use crate::scrollbar::Viewport;

pub type Area = Rectangle<i32>;

pub trait AreaLayout: Sized {
  fn right(self) -> std::result::Result<i32, Never>;

  fn bottom(self) -> std::result::Result<i32, Never>;

  fn pixel_size(self) -> std::result::Result<Size<u32>, Never>;

  fn contains_point(self, point: Point<f64>) -> Result<Containment, Never>;

  fn inside(self, other: Self) -> std::result::Result<Option<Self>, Never>;
}

impl AreaLayout for Area {
  fn right(self) -> std::result::Result<i32, Never> {
    Ok(i32::wrapping_add(self.origin.x, self.size.width))
  }

  fn bottom(self) -> std::result::Result<i32, Never> {
    Ok(i32::wrapping_add(self.origin.y, self.size.height))
  }

  fn pixel_size(self) -> std::result::Result<Size<u32>, Never> {
    Ok(Size {
      width: i32::cast_unsigned(self.size.width.max(0)),
      height: i32::cast_unsigned(self.size.height.max(0)),
    })
  }

  fn contains_point(self, point: Point<f64>) -> Result<Containment, Never> {
    let Ok(right) = self.right();
    let Ok(bottom) = self.bottom();
    let bounds = Bounds {
      x0: f64::from(self.origin.x),
      y0: f64::from(self.origin.y),
      x1: f64::from(right),
      y1: f64::from(bottom),
    };
    bounds.contains(point)
  }

  fn inside(self, other: Self) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let (x, y) = (
      self.origin.x.max(other.origin.x),
      self.origin.y.max(other.origin.y),
    );
    let Ok(right) = self.right();
    let Ok(other_right) = other.right();
    let (w, h) = (
      i32::wrapping_sub(right.min(other_right), x),
      i32::wrapping_sub(
        ({
          let Ok(explicit_value) = self.bottom();
          explicit_value
        })
        .min({
          let Ok(explicit_value) = other.bottom();
          explicit_value
        }),
        y,
      ),
    );

    Ok(
      [w, h]
        .into_iter()
        .all(|component| component > 0)
        .then_some(Area {
          origin: Point { x, y },
          size: Size {
            width: w,
            height: h,
          },
        }),
    )
  }
}

pub enum FocusDirection {
  Next,
  Previous,
}

pub struct Targets<A> {
  entries: Vec<Target<A>>,
}

struct Target<A> {
  action: A,
  visible: Option<Area>,
  scroll: Option<i32>,
}

impl<A> Default for Targets<A> {
  fn default() -> Self {
    Self {
      entries: Vec::new(),
    }
  }
}

impl<A: Copy + PartialEq> Targets<A> {
  pub fn add(&mut self, area: Area, action: A) -> Result<(), Never> {
    self.entries.push(Target {
      action,
      visible: Some(area),
      scroll: None,
    });
    Ok(())
  }

  fn add_scrolled(&mut self, area: Area, action: A, view: Viewport) -> Result<(), Never> {
    let Ok(visible) = area.inside(view.area);
    let Ok(scroll) = view.reveal(area);

    match scroll {
      Some(offset) => self.entries.push(Target {
        action,
        visible,
        scroll: Some(offset),
      }),
      None => {}
    }

    Ok(())
  }

  pub fn clear(&mut self) -> Result<(), Never> {
    self.entries.clear();
    Ok(())
  }

  pub fn action(&self, point: Point<f64>) -> Result<Option<A>, Never> {
    let Ok(hit) = self.hit(point);

    Ok(hit.map(|(_, action)| action))
  }

  pub fn hit(&self, point: Point<f64>) -> Result<Option<(Area, A)>, Never> {
    Ok(self.entries.iter().rev().find_map(|target| {
      target.visible.and_then(|area| {
        let Ok(containment) = area.contains_point(point);

        match containment {
          Containment::Inside => Some((area, target.action)),
          Containment::Outside => None,
        }
      })
    }))
  }

  pub fn under_pointer(&self, surface: &Surface) -> Result<Option<(Area, A)>, Never> {
    let Ok(position) = surface.pointer_position();

    match position {
      Some(point) => self.hit(point),
      None => Ok(None),
    }
  }

  pub fn area_of(&self, action: A) -> Result<Option<Area>, Never> {
    Ok(
      self
        .entries
        .iter()
        .reject(|target| target.action != action)
        .find_map(|target| target.visible),
    )
  }

  pub fn focus_scroll(&self, action: A) -> Result<Option<i32>, Never> {
    let matching = self.entries.iter().find(|target| target.action == action);

    Ok(matching.and_then(|target| target.scroll))
  }

  pub fn tab(&self, focused: Option<A>, direction: FocusDirection) -> Result<Option<A>, Never> {
    self.tab_where(focused, direction, Some)
  }

  pub fn tab_where(
    &self,
    focused: Option<A>,
    direction: FocusDirection,
    include: impl Fn(A) -> Option<A>,
  ) -> Result<Option<A>, Never> {
    let candidates = || {
      self
        .entries
        .iter()
        .map(|target| target.action)
        .flat_map(&include)
    };
    let mut actions = candidates();
    Ok(match direction {
      FocusDirection::Next => {
        match focused {
          Some(action) => {
            let _matched = actions.find(|present| *present == action);
          }
          None => {}
        }

        actions.next().or_else(|| candidates().next())
      }
      FocusDirection::Previous => actions
        .take_while(|action| Some(*action) != focused)
        .last()
        .or_else(|| candidates().last()),
    })
  }
}

pub struct Frame<A> {
  pub shapes: Vec<Shape>,
  pub max_scroll: i32,
  pub scrollbar: Option<crate::scrollbar::Scrollbar>,
  pub targets: Targets<A>,
  hover_colors: Option<(Oklch, Oklch)>,
  background_end: u64,
}

impl<A> Default for Frame<A> {
  fn default() -> Self {
    Self {
      shapes: Vec::new(),
      max_scroll: 0,
      scrollbar: None,
      targets: Targets::default(),
      hover_colors: None,
      background_end: 0,
    }
  }
}

impl<A> Frame<A> {
  pub fn cache_background(&mut self) -> Result<(), Never> {
    let Ok(boundary) = console_core_number_conversion::fixed_index(self.shapes.len());
    self.background_end = boundary;

    Ok(())
  }

  pub fn add_scrollbar(
    &mut self,
    area: Area,
    scroll: i32,
    colors: &Wearing,
  ) -> Result<(), Never> {
    use crate::scrollbar::{Scrollbar, Viewport};

    let Ok(bar) = Scrollbar::new(Viewport {
      area,
      scroll,
      maximum: self.max_scroll,
    });

    match bar {
      Some(scrollbar) => {
        let Ok(()) = scrollbar.paint(&mut self.shapes, colors);
      }
      None => {}
    }

    self.scrollbar = bar;
    Ok(())
  }
}

impl<A: Copy + PartialEq> Frame<A> {
  pub fn paint(&self, surface: &mut Surface, room: Size<u32>) -> Result<(), SurfaceError> {
    let Ok(hover) = self.hover(surface);
    surface.perform(Surface::redraw(|pixels, device, _| {
      let size = console_draw_painting::Frame {
        device,
        points: room,
      };

      paint_frame(pixels, size, &self.shapes, hover.as_ref())
    }))
  }

  pub fn paint_retained(
    &self,
    surface: &mut Surface,
    room: Size<u32>,
    cache: &mut PaintCache,
  ) -> Result<Visible, SurfaceError> {
    let Ok(logical) = surface.logical();
    let configured = match logical {
      Some(size) => size,
      None => return Ok(Visible::NotYet),
    };
    let Ok(scale) = surface.scale();
    let Ok(device) = scale.device(configured);
    let frame = console_draw_painting::Frame {
      device,
      points: room,
    };
    let mut pixels = self
      .render_cached(frame, cache)
      .map_err(SurfaceError::Memory)?;
    let Ok(hover) = self.hover(surface);

    paint_hover(&mut pixels, frame, hover.as_ref()).map_err(SurfaceError::Memory)?;

    surface.perform(Surface::draw_retained(move |retained, size| {
      retained.replace(size, pixels)
    }))
  }

  pub fn render_cached(
    &self,
    frame: console_draw_painting::Frame,
    cache: &mut PaintCache,
  ) -> std::io::Result<Vec<u8>> {
    let Ok(boundary) = index(self.background_end);
    let layers = self
      .shapes
      .split_at_checked(boundary)
      .reject(|(backdrop, _)| match *backdrop {
        [] => true,
        _ => backdrop.iter().any(|shape| matches!(shape, Shape::Clip(_))),
      });

    match layers {
      Some((background, foreground)) => {
        Self::render_foreground(frame, cache, background, foreground)
      }
      None => self.render_uncached(frame),
    }
  }

  fn render_uncached(&self, frame: console_draw_painting::Frame) -> std::io::Result<Vec<u8>> {
    let mut pixels = blank_pixels(frame.device)?;
    console_draw_painting::onto(&mut pixels, frame, &self.shapes)
      .map_err(std::io::Error::other)?;
    Ok(pixels)
  }

  fn render_foreground(
    frame: console_draw_painting::Frame,
    cache: &mut PaintCache,
    background: &[Shape],
    foreground: &[Shape],
  ) -> std::io::Result<Vec<u8>> {
    let raster = cache.background(frame, background)?;
    let mut pixels = Vec::new();
    pixels
      .try_reserve_exact(raster.len())
      .map_err(std::io::Error::other)?;
    pixels.extend_from_slice(raster);
    console_draw_painting::over(&mut pixels, frame, foreground).map_err(std::io::Error::other)?;

    Ok(pixels)
  }

  fn hover(&self, surface: &mut Surface) -> Result<Option<[Shape; 2]>, Never> {
    let Ok(target) = self.targets.under_pointer(surface);
    let cursor = target.map_or(PointerCursor::Default, |(_, _)| PointerCursor::Hand);
    let Ok(()) = surface.set_pointer_cursor(cursor);
    let hover = match (target, self.hover_colors) {
      (Some((area, _)), Some(colors)) => {
        let Ok(size) = area.pixel_size();
        let Ok(indicator) = hover_indicator(area.origin, size, colors);

        Some(indicator)
      }
      (None, _) | (_, None) => None,
    };

    Ok(hover)
  }
}

#[derive(Default)]
pub struct PaintCache {
  background: Option<PaintedBackground>,
}

struct PaintedBackground {
  frame: console_draw_painting::Frame,
  shapes: Vec<Shape>,
  pixels: Vec<u8>,
}

impl PaintCache {
  fn background(
    &mut self,
    frame: console_draw_painting::Frame,
    shapes: &[Shape],
  ) -> std::io::Result<&[u8]> {
    let matching = self
      .background
      .take()
      .reject(|painted| (&painted.frame, painted.shapes.as_slice()) != (&frame, shapes));
    let painting = match matching {
      Some(painted) => painted,
      None => {
        let mut pixels = blank_pixels(frame.device)?;
        console_draw_painting::onto(&mut pixels, frame, shapes).map_err(std::io::Error::other)?;
        PaintedBackground {
          frame,
          shapes: shapes.to_vec(),
          pixels,
        }
      }
    };
    let cached = self.background.insert(painting);

    Ok(&cached.pixels)
  }
}

fn paint_hover(
  pixels: &mut [u8],
  frame: console_draw_painting::Frame,
  hover: Option<&[Shape; 2]>,
) -> std::io::Result<()> {
  match hover {
    Some(indicator) => {
      console_draw_painting::over(pixels, frame, indicator).map_err(std::io::Error::other)
    }
    None => Ok(()),
  }
}

fn blank_pixels(size: Size<u32>) -> std::io::Result<Vec<u8>> {
  const MAX_WAYLAND_BUFFER_BYTES: u64 = 2_147_483_647;
  let count = u64::from(size.width)
    .within_limits_multiply(u64::from(size.height))
    .within_limits_multiply(4);

  match count.cmp(&MAX_WAYLAND_BUFFER_BYTES) {
    Ordering::Greater => {
      return Err(std::io::Error::other(
        "the Wayland frame exceeds the shared buffer size",
      ));
    }
    Ordering::Less | Ordering::Equal => {}
  }

  let Ok(bytes) = index(count);
  let mut pixels = Vec::new();
  pixels
    .try_reserve_exact(bytes.min(2_147_483_647))
    .map_err(std::io::Error::other)?;
  pixels.resize(bytes.min(2_147_483_647), 0);

  Ok(pixels)
}

fn paint_frame(
  pixels: &mut [u8],
  size: console_draw_painting::Frame,
  shapes: &[Shape],
  hover: Option<&[Shape; 2]>,
) -> Result<(), Never> {
  let painted = console_draw_painting::onto(pixels, size, shapes);

  let after_hover = match painted {
    Ok(()) => match hover {
      Some(indicator) => console_draw_painting::over(pixels, size, indicator),
      None => Ok(()),
    },
    Err(fault) => Err(fault),
  };

  paint_after_hover(after_hover)
}

fn paint_after_hover(
  after_hover: Result<(), console_draw_painting::Cannot>,
) -> Result<(), Never> {
  match after_hover {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("Console canvas: {fault}"),
  }

  Ok(())
}

#[derive(Clone, Copy)]
pub enum Face {
  Body,
  Medium,
  Title,
  Mono,
  Symbol,
}

impl Face {
  #[must_use]
  pub fn font(self, height: u32) -> Result<(Font, Weight), Never> {
    let (family, weight) = match self {
      Self::Body => (LETTERS, Weight::Plain),
      Self::Medium => (LETTERS, Weight::Bold),
      Self::Title => (SERIF, Weight::Plain),
      Self::Mono => (MONOSPACED, Weight::Plain),
      Self::Symbol => (ICONS, Weight::Plain),
    };

    Ok((
      Font {
        family: family.to_owned(),
        height,
      },
      weight,
    ))
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Button {
  Selected,
  Unselected,
  Unavailable,
}

impl From<bool> for Button {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Selected,
      false => Self::Unselected,
    }
  }
}

#[derive(Clone, Copy)]
pub struct Style {
  rule: Oklch,
  lifted: Oklch,
  accent: Oklch,
  ink: Oklch,
  quiet: Oklch,
  disabled: Oklch,
  on_accent: Oklch,
}

impl From<&Wearing> for Style {
  fn from(colors: &Wearing) -> Self {
    Self {
      rule: colors.edge,
      lifted: colors.panel,
      accent: colors.pink,
      ink: colors.text,
      quiet: colors.soft,
      disabled: colors.edge,
      on_accent: colors.night,
    }
  }
}

pub const ROW_RADIUS: u32 = (EM * 2 / 3).unsigned_abs();

#[derive(Clone, Copy)]
pub enum RowTone {
  Normal,
  Focused,
  Destructive,
}

pub struct RowColors {
  pub fill: Oklch,
  pub ink: Oklch,
  pub quiet: Oklch,
}

impl RowTone {
  pub fn colors(self, colors: &Wearing) -> Result<RowColors, Never> {
    Ok(match self {
      Self::Normal => RowColors {
        fill: colors.ground,
        ink: colors.text,
        quiet: colors.soft,
      },
      Self::Focused => RowColors {
        fill: colors.pink,
        ink: colors.night,
        quiet: colors.night,
      },
      Self::Destructive => RowColors {
        fill: colors.coral,
        ink: colors.night,
        quiet: colors.night,
      },
    })
  }
}

pub struct Interaction<A> {
  pub focus: Option<A>,
  pub hover: Option<A>,
}

#[derive(Clone, Copy)]
pub struct TextPaint {
  pub height: u32,
  pub face: Face,
  pub ink: Oklch,
}

#[derive(Clone, Copy)]
pub struct TextLayout {
  pub align: Align,
  pub lines: Lines,
}

#[doc(hidden)]
pub struct ControlStyle {
  pub background: Option<(Oklch, u32, Option<Oklch>)>,
  pub label_area: Area,
  pub ink: Oklch,
  pub height: u32,
  pub align: Align,
}

pub struct Canvas<A> {
  pub frame: Frame<A>,
  clip: Area,
  scroll_viewport: Option<Viewport>,
  style: Style,
  #[doc(hidden)]
  pub interaction: Interaction<A>,
}

impl<A> Canvas<A> {
  pub fn new(clip: Area, style: Style, interaction: Interaction<A>) -> Result<Self, Never> {
    Ok(Self {
      frame: Frame {
        hover_colors: Some((style.accent, style.on_accent)),
        ..Frame::default()
      },
      clip,
      scroll_viewport: None,
      style,
      interaction,
    })
  }
}

impl<A: Copy + PartialEq> Canvas<A> {
  pub fn panel(
    &mut self,
    area: Area,
    fill: Oklch,
    radius: u32,
    outline: Option<Oklch>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      match (area.size.width, area.size.height) {
        (1.., 1..) => {}
        (..=0, _) | (1.., ..=0) => return Ok(()),
      }

      let at = area.origin;
      let Ok(size) = area.pixel_size();
      self.frame.shapes.push(Shape::Panel(Panel {
        at,
        size,
        round: Round(radius),
        fill,
        edge: outline.map_or(Edge::None, |color| Edge::Of { wide: 1, color }),
      }));
    };

    Ok(())
  }

  pub fn line(
    &mut self,
    origin: Point<i32>,
    width: i32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let area = Area {
        origin,
        size: Size { width, height: 1 },
      };
      let Ok(()) = self.panel(area, self.style.rule, 0, None);
    };

    Ok(())
  }

  pub fn text(
    &mut self,
    area: Area,
    title: &str,
    paint: TextPaint,
    alignment: Align,
  ) -> core::result::Result<(), console_core_never::Never> {
    match area.size.width.cmp(&3) {
      Ordering::Less => Ok(()),
      Ordering::Equal | Ordering::Greater => self.draw_text(
        area,
        title,
        paint,
        TextLayout {
          align: alignment,
          lines: Lines(1),
        },
      ),
    }
  }

  pub fn paragraph(
    &mut self,
    area: Area,
    text: &str,
    paint: TextPaint,
    layout: TextLayout,
  ) -> Result<(), Never> {
    let Ok(visible) = area.inside(self.clip);

    match (visible, text) {
      (None, _) | (Some(_), "") => Ok(()),
      (Some(_), _) => self.draw_text(area, text, paint, layout),
    }
  }

  fn draw_text(
    &mut self,
    area: Area,
    text: &str,
    paint: TextPaint,
    layout: TextLayout,
  ) -> Result<(), Never> {
    let TextPaint { height, face, ink } = paint;
    let width = i32::cast_unsigned(area.size.width);
    let Ok((font, weight)) = face.font(height);
    let Ok(said) = at_most(
      Run {
        said: text,
        weight,
        width,
      },
      &font,
      layout.lines,
    );
    let Ok(measured) = measure_text(
      Run {
        said: &said,
        weight,
        width,
      },
      &font,
    );
    let remaining = area
      .size
      .width
      .within_limits_subtract(u32::cast_signed(measured.width))
      .max(0);
    let left = match layout.align {
      Align::Left => 0,
      Align::Center => remaining.wrapping_div(2),
      Align::Right => remaining,
    };
    let top = match layout.lines {
      Lines(1) => {
        let Ok(measured_height) = Self::draw_lines(measured);
        area
          .size
          .height
          .within_limits_subtract(measured_height)
          .max(0)
          .wrapping_div(2)
      }
      Lines(_) => 0,
    };
    self.frame.shapes.push(Shape::Text(Text {
      at: Point {
        x: area.origin.x.wrapping_add(left),
        y: area.origin.y.wrapping_add(top),
      },
      width,
      said,
      weight,
      font,
      ink,
    }));
    Ok(())
  }

  fn draw_lines(measured: Size<u32>) -> Result<i32, Never> {
    Ok(match i32::try_from(measured.height) {
      Ok(value) => value,
      Err(_outside_the_viewport_range) => i32::MAX,
    })
  }

  pub fn hit(
    &mut self,
    area: Area,
    action: A,
  ) -> core::result::Result<(), console_core_never::Never> {
    match self.scroll_viewport {
      Some(view) => self.frame.targets.add_scrolled(area, action, view),
      None => {
        let Ok(inside) = area.inside(self.clip);

        match inside {
          Some(visible) => self.frame.targets.add(visible, action),
          None => Ok(()),
        }
      }
    }
  }

  pub fn button(
    &mut self,
    area: Area,
    text: &str,
    action: A,
    button: Button,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let colors = self.style;
      let focus = self.interaction.focus == Some(action);
      let hover = self.interaction.hover == Some(action);

      let interactive = button != Button::Unavailable;

      let background = (matches!(
        (interactive, button, hover, focus),
        (true, Button::Selected, _, _) | (true, _, true, _) | (true, _, _, true)
      ))
      .then_some((colors.lifted, 8, focus.then_some(colors.accent)));
      let Ok(ink) = Self::button_ink(button, colors);
      let look = ControlStyle {
        background,
        label_area: area,
        ink,
        height: 13,
        align: Align::Center,
      };
      let Ok(()) = self.control(area, text, interactive.then_some(action), look);
    };

    Ok(())
  }

  fn button_ink(button: Button, colors: Style) -> Result<Oklch, Never> {
    Ok(match button {
      Button::Selected => colors.ink,
      Button::Unselected => colors.quiet,
      Button::Unavailable => colors.disabled,
    })
  }

  #[doc(hidden)]
  pub fn control(
    &mut self,
    area: Area,
    text: &str,
    action: Option<A>,
    style: ControlStyle,
  ) -> Result<(), Never> {
    match style.background {
      Some((fill, radius, edge)) => {
        let Ok(()) = self.panel(area, fill, radius, edge);
      }
      None => {}
    }

    let Ok(()) = match style.align {
      Align::Left => self.paragraph(
        style.label_area,
        text,
        TextPaint {
          height: style.height,
          face: Face::Medium,
          ink: style.ink,
        },
        TextLayout {
          align: Align::Left,
          lines: Lines(1),
        },
      ),
      Align::Center | Align::Right => self.text(
        style.label_area,
        text,
        TextPaint {
          height: style.height,
          face: Face::Medium,
          ink: style.ink,
        },
        style.align,
      ),
    };

    self.control_area(area, action)
  }

  fn control_area(&mut self, area: Area, action: Option<A>) -> Result<(), Never> {
    match action {
      Some(activated) => self.hit(area, activated),
      None => Ok(()),
    }
  }

  pub fn cover(&mut self, area: Area, pixels: &Pixels) -> Result<(), Never> {
    let Ok(visible) = area.inside(self.clip);

    match visible {
      Some(_intersection) => {}
      None => return Ok(()),
    }

    let Ok(size) = area.pixel_size();
    let Ok(destination) = size.map(f64::from);
    let source = Size {
      width: pixels.width,
      height: pixels.height,
    };
    let Ok(crop) = Rectangle::centered_cover(source, destination, CropMinimum::Subpixel);
    let Ok(picture) = Picture::rectangular(area.origin, size, pixels.clone());
    self.frame.shapes.push(Shape::Cropped(Cropped {
      picture,
      from: crop.origin,
      seen: crop.size,
    }));
    Ok(())
  }

  pub fn lift_clip(&mut self, whole: Area) -> Result<(), Never> {
    self.clip = whole;
    self.scroll_viewport = None;
    self.frame.shapes.push(Shape::Clip(Clip::Lifted));
    Ok(())
  }

  pub fn scroll_clip(&mut self, view: Viewport) -> Result<(), Never> {
    let Ok(()) = self.clip(view.area);
    self.scroll_viewport = Some(view);
    Ok(())
  }

  pub fn clip(&mut self, area: Area) -> core::result::Result<(), console_core_never::Never> {
    {
      self.clip = area;
      self.scroll_viewport = None;
      let at = area.origin;
      let Ok(size) = area.pixel_size();
      self.frame.shapes.push(Shape::Clip(Clip::To { at, size }));
    };

    Ok(())
  }
}

#[derive(Clone, Copy)]
pub enum Align {
  Left,
  Center,
  Right,
}

#[cfg(test)]
mod tests {
  use super::{FocusDirection, Targets, Viewport};
  use console_core_geometry::{Point, Rectangle, Size};

  #[test]
  fn tab_reaches_controls_beyond_the_pointer_clip() {
    let viewport = Viewport {
      area: Rectangle {
        origin: Point { x: 0, y: 0 },
        size: Size {
          width: 100,
          height: 100,
        },
      },
      scroll: 0,
      maximum: 100,
    };
    let near = Rectangle {
      origin: Point { x: 0, y: 20 },
      size: Size {
        width: 40,
        height: 30,
      },
    };
    let far = Rectangle {
      origin: Point { x: 0, y: 130 },
      ..near
    };
    let mut targets = Targets::default();
    let Ok(()) = targets.add_scrolled(near, "Title", viewport);
    let Ok(()) = targets.add_scrolled(far, "Subtodo", viewport);

    let Ok(selected) = targets.tab(Some("Title"), FocusDirection::Next);
    let Ok(offset) = targets.focus_scroll("Subtodo");
    let Ok(hit) = targets.action(Point { x: 5.0, y: 140.0 });
    assert_eq!(selected, Some("Subtodo"));
    assert_eq!(offset, Some(60));
    assert_eq!(hit, None);

    let Ok(previous) = targets.tab(Some("Subtodo"), FocusDirection::Previous);
    assert_eq!(previous, Some("Title"));
  }
}
