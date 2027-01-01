use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use std::convert::Infallible;

use console_core_color::{Oklch, palette::Wearing};
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_panel_user_interface::ui::canvas::{
  self, Area, AreaLayout, Canvas, Interaction, Style,
};
use console_panel_user_interface::ui::painting::{self, Frame, Lines, Run};
use console_panel_user_interface::ui::shapes::{
  Edge, Panel, Picture, Pixels, Round, Shape, Text, Weight, hover_indicator,
};
use console_panel_user_interface::ui::strip::{self, Button, Header};
use console_panel_user_interface::ui::surface::{Surface, SurfaceError};
use console_panel_user_interface::ui::theme;

use super::{Camera, Preview};

const MARGIN: u32 = strip::WINDOW_INSET.unsigned_abs();
const GAP: u32 = strip::GAP.unsigned_abs();
const ROW: u32 = strip::HEIGHT.unsigned_abs();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
  Source(u32),
  Step(i32),
  Take,
  Retry,
  Close,
}

impl Action {
  fn label(self) -> Result<&'static str, Infallible> {
    Ok(match self {
      Self::Take => "Take Photo",
      Self::Retry => "Retry",
      Self::Source(_) | Self::Step(_) | Self::Close => "",
    })
  }
}

pub(super) struct Layout {
  pub points: Size<u32>,
  preview: Panel,
  header: canvas::Frame<Action>,
  status: Panel,
  capture: Area,
}

impl Layout {
  pub fn new(points: Size<u32>, camera: &Camera, colors: &Wearing) -> Result<Self, Infallible> {
    let labels: Vec<_> = camera
      .sources
      .iter()
      .map(|source| source.label.as_str())
      .collect();

    Self::with_sources(points, &labels, camera.selected, colors)
  }

  fn with_sources(
    points: Size<u32>,
    labels: &[&str],
    selected: u32,
    colors: &Wearing,
  ) -> Result<Self, Infallible> {
    let wide = points.width.within_limits_subtract(MARGIN.wrapping_mul(2));
    let bottom = points
      .height
      .within_limits_subtract(MARGIN.wrapping_add(ROW));
    let top = strip::CONTENT_TOP.unsigned_abs();
    let status_top = bottom.within_limits_subtract(26);
    let Ok(preview) = bounds(
      Point { x: MARGIN, y: top },
      Size {
        width: wide,
        height: status_top.within_limits_subtract(top.wrapping_add(GAP)),
      },
    );
    let Ok(header) = header(points, labels, selected, colors);
    let Ok(status) = bounds(
      Point {
        x: MARGIN,
        y: status_top,
      },
      Size {
        width: wide,
        height: 24,
      },
    );
    let main_width = 176.min(
      wide
        .within_limits_subtract(GAP.wrapping_mul(2))
        .wrapping_div(2),
    );
    let main_left = MARGIN.wrapping_add(wide.within_limits_subtract(main_width).wrapping_div(2));
    let Ok(x) = coordinate(main_left);
    let Ok(y) = coordinate(bottom);
    let Ok(capture_width) = coordinate(main_width);
    let main_button = Area {
      origin: Point { x, y },
      size: Size {
        width: capture_width,
        height: strip::HEIGHT,
      },
    };
    Ok(Self {
      points,
      preview,
      header,
      status,
      capture: main_button,
    })
  }

  pub fn action(&self, at: (f64, f64), camera: &Camera) -> Result<Option<Action>, Infallible> {
    let Ok(target) = self.hit(Point::from(at), camera);

    Ok(target.map(|(_, action)| action))
  }

  pub fn hit(
    &self,
    at: Point<f64>,
    camera: &Camera,
  ) -> Result<Option<(Area, Action)>, Infallible> {
    let Ok(capture) = capture_action(camera);
    let area = self.capture;
    let Ok(inside) = area.contains_point(at);

    match inside {
      console_core_geometry::Containment::Inside => Ok(capture.map(|action| (area, action))),
      console_core_geometry::Containment::Outside => {
        let Ok(hit) = self.header.targets.hit(at);

        Ok(hit)
      }
    }
  }
}

pub(super) fn capture_action(camera: &Camera) -> Result<Option<Action>, Infallible> {
  let Ok(button) = capture_button(camera);
  let Ok(action) = button.action();
  Ok(action)
}

fn capture_button(camera: &Camera) -> Result<Button<Action>, Infallible> {
  Ok(match camera.preview {
    Preview::Opening | Preview::Unavailable(_) => Button::Primary(Action::Retry),
    Preview::Waiting(_) | Preview::Closed => Button::Loading,
    Preview::Live { .. } => Button::Primary(Action::Take),
  })
}

fn header(
  points: Size<u32>,
  labels: &[&str],
  selected: u32,
  colors: &Wearing,
) -> Result<canvas::Frame<Action>, Infallible> {
  let Ok(width) = coordinate(points.width);
  let Ok(height) = coordinate(points.height);
  let root = Area {
    origin: Point { x: 0, y: 0 },
    size: Size { width, height },
  };
  let Ok(mut canvas) = Canvas::new(
    root,
    Style::from(colors),
    Interaction {
      focus: None,
      hover: None,
    },
  );
  let tabs = match labels {
    [] | [_] => &[],
    available => available,
  };
  let Ok(area) = strip::window_area(width);
  let Ok(()) = strip::header(
    &mut canvas,
    area,
    &Header {
      title: "Camera",
      tabs,
      selected,
      select: Action::Source,
      previous: Action::Step(-1),
      next: Action::Step(1),
      close: Action::Close,
    },
    colors,
  );
  Ok(canvas.frame)
}

pub(super) fn paint(
  surface: &mut Surface,
  layout: &Layout,
  camera: &Camera,
  (wearing, hover): (&Wearing, Option<Area>),
) -> Result<(), SurfaceError> {
  let points = layout.points;
  let Ok(window) = bounds(Point { x: 0, y: 0 }, points);
  let Ok(ground) = theme::Surface::Window.color(wearing);
  let Ok(recess) = theme::Surface::Recessed.color(wearing);
  let background = [
    Shape::Panel(Panel {
      fill: ground,
      ..window
    }),
    Shape::Panel(Panel {
      fill: recess,
      ..layout.preview
    }),
  ];
  let Ok(mut controls) = capture_control(layout, camera, wearing);
  let Ok(current) = camera.preview.frame();
  let Ok(picture) = preview_picture(layout.preview, current);
  let Ok(notice) = camera.preview.message();

  let Ok(()) = decorate(
    &mut controls,
    layout,
    (notice, picture.as_ref()),
    wearing,
    hover,
  );

  surface.perform(Surface::redraw(|pixels, device, _scale| {
    let frame = Frame { points, device };
    let painted = paint_frame(
      pixels,
      frame,
      &background,
      picture,
      (&layout.header.shapes, &controls),
    );

    match painted {
      Err(fault) => console_core_logging::warn!("drawing camera: {fault}"),
      Ok(()) => {}
    }

    Ok(())
  }))
}

fn paint_frame(
  pixels: &mut [u8],
  frame: Frame,
  background: &[Shape],
  picture: Option<Picture<&Pixels>>,
  (header, controls): (&[Shape], &[Shape]),
) -> Result<(), painting::Cannot> {
  painting::onto(pixels, frame, background)?;

  match picture {
    Some(preview) => painting::over_picture(pixels, frame, preview, header)?,
    None => painting::over(pixels, frame, header)?,
  }

  painting::over(pixels, frame, controls)
}

fn capture_control(
  layout: &Layout,
  camera: &Camera,
  wearing: &Wearing,
) -> Result<Vec<Shape>, Infallible> {
  let Ok(button) = capture_button(camera);
  let Ok(action) = button.action();
  let mut controls = Vec::new();
  let Ok(state) = button.face(None);
  let Ok(title) = match action {
    Some(available) => available.label(),
    None => Ok("Starting camera…"),
  };
  let Ok(()) = strip::paint_control(&mut controls, layout.capture, title, state, wearing);
  Ok(controls)
}

fn decorate(
  controls: &mut Vec<Shape>,
  layout: &Layout,
  (notice, picture): (Option<&str>, Option<&Picture<&Pixels>>),
  wearing: &Wearing,
  hover: Option<Area>,
) -> Result<(), Infallible> {
  match notice {
    Some(text) => {
      let (area, lines) = picture.map_or((layout.preview, 3), |_| (layout.status, 1));
      let Ok(message) = label(area, text, TextStyle::Callout, wearing.text, lines);
      controls.push(message);
    }
    None => {}
  }

  match hover {
    Some(area) => {
      let Ok(size) = area.pixel_size();
      let Ok(indicator) = hover_indicator(area.origin, size, (wearing.pink, wearing.night));
      controls.extend(indicator);
    }
    None => {}
  }

  Ok(())
}

fn preview_picture(
  area: Panel,
  pixels: Option<&Pixels>,
) -> Result<Option<Picture<&Pixels>>, Infallible> {
  let picture = pixels.and_then(|frame| {
    let available = area.size;
    matches!((available.width, available.height), (1.., 1..)).then(|| {
      let Ok(size) = console_media_pictures::fit_within(
        Size {
          width: frame.width,
          height: frame.height,
        },
        available,
      );
      let Ok(at) = centered(area, size);
      let Ok(picture) = Picture::rectangular(at, size, frame);
      picture
    })
  });
  Ok(picture)
}

fn centered(area: Panel, size: Size<u32>) -> Result<Point<i32>, Infallible> {
  let Ok(x) = coordinate(
    area
      .size
      .width
      .within_limits_subtract(size.width)
      .wrapping_div(2),
  );
  let Ok(y) = coordinate(
    area
      .size
      .height
      .within_limits_subtract(size.height)
      .wrapping_div(2),
  );
  Ok(Point {
    x: area.at.x.within_limits_add(x),
    y: area.at.y.within_limits_add(y),
  })
}

fn coordinate(value: u32) -> Result<i32, Infallible> {
  Ok(match i32::try_from(value) {
    Ok(coordinate) => coordinate,
    Err(_coordinate_exceeds_signed_range) => i32::MAX,
  })
}

fn bounds(origin: Point<u32>, size: Size<u32>) -> Result<Panel, Infallible> {
  let Ok(x) = coordinate(origin.x);
  let Ok(y) = coordinate(origin.y);
  Ok(Panel {
    at: Point { x, y },
    size,
    round: Round(0),
    fill: Oklch::BLACK,
    edge: Edge::None,
  })
}

fn label(
  area: Panel,
  text: &str,
  style: TextStyle,
  ink: Oklch,
  lines: u32,
) -> Result<Shape, Infallible> {
  let Ok(font) = style.font();
  let weight = Weight::Bold;
  let width = area.size.width.within_limits_subtract(12);
  let Ok(said) = painting::at_most(
    Run {
      said: text,
      weight,
      width,
    },
    &font,
    Lines(lines),
  );
  let Ok(measured) = painting::measure_text(
    Run {
      said: &said,
      weight,
      width,
    },
    &font,
  );
  let Ok(at) = centered(area, measured);
  Ok(Shape::Text(Text {
    at,
    width,
    said,
    weight,
    font,
    ink,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn sources_are_in_the_header_and_capture_stays_below_the_preview()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(palette) = console_core_color::palette::read(include_str!(
      "../../../../../files/usr/local/lib/console/palette.sh"
    ));
    let colors = Wearing::out_of(&palette)?;
    let camera = Camera::default();
    let Ok(layout) = Layout::with_sources(
      Size {
        width: 780,
        height: 560,
      },
      &["Front", "Rear"],
      camera.selected,
      &colors,
    );

    for mark in [
      console_panel_user_interface::marks::BEFORE,
      console_panel_user_interface::marks::AFTER,
      console_panel_user_interface::marks::SHUT,
    ] {
      assert!(
        layout
          .header
          .shapes
          .iter()
          .any(|shape| matches!(shape, Shape::Text(label) if label.said == mark))
      );
    }

    assert!(matches!(layout.action((32.0, 32.0), &camera), Ok(None)));
    assert!(matches!(
      layout.action((520.0, 32.0), &camera),
      Ok(Some(Action::Source(1)))
    ));
    assert!(matches!(
      layout.action((690.0, 32.0), &camera),
      Ok(Some(Action::Step(1)))
    ));
    assert!(matches!(
      layout.action((745.0, 32.0), &camera),
      Ok(Some(Action::Close))
    ));
    assert!(matches!(
      layout.action((390.0, 520.0), &camera),
      Ok(Some(Action::Retry))
    ));
    Ok(())
  }
}
