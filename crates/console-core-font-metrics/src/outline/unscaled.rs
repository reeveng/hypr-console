//! Compact representation of an unscaled, unhinted outline.

use crate::explicit_answers::{Emptiness, Flag, FlushReason, PointLocation};
use alloc::vec::Vec;
use console_core_never::Never;

use super::DrawError;
use console_core_font_reading::{
  tables::glyf::PointFlags,
  types::{F26Dot6, Point},
};
use core::ops::Range;

#[derive(Copy, Clone, Default, Debug)]
pub(super) struct UnscaledPoint {
  pub x: i16,
  pub y: i16,
  pub flags: PointFlags,
  pub is_contour_start: bool,
}

impl UnscaledPoint {
  #[must_use]
  pub fn from_glyf_point(
    point: Point<F26Dot6>,
    flags: PointFlags,
    point_location: PointLocation,
  ) -> Result<Self, Never> {
    let is_contour_start = matches!(point_location, PointLocation::Start);

    let point_2 = point.map(|x| {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, i16>(i32::wrapping_shr(
          {
            let Ok(value) = x.to_bits();
            value
          },
          6_u32,
        ));
      migrated_value
    });

    Ok(Self {
      x: ({
        let Ok(value) = point_2;
        value
      })
      .x,
      y: ({
        let Ok(value) = point_2;
        value
      })
      .y,
      flags: {
        let Ok(parsed) = flags.without_markers();
        parsed
      },
      is_contour_start,
    })
  }

  #[must_use]
  pub fn is_on_curve(self) -> Result<crate::explicit_answers::CurvePosition, Never> {
    Ok(crate::explicit_answers::CurvePosition::from(matches!(
      {
        let Ok(parsed) = self.flags.curve_membership();
        parsed
      },
      console_core_font_reading::tables::glyf::CurveMembership::OnCurve
    )))
  }
}

pub(super) trait UnscaledOutlineSink {
  fn try_reserve(&mut self, additional: u64) -> Result<(), DrawError>;

  fn push(&mut self, point: UnscaledPoint) -> Result<(), DrawError>;

  fn extend(&mut self, points: impl IntoIterator<Item = UnscaledPoint>) -> Result<(), DrawError> {
    for point in points.into_iter() {
      self.push(point)?;
    }

    Ok(())
  }
}

pub(super) struct UnscaledOutlineBuf(Vec<UnscaledPoint>);

impl UnscaledOutlineBuf {
  #[must_use]
  pub fn new() -> Result<Self, Never> {
    Ok(Self(Vec::new()))
  }

  pub fn clear(&mut self) -> Result<(), Never> {
    self.0.clear();

    Ok(())
  }

  #[must_use]
  pub fn as_ref(&self) -> Result<UnscaledOutlineRef<'_>, Never> {
    Ok(UnscaledOutlineRef {
      points: self.0.as_slice(),
    })
  }
}

impl UnscaledOutlineSink for UnscaledOutlineBuf {
  fn try_reserve(&mut self, additional: u64) -> Result<(), DrawError> {
    let Ok(count) = console_core_number_conversion::index(additional);
    self
      .0
      .try_reserve(count.min(65_536))
      .map_err(|_| DrawError::InsufficientMemory)
  }

  fn push(&mut self, point: UnscaledPoint) -> Result<(), DrawError> {
    self.0.push(point);
    Ok(())
  }
}

#[derive(Copy, Clone, Debug)]
pub(super) struct UnscaledOutlineRef<'a> {
  pub points: &'a [UnscaledPoint],
}

impl UnscaledOutlineRef<'_> {
  #[doc = " Returns the range of contour points and the index of the point within"]
  #[doc = " that contour for the last point where `f` returns true."]
  #[doc = ""]
  #[doc = " This is common code used for finding extrema when materializing blue"]
  #[doc = " zones."]
  #[doc = ""]
  #[doc = " For example: <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L509>"]
  #[must_use]
  pub fn find_last_contour<T>(
    &self,
    state: &mut T,
    mut f: impl FnMut(&mut T, &UnscaledPoint) -> bool,
  ) -> Result<Option<(Range<u64>, u64)>, Never> {
    match Emptiness::from(self.points.is_empty()) {
      Emptiness::Empty => return Ok(None),
      Emptiness::NonEmpty => {}
    }

    let mut best_contour = 0..0;

    let mut best_point = 0;
    let mut cur_contour = 0..0;
    let mut found_best_in_cur_contour = false;

    for (point_ix, point) in (0_u64..).zip(self.points) {
      match Flag::from(point.is_contour_start) {
        Flag::Set => {
          match Flag::from(found_best_in_cur_contour) {
            Flag::Set => {
              best_contour = cur_contour;
            }
            Flag::Clear => {}
          }

          cur_contour = point_ix..point_ix;
          found_best_in_cur_contour = false;

          let Ok(wrapping_add_index) =
            console_core_number_conversion::index(point_ix.wrapping_add(1));

          let next = match self.points.get(wrapping_add_index) {
            Some(value) => value,
            None => continue,
          };

          match Flag::from(next.is_contour_start) {
            Flag::Set => continue,
            Flag::Clear => {}
          }
        }
        Flag::Clear => {}
      }

      cur_contour.end = u64::wrapping_add(cur_contour.end, 1);

      match crate::explicit_answers::PatternMatch::from(f(state, point)) {
        crate::explicit_answers::PatternMatch::Matched => {
          best_point = point_ix.wrapping_sub(cur_contour.start);
          found_best_in_cur_contour = true;
        }
        crate::explicit_answers::PatternMatch::Mismatched => {}
      }
    }

    match Flag::from(found_best_in_cur_contour) {
      Flag::Set => {
        best_contour = cur_contour;
      }
      Flag::Clear => {}
    }

    Self::find_best_point(best_contour, best_point)
  }

  fn find_best_point(
    best_contour: Range<u64>,
    best_point: u64,
  ) -> Result<Option<(Range<u64>, u64)>, Never> {
    Ok(match Emptiness::from(best_contour.is_empty()) {
      Emptiness::NonEmpty => Some((best_contour, best_point)),
      Emptiness::Empty => None,
    })
  }
}

#[derive(Copy, Clone)]
enum PendingElement {
  Line([f32; 2]),
  Cubic([f32; 6]),
}

#[doc = " Adapts an UnscaledOutlineSink to be fed from a pen while tracking"]
#[doc = " memory allocation errors."]
pub(super) struct UnscaledPenAdapter<'a, T> {
  sink: &'a mut T,
  drawing: Result<(), DrawError>,
  last_start: Option<(f32, f32)>,
  pending: Option<PendingElement>,
}

impl<'a, T> UnscaledPenAdapter<'a, T> {
  pub fn new(sink: &'a mut T) -> Result<Self, Never> {
    Ok(Self {
      sink,
      drawing: Ok(()),
      last_start: None,
      pending: None,
    })
  }
}

impl<T> UnscaledPenAdapter<'_, T>
where
  T: UnscaledOutlineSink,
{
  fn push(
    &mut self,
    console_core_font_reading::types::Point { x, y }: console_core_font_reading::types::Point<
      f32,
    >,
    flags: PointFlags,
    point_location: PointLocation,
  ) -> Result<(), Never> {
    let is_contour_start = matches!(point_location, PointLocation::Start);

    let Ok(x_2) = console_core_number_conversion::toward_zero_i16(f64::from(x));
    let Ok(y_2) = console_core_number_conversion::toward_zero_i16(f64::from(y));
    let drawn = self.sink.push(UnscaledPoint {
      x: x_2,
      y: y_2,
      flags,
      is_contour_start,
    });

    match (&self.drawing, drawn) {
      (Ok(()), Err(fault)) => self.drawing = Err(fault),
      (Err(_first_failure), _) => {}
      (Ok(()), Ok(())) => {}
    }

    Ok(())
  }

  fn flush_pending(&mut self, flush_reason: FlushReason) -> Result<(), Never> {
    let for_close = matches!(flush_reason, FlushReason::Close);

    match self.pending.take() {
      Some(element) => {
        let [x, y] = match element {
          PendingElement::Line([x, y]) => [x, y],
          PendingElement::Cubic([x0, y0, x1, y1, x, y]) => {
            let Ok(()) = self.push(
              console_core_font_reading::types::Point { x: x0, y: y0 },
              {
                let Ok(parsed) = PointFlags::off_curve_cubic();
                parsed
              },
              PointLocation::Continuation,
            );
            let Ok(()) = self.push(
              console_core_font_reading::types::Point { x: x1, y: y1 },
              {
                let Ok(parsed) = PointFlags::off_curve_cubic();
                parsed
              },
              PointLocation::Continuation,
            );
            [x, y]
          }
        };

        match (for_close, self.last_start == Some((x, y))) {
          (true, true) => {}
          _ => {
            let Ok(()) = self.push(
              console_core_font_reading::types::Point { x, y },
              {
                let Ok(parsed) = PointFlags::on_curve();
                parsed
              },
              PointLocation::Continuation,
            );
          }
        }
      }
      None => {}
    };

    Ok(())
  }

  pub fn finish(mut self) -> Result<(), DrawError> {
    let Ok(()) = self.flush_pending(FlushReason::Close);
    self.drawing
  }
}

impl<T: UnscaledOutlineSink> super::OutlinePen for UnscaledPenAdapter<'_, T> {
  fn move_to(&mut self, x: f32, y: f32) {
    let Ok(()) = self.push(
      console_core_font_reading::types::Point { x, y },
      {
        let Ok(parsed) = PointFlags::on_curve();
        parsed
      },
      PointLocation::Start,
    );
    self.last_start = Some((x, y));
  }

  fn line_to(&mut self, x: f32, y: f32) {
    let Ok(()) = self.flush_pending(FlushReason::Continue);
    self.pending = Some(PendingElement::Line([x, y]));
  }

  fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
    let Ok(()) = self.flush_pending(FlushReason::Continue);
    let Ok(()) = self.push(
      console_core_font_reading::types::Point { x: cx0, y: cy0 },
      {
        let Ok(parsed) = PointFlags::off_curve_quad();
        parsed
      },
      PointLocation::Continuation,
    );
    let Ok(()) = self.push(
      console_core_font_reading::types::Point { x, y },
      {
        let Ok(parsed) = PointFlags::on_curve();
        parsed
      },
      PointLocation::Continuation,
    );
  }

  console_core_font_reading::font_curve_coordinates!(curve_to_points, f32, Point);

  fn curve_to_points(
    &mut self,
    Point { x: cx0, y: cy0 }: Point<f32>,
    Point { x: cx1, y: cy1 }: Point<f32>,
    Point { x, y }: Point<f32>,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(()) = self.flush_pending(FlushReason::Continue);
    self.pending = Some(PendingElement::Cubic([cx0, cy0, cx1, cy1, x, y]));
    Ok(())
  }

  fn close(&mut self) {
    let Ok(()) = self.flush_pending(FlushReason::Close);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::explicit_answers::Alternatives;
  use crate::{MetadataProvider, outline::OutlinePen, prelude::LocationRef};
  use console_core_font_reading::{FontRef, types::GlyphId};

  #[test]
  fn read_glyf_outline() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::MATERIAL_SYMBOLS_SUBSET)?;
    let glyph = ({
      let Ok(explicit_value) = font.outline_glyphs().get({
        let Ok(value) = GlyphId::new(5);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    let Ok(mut outline) = UnscaledOutlineBuf::new();
    glyph.draw_unscaled(LocationRef::default(), None, &mut outline)?;
    let Ok(outline_2) = outline.as_ref();
    let expected = [
      (400, 80, 1),
      (400, 360, 1),
      (320, 360, 1),
      (320, 600, 1),
      (320, 633, 0),
      (367, 680, 0),
      (400, 680, 1),
      (560, 680, 1),
      (593, 680, 0),
      (640, 633, 0),
      (640, 600, 1),
      (640, 360, 1),
      (560, 360, 1),
      (560, 80, 1),
      (480, 720, 1),
      (447, 720, 0),
      (400, 767, 0),
      (400, 800, 1),
      (400, 833, 0),
      (447, 880, 0),
      (480, 880, 1),
      (513, 880, 0),
      (560, 833, 0),
      (560, 800, 1),
      (560, 767, 0),
      (513, 720, 0),
    ];
    let points = outline_2
      .points
      .iter()
      .map(|point| {
        (point.x, point.y, {
          let Ok(parsed) = point.flags.to_bits();
          parsed
        })
      })
      .collect::<Vec<_>>();
    assert_eq!(points, expected);
    Ok(())
  }

  #[test]
  #[cfg(feature = "spec_next")]
  fn read_cubic_glyf_outline() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::CUBIC_GLYF)?;
    let glyph = ({
      let Ok(explicit_value) = font.outline_glyphs().get({
        let Ok(value) = GlyphId::new(2);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    let Ok(mut outline) = UnscaledOutlineBuf::new();
    glyph.draw_unscaled(LocationRef::default(), None, &mut outline)?;
    let Ok(outline_2) = outline.as_ref();
    let expected = [
      (278, 710, 1),
      (278, 470, 1),
      (300, 500, 128),
      (800, 500, 128),
      (998, 470, 1),
      (998, 710, 1),
    ];
    let points = outline_2
      .points
      .iter()
      .map(|point| {
        (point.x, point.y, {
          let Ok(parsed) = point.flags.to_bits();
          parsed
        })
      })
      .collect::<Vec<_>>();
    assert_eq!(points, expected);
    Ok(())
  }

  #[test]
  fn read_cff_outline() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::CANTARELL_VF_TRIMMED)?;
    let glyph = ({
      let Ok(explicit_value) = font.outline_glyphs().get({
        let Ok(value) = GlyphId::new(2);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    let Ok(mut outline) = UnscaledOutlineBuf::new();
    glyph.draw_unscaled(LocationRef::default(), None, &mut outline)?;
    let Ok(outline_2) = outline.as_ref();
    let expected = [
      (83, 0, 1),
      (163, 0, 1),
      (163, 482, 1),
      (83, 482, 1),
      (124, 595, 1),
      (160, 595, 128),
      (181, 616, 128),
      (181, 652, 1),
      (181, 688, 128),
      (160, 709, 128),
      (124, 709, 1),
      (88, 709, 128),
      (67, 688, 128),
      (67, 652, 1),
      (67, 616, 128),
      (88, 595, 128),
    ];
    let points = outline_2
      .points
      .iter()
      .map(|point| {
        (point.x, point.y, {
          let Ok(parsed) = point.flags.to_bits();
          parsed
        })
      })
      .collect::<Vec<_>>();
    assert_eq!(points, expected);
    Ok(())
  }

  #[test]
  fn find_vertical_extrema() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::MATERIAL_SYMBOLS_SUBSET)?;
    let outline = find_outline_glyphs(&font)?;
    let Ok(outline_2) = outline.as_ref();

    let mut top_y = None;
    let (top_contour, top_point_ix) = ({
      let Ok(explicit_value) = outline_2.find_last_contour(&mut top_y, |best, point| {
        match Alternatives::from(best.is_none_or(|current| point.y > current)) {
          Alternatives::Any => {
            *best = Some(point.y);
            true
          }
          Alternatives::None => false,
        }
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    assert_eq!(top_contour, 14..26);
    assert_eq!(top_point_ix, 5);
    assert_eq!(top_y, Some(880));

    find_outline(outline_2)
  }

  #[cfg(test)]
  fn find_outline_glyphs(
    font: &FontRef<'_>,
  ) -> Result<UnscaledOutlineBuf, crate::outline::error::DrawError> {
    let glyph = ({
      let Ok(explicit_value) = font.outline_glyphs().get({
        let Ok(value) = GlyphId::new(5);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    let Ok(mut outline) = UnscaledOutlineBuf::new();
    glyph.draw_unscaled(LocationRef::default(), None, &mut outline)?;
    Ok(outline)
  }

  #[cfg(test)]
  fn find_outline(
    outline_2: UnscaledOutlineRef<'_>,
  ) -> Result<(), crate::outline::error::DrawError> {
    let mut bottom_y = None;
    let (bottom_contour, bottom_point_ix) = ({
      let Ok(explicit_value) = outline_2.find_last_contour(&mut bottom_y, |best, point| {
        match Alternatives::from(best.is_none_or(|current| point.y < current)) {
          Alternatives::Any => {
            *best = Some(point.y);
            true
          }
          Alternatives::None => false,
        }
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    assert_eq!(bottom_contour, 0..14);
    assert_eq!(bottom_point_ix, 0);
    assert_eq!(bottom_y, Some(80));
    Ok(())
  }

  #[doc = " When a contour ends with a line or cubic whose end matches the start"]
  #[doc = " point, omit the last on curve. This matches FreeType behavior when"]
  #[doc = " constructing a TrueType style outline from a CFF font."]
  #[test]
  fn omit_unnecessary_trailing_oncurves() -> Result<(), crate::outline::error::DrawError> {
    let Ok(mut outline) = UnscaledOutlineBuf::new();
    let Ok(mut pen) = UnscaledPenAdapter::new(&mut outline);
    pen.move_to(0.5, 1.5);
    pen.line_to(1.0, 2.0);

    pen.line_to(0.5, 1.5);
    pen.close();
    pen.move_to(5.0, 6.0);
    pen.curve_to(1.0, 1.0, 2.0, 2.0, 2.0, 3.0);

    pen.curve_to(1.0, 1.0, 2.0, 2.0, 5.0, 6.0);
    pen.close();
    pen.move_to(5.0, 6.0);

    pen.curve_to(1.0, 1.0, 2.0, 2.0, 2.0, 3.0);
    pen.close();
    pen.finish()?;

    let on_curves = outline
      .0
      .iter()
      .map(|point| {
        matches!(
          {
            let Ok(parsed) = point.flags.curve_membership();
            parsed
          },
          console_core_font_reading::tables::glyf::CurveMembership::OnCurve
        )
      })
      .collect::<Vec<_>>();
    #[rustfmt::skip]
        let expected_on_curves = [
            true,
            true,

            true,
            false,
            false,
            true,
            false,
            false,

            true,
            false,
            false,
            true,
        ];
    assert_eq!(on_curves, expected_on_curves);
    Ok(())
  }
}
