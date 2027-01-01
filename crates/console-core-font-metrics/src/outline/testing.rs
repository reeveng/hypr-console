//! Helpers for unit testing

use super::OutlinePen;
use console_core_font_reading::{
  ReadError,
  tables::glyf::PointFlags,
  types::{F2Dot14, F26Dot6, GlyphId, Point},
};
use core::str::FromStr;

#[derive(Copy, Clone, PartialEq, Debug)]
pub enum PathElement {
  Move([f32; 2]),
  Line([f32; 2]),
  Quad([f32; 4]),
  Curve([f32; 6]),
}

#[derive(Default)]
pub struct Path {
  pub elements: Vec<PathElement>,
  last_end: Option<[f32; 2]>,
}

impl OutlinePen for Path {
  fn move_to(&mut self, x: f32, y: f32) {
    self.elements.push(PathElement::Move([x, y]));
    self.last_end = Some([x, y]);
  }

  fn line_to(&mut self, x: f32, y: f32) {
    self.elements.push(PathElement::Line([x, y]));
    self.last_end = Some([x, y]);
  }

  fn quad_to(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
    self.elements.push(PathElement::Quad([x0, y0, x1, y1]));
    self.last_end = Some([x1, y1]);
  }

  console_core_font_reading::font_curve_coordinates!(curve_to_points, f32, Point);

  fn curve_to_points(
    &mut self,
    Point { x: x0, y: y0 }: Point<f32>,
    Point { x: x1, y: y1 }: Point<f32>,
    Point { x: x2, y: y2 }: Point<f32>,
  ) -> core::result::Result<(), console_core_never::Never> {
    self
      .elements
      .push(PathElement::Curve([x0, y0, x1, y1, x2, y2]));
    self.last_end = Some([x2, y2]);
    Ok(())
  }

  fn close(&mut self) {
    let last_move = self
      .elements
      .iter()
      .rev()
      .find(|element| matches!(*element, PathElement::Move(_)))
      .copied();

    match last_move {
      Some(PathElement::Move(point)) => {
        match console_core_computer_concepts::Equality::from(Some(point) == self.last_end) {
          console_core_computer_concepts::Equality::Unequal => {
            self.elements.push(PathElement::Line(point));
          }
          console_core_computer_concepts::Equality::Equal => {}
        }
      }
      Some(PathElement::Line(_) | PathElement::Quad(_) | PathElement::Curve(_)) | None => {}
    }
  }
}

#[derive(Clone, Default, Debug)]
pub struct GlyphOutline {
  pub glyph_id: GlyphId,
  pub size: crate::instance::PixelsPerEm,
  pub coords: Vec<F2Dot14>,
  pub points: Vec<Point<F26Dot6>>,
  pub contours: Vec<u16>,
  pub flags: Vec<PointFlags>,
  pub path: Vec<PathElement>,
}

fn number<F: FromStr>(text: &str) -> Result<F, ReadError> {
  text
    .parse()
    .map_err(|_not_numeric| ReadError::MalformedData("invalid glyph fixture number"))
}

fn point<F: FromStr>(text: &str) -> Result<[F; 2], ReadError> {
  let (first, second) = text
    .split_once(',')
    .ok_or(ReadError::MalformedData("incomplete point"))?;
  let x = number(first)?;
  let y = number(second)?;
  Ok([x, y])
}

fn path_element(
  command: &str,
  mut values: core::str::SplitWhitespace<'_>,
) -> Result<PathElement, ReadError> {
  let next = |values_2: &mut core::str::SplitWhitespace<'_>| {
    let pair = values_2
      .next()
      .ok_or(ReadError::MalformedData("missing path coordinate"))?;
    point::<f32>(pair)
  };
  let first = next(&mut values)?;

  match command {
    "m" => Ok(PathElement::Move(first)),
    "l" => Ok(PathElement::Line(first)),
    "q" => {
      let [x, y] = first;
      let [cx, cy] = next(&mut values)?;
      Ok(PathElement::Quad([x, y, cx, cy]))
    }
    "c" => {
      let [x, y] = first;
      let [cx, cy] = next(&mut values)?;
      let [ex, ey] = next(&mut values)?;
      Ok(PathElement::Curve([x, y, cx, cy, ex, ey]))
    }
    _ => Err(ReadError::MalformedData("unknown path command")),
  }
}

pub fn parse_glyph_outlines(source: &str) -> Result<Vec<GlyphOutline>, ReadError> {
  let mut outlines = Vec::new();
  let mut current = GlyphOutline::default();

  for line in source.lines() {
    let mut values = line.split_whitespace();
    let command = match values.next() {
      Some(command) => command,
      None => continue,
    };

    match command {
      "-" => outlines.push(core::mem::take(&mut current)),
      "glyph" => {
        parse_line(&mut current, &mut values)?;
      }
      "coords" => {
        for value in values {
          let parsed = number(value)?;
          let Ok(coord) = F2Dot14::from_f32(parsed);
          current.coords.push(coord);
        }
      }
      "contours" => {
        for value in values {
          let end = number(value)?;
          current.contours.push(end);
        }
      }
      "points" => {
        let shift = parse_shift(&current)?;

        for value in values {
          let [x, y] = point::<i32>(value)?;
          let Ok(x_coord) = F26Dot6::from_bits(x.wrapping_shl(shift));
          let Ok(y_coord) = F26Dot6::from_bits(y.wrapping_shl(shift));
          current.points.push(Point {
            x: x_coord,
            y: y_coord,
          });
        }
      }
      "tags" => {
        for value in values {
          let tag = number(value)?;
          current.flags.push({
            let Ok(parsed) = PointFlags::from_bits(tag);
            parsed
          });
        }
      }
      _ => {
        let element = path_element(command, values)?;
        current.path.push(element);
      }
    }
  }

  Ok(outlines)
}

fn parse_line(
  current: &mut GlyphOutline,
  values: &mut std::str::SplitWhitespace<'_>,
) -> Result<(), ReadError> {
  let id = values
    .next()
    .ok_or(ReadError::MalformedData("missing glyph identifier"))?;
  let size = values
    .next()
    .ok_or(ReadError::MalformedData("missing glyph size"))?;
  let identifier = number::<u32>(id)?;
  let Ok(glyph_id) = GlyphId::new(identifier);
  let size_2 = number(size)?;
  *current = GlyphOutline {
    glyph_id,
    size: crate::instance::PixelsPerEm(size_2),
    ..GlyphOutline::default()
  };
  Ok(())
}

fn parse_shift(current: &GlyphOutline) -> Result<u32, ReadError> {
  Ok(match current.size.0.classify() {
    core::num::FpCategory::Zero => 6,
    core::num::FpCategory::Normal | core::num::FpCategory::Subnormal => 0,
    core::num::FpCategory::Nan | core::num::FpCategory::Infinite => {
      return Err(ReadError::MalformedData("non-finite glyph size"));
    }
  })
}

#[test]
fn malformed_outline_records_return_read_errors() {
  for outline in [
    "glyph 1",
    "tags x",
    "points 1",
    "q 1,2",
    "c 1,2 3,4",
    "z 1,2",
  ] {
    assert!(matches!(
      parse_glyph_outlines(outline),
      Err(ReadError::MalformedData(_))
    ));
  }
}
