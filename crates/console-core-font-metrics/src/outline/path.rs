//! TrueType style outline to path conversion.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use super::pen::{OutlinePen, PathStyle};
use console_core_font_reading::{
  tables::glyf::{CurveMembership, PointControl, PointCoord, PointFlags},
  types::Point,
};
use core::fmt;

#[doc = " Errors that can occur when converting an outline to a path."]
#[derive(Clone, Debug)]
pub enum ToPathError {
  #[doc = " Contour end point at this index was less than its preceding end point."]
  ContourOrder(::console_core_application_programming_interface_compatibility::NativeSize),
  #[doc = " Expected a quadratic off-curve point at this index."]
  ExpectedQuad(::console_core_application_programming_interface_compatibility::NativeSize),
  #[doc = " Expected a quadratic off-curve or on-curve point at this index."]
  ExpectedQuadOrOnCurve(
    ::console_core_application_programming_interface_compatibility::NativeSize,
  ),
  #[doc = " Expected a cubic off-curve point at this index."]
  ExpectedCubic(::console_core_application_programming_interface_compatibility::NativeSize),
  #[doc = " Expected number of points to == number of flags"]
  PointFlagMismatch {
    num_points: ::console_core_application_programming_interface_compatibility::NativeSize,
    num_flags: ::console_core_application_programming_interface_compatibility::NativeSize,
  },
}

impl fmt::Display for ToPathError {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match self {
      Self::ContourOrder(ix) => write!(
        f,
        "Contour end point at index {ix} was less than preceding end point"
      ),
      Self::ExpectedQuad(ix) => write!(f, "Expected quadatic off-curve point at index {ix}"),
      Self::ExpectedQuadOrOnCurve(ix) => write!(
        f,
        "Expected quadatic off-curve or on-curve point at index {ix}"
      ),
      Self::ExpectedCubic(ix) => write!(f, "Expected cubic off-curve point at index {ix}"),
      Self::PointFlagMismatch {
        num_points,
        num_flags,
      } => write!(
        f,
        "Number of points ({num_points}) and flags ({num_flags}) must match"
      ),
    }
  }
}

impl core::error::Error for ToPathError {}

#[doc = " Converts a `glyf` outline described by points, flags and contour end points"]
#[doc = " to a sequence of path elements and invokes the appropriate callback on the"]
#[doc = " given pen for each."]
#[doc = ""]
#[doc = " The input points can have any coordinate type that implements"]
#[doc = " [`PointCoord`]. Output points are always generated in `f32`."]
#[doc = ""]
#[doc = " This is roughly equivalent to [`FT_Outline_Decompose`](https://freetype.org/freetype2/docs/reference/ft2-outline_processing.html#ft_outline_decompose)."]
#[doc = ""]
#[doc = " See [`contour_to_path`] for a more general function that takes an iterator"]
#[doc = " if your outline data is in a different format."]
pub(crate) fn to_path<C: PointCoord>(
  points: &[Point<C>],
  flags: &[PointFlags],
  contours: &[u16],
  path_style: PathStyle,
  pen: &mut impl OutlinePen,
) -> Result<(), ToPathError> {
  let mut start_ix = 0;

  for (contour_ix, contours_element) in contours.iter().enumerate() {
    let end_ix = {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u64>(*contours_element);
      migrated_value
    };

    match crate::explicit_answers::Alternatives::from(
      (end_ix) < start_ix
        || (end_ix) >= {
          let Ok(length) = console_core_number_conversion::fixed_index(points.len());
          length
        },
    ) {
      crate::explicit_answers::Alternatives::Any => {
        return Err(ToPathError::ContourOrder(contour_ix));
      }
      crate::explicit_answers::Alternatives::None => {}
    }

    let Ok(indices_inclusive) =
      console_core_number_conversion::indices_inclusive(start_ix..=end_ix);
    let points_2 = points
      .get(indices_inclusive.clone())
      .ok_or(ToPathError::ContourOrder(contour_ix))?;
    let flags_2 = flags
      .get(indices_inclusive)
      .ok_or(ToPathError::PointFlagMismatch {
        num_points: points_2.len(),
        num_flags: flags.len(),
      })?;
    let endpoint = |(point, flags_3): (&Point<C>, &PointFlags)| ContourPoint {
      x: point.x,
      y: point.y,
      flags: *flags_3,
    };
    let first_point = points_2
      .first()
      .zip(flags_2.first())
      .map(endpoint)
      .ok_or(ToPathError::ContourOrder(contour_ix))?;
    let last_point = points_2
      .last()
      .zip(flags_2.last())
      .map(endpoint)
      .ok_or(ToPathError::ContourOrder(contour_ix))?;
    contour_to_path(
      points_2
        .iter()
        .zip(flags_2)
        .map(|(point, flags_4)| ContourPoint {
          x: point.x,
          y: point.y,
          flags: *flags_4,
        }),
      first_point,
      last_point,
      path_style,
      pen,
    )
    .map_err(|e| {
      let Ok(start) = console_core_number_conversion::index(start_ix);

      match &e {
        ToPathError::ExpectedCubic(ix) => ToPathError::ExpectedCubic(ix.wrapping_add(start)),
        ToPathError::ExpectedQuad(ix) => ToPathError::ExpectedQuad(ix.wrapping_add(start)),
        ToPathError::ExpectedQuadOrOnCurve(ix) => {
          ToPathError::ExpectedQuadOrOnCurve(ix.wrapping_add(start))
        }
        ToPathError::ContourOrder(_) | ToPathError::PointFlagMismatch { .. } => e,
      }
    })?;
    start_ix = end_ix.within_limits_add(1);
  }

  Ok(())
}

#[doc = " Combination of point coordinates and flags."]
#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct ContourPoint<T> {
  pub x: T,
  pub y: T,
  pub flags: PointFlags,
}

impl<T> ContourPoint<T>
where
  T: PointCoord,
{
  #[must_use]
  fn point_f32(&self) -> core::result::Result<Point<f32>, console_core_never::Never> {
    let Ok(value) = Point::new(self.x.to_f32(), self.y.to_f32());

    Ok(value)
  }

  #[must_use]
  fn midpoint(
    &self,
    other: Self,
  ) -> core::result::Result<ContourPoint<T>, console_core_never::Never> {
    let (x, y) = (self.x.midpoint(other.x), self.y.midpoint(other.y));

    Ok(Self {
      x,
      y,
      flags: other.flags,
    })
  }
}

#[doc = " Generates a path from an iterator of contour points."]
#[doc = ""]
#[doc = " Note that this requires the last point of the contour to be passed"]
#[doc = " separately to support FreeType style path conversion when the contour"]
#[doc = " begins with an off curve point. The points iterator should still"]
#[doc = " yield the last point as well."]
#[doc = ""]
#[doc = " This is more general than [`to_path`] and exists to support cases (such as"]
#[doc = " autohinting) where the source outline data is in a different format."]
#[inline(always)]
pub(crate) fn contour_to_path<C: PointCoord>(
  points: impl ExactSizeIterator<Item = ContourPoint<C>>,
  first_point: ContourPoint<C>,
  last_point: ContourPoint<C>,
  style: PathStyle,
  pen: &mut impl OutlinePen,
) -> Result<(), ToPathError> {
  match first_point.flags.point_control() {
    PointControl::Cubic => {
      return Err(ToPathError::ExpectedQuadOrOnCurve(0));
    }
    PointControl::Quadratic | PointControl::None => {}
  }

  match style {
    PathStyle::FreeType => contour_to_path_freetype(points, first_point, last_point, pen),
    PathStyle::HarfBuzz => contour_to_path_harfbuzz(points, first_point, pen),
  }
}

fn contour_to_path_freetype<C: PointCoord>(
  points: impl ExactSizeIterator<Item = ContourPoint<C>>,
  first_point: ContourPoint<C>,
  last_point: ContourPoint<C>,
  pen: &mut impl OutlinePen,
) -> Result<(), ToPathError> {
  let mut points_2 = points.enumerate();

  let mut omit_last = false;

  let start_point = match first_point.flags.point_control() {
    PointControl::Quadratic => match last_point.flags.curve_membership() {
      CurveMembership::OnCurve => {
        omit_last = true;
        last_point
      }
      CurveMembership::OffCurve => {
        let Ok(explicit_value) = last_point.midpoint(first_point);
        explicit_value
      }
    },
    PointControl::Cubic | PointControl::None => {
      points_2.next();
      first_point
    }
  };
  let Ok(point) = start_point.point_f32();
  pen.move_to(point.x, point.y);
  let mut state = PendingState::default();

  let Ok(available) = console_core_number_conversion::fixed_index(points_2.len());
  let count = match crate::explicit_answers::Flag::from(omit_last) {
    crate::explicit_answers::Flag::Set => available.within_limits_subtract(1),
    crate::explicit_answers::Flag::Clear => available,
  };

  let Ok(limit) = console_core_number_conversion::index(count);

  for (ix, point_2) in points_2.take(limit) {
    let Ok(index) = console_core_number_conversion::fixed_index(ix);
    state.emit(index, point_2, pen)?;
  }

  state.finish(0, start_point, pen)?;
  Ok(())
}

fn contour_to_path_harfbuzz<C: PointCoord>(
  points: impl ExactSizeIterator<Item = ContourPoint<C>>,
  first_point: ContourPoint<C>,
  pen: &mut impl OutlinePen,
) -> Result<(), ToPathError> {
  let mut points_2 = points.enumerate().peekable();

  let mut trailing_points = [None; 2];

  let start_point = match first_point.flags.point_control() {
    PointControl::Quadratic => {
      points_2.next();

      let next_point = match points_2.peek().copied() {
        Some((_, point)) => point,
        None => return Ok(()),
      };

      match next_point.flags.curve_membership() {
        CurveMembership::OnCurve => {
          points_2.next();
          trailing_points = [Some((0, first_point)), Some((1, next_point))];

          next_point
        }
        CurveMembership::OffCurve => {
          trailing_points = [Some((0, first_point)), None];

          {
            let Ok(explicit_value) = first_point.midpoint(next_point);
            explicit_value
          }
        }
      }
    }
    PointControl::Cubic | PointControl::None => {
      points_2.next();
      first_point
    }
  };
  let Ok(point) = start_point.point_f32();
  pen.move_to(point.x, point.y);
  let mut state = PendingState::default();

  for (ix, point_2) in points_2 {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(ix);
    state.emit(fixed_index, point_2, pen)?;
  }

  for (ix, point_3) in trailing_points.iter().flat_map(|x| *x) {
    state.emit(ix, point_3, pen)?;
  }

  state.finish(0, start_point, pen)?;
  Ok(())
}

#[derive(Copy, Clone, Default)]
enum PendingState<C> {
  #[doc = " No pending points."]
  #[default]
  Empty,
  #[doc = " Pending off-curve quad point."]
  PendingQuad(ContourPoint<C>),
  #[doc = " Single pending off-curve cubic point."]
  PendingCubic(ContourPoint<C>),
  #[doc = " Two pending off-curve cubic points."]
  TwoPendingCubics(ContourPoint<C>, ContourPoint<C>),
}

impl<C> PendingState<C>
where
  C: PointCoord,
{
  #[inline(always)]
  fn emit(
    &mut self,
    ix: u64,
    point: ContourPoint<C>,
    pen: &mut impl OutlinePen,
  ) -> Result<(), ToPathError> {
    match (*self, point.flags.point_control()) {
      (Self::Empty, PointControl::Quadratic) => *self = Self::PendingQuad(point),
      (Self::Empty, PointControl::Cubic) => *self = Self::PendingCubic(point),
      (Self::Empty, PointControl::None) => {
        let Ok(p) = point.point_f32();

        pen.line_to(p.x, p.y);
      }
      (Self::PendingQuad(quad), PointControl::Quadratic) => {
        let Ok(c0) = quad.point_f32();
        let Ok(p) = ({
          let Ok(explicit_value) = quad.midpoint(point);
          explicit_value
        })
        .point_f32();
        pen.quad_to(c0.x, c0.y, p.x, p.y);
        *self = Self::PendingQuad(point);
      }
      (Self::PendingQuad(_), PointControl::Cubic) => {
        return Err(ToPathError::ExpectedQuadOrOnCurve({
          let Ok(converted) = console_core_number_conversion::index(ix);
          converted
        }));
      }
      (Self::PendingQuad(quad), PointControl::None) => {
        let Ok(c0) = quad.point_f32();
        let Ok(p) = point.point_f32();
        pen.quad_to(c0.x, c0.y, p.x, p.y);
        *self = Self::Empty;
      }
      (Self::PendingCubic(cubic), PointControl::Cubic) => {
        *self = Self::TwoPendingCubics(cubic, point);
      }
      (Self::PendingCubic(_), PointControl::Quadratic | PointControl::None)
      | (Self::TwoPendingCubics(_, _), PointControl::Quadratic) => {
        return Err(ToPathError::ExpectedCubic({
          let Ok(converted) = console_core_number_conversion::index(ix);
          converted
        }));
      }
      (Self::TwoPendingCubics(cubic0, cubic1), PointControl::Cubic) => {
        let Ok(c0) = cubic0.point_f32();
        let Ok(c1) = cubic1.point_f32();
        let Ok(p) = ({
          let Ok(explicit_value) = cubic1.midpoint(point);
          explicit_value
        })
        .point_f32();
        pen.curve_to(c0.x, c0.y, c1.x, c1.y, p.x, p.y);
        *self = Self::PendingCubic(point);
      }
      (Self::TwoPendingCubics(cubic0, cubic1), PointControl::None) => {
        let Ok(c0) = cubic0.point_f32();
        let Ok(c1) = cubic1.point_f32();
        let Ok(p) = point.point_f32();
        pen.curve_to(c0.x, c0.y, c1.x, c1.y, p.x, p.y);
        *self = Self::Empty;
      }
    }

    Ok(())
  }

  fn finish(
    mut self,
    start_ix: u64,
    mut start_point: ContourPoint<C>,
    pen: &mut impl OutlinePen,
  ) -> Result<(), ToPathError> {
    match self {
      Self::Empty => {}
      Self::PendingQuad(_) | Self::PendingCubic(_) | Self::TwoPendingCubics(..) => {
        start_point.flags = PointFlags::on_curve();
        self.emit(start_ix, start_point, pen)?;
      }
    }

    pen.close();
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::{super::pen::SvgPen, *};
  use console_core_font_reading::types::F26Dot6;

  fn assert_off_curve_path_to_svg(
    expected: &str,
    path_style: PathStyle,
    contour_kind: crate::explicit_answers::ContourKind,
  ) -> core::result::Result<(), crate::outline::error::DrawError> {
    let all_off_curve = matches!(
      contour_kind,
      crate::explicit_answers::ContourKind::AllOffCurve
    );

    #[must_use]
    fn pt(
      console_core_font_reading::types::Point { x, y }: console_core_font_reading::types::Point<
        i32,
      >,
    ) -> core::result::Result<Point<F26Dot6>, console_core_never::Never> {
      let Ok(value) = ({
        let Ok(value) = Point::new(x, y);
        value
      })
      .map(|input| {
        let Ok(value) = F26Dot6::from_bits(input);
        value
      });

      Ok(value)
    }

    let mut flags = [PointFlags::off_curve_quad(); 4];

    match crate::explicit_answers::Flag::from(all_off_curve) {
      crate::explicit_answers::Flag::Clear => {
        *{
          let [_, _explicit_part, ..] = &mut flags;
          _explicit_part
        } = PointFlags::on_curve();
      }
      crate::explicit_answers::Flag::Set => {}
    }

    let contours = [3];

    let points = [
      ({
        let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x: 640, y: 128 });
        explicit_value
      }),
      ({
        let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x: 256, y: 64 });
        explicit_value
      }),
      ({
        let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x: 640, y: 64 });
        explicit_value
      }),
      ({
        let Ok(explicit_value) = pt(console_core_font_reading::types::Point { x: 128, y: 128 });
        explicit_value
      }),
    ];
    let mut pen = SvgPen::with_precision(1);
    to_path(&points, &flags, &contours, path_style, &mut pen)?;
    assert_eq!(pen.as_ref(), expected);

    Ok(())
  }

  #[test]
  fn all_off_curve_to_path_scan_backward() -> Result<(), crate::outline::error::DrawError> {
    assert_off_curve_path_to_svg(
      "M6.0,2.0 Q10.0,2.0 7.0,1.5 Q4.0,1.0 7.0,1.0 Q10.0,1.0 6.0,1.5 Q2.0,2.0 6.0,2.0 Z",
      PathStyle::FreeType,
      crate::explicit_answers::ContourKind::AllOffCurve,
    )?;
    Ok(())
  }

  #[test]
  fn all_off_curve_to_path_scan_forward() -> Result<(), crate::outline::error::DrawError> {
    assert_off_curve_path_to_svg(
      "M7.0,1.5 Q4.0,1.0 7.0,1.0 Q10.0,1.0 6.0,1.5 Q2.0,2.0 6.0,2.0 Q10.0,2.0 7.0,1.5 Z",
      PathStyle::HarfBuzz,
      crate::explicit_answers::ContourKind::AllOffCurve,
    )?;
    Ok(())
  }

  #[test]
  fn start_off_curve_to_path_scan_backward() -> Result<(), crate::outline::error::DrawError> {
    assert_off_curve_path_to_svg(
      "M6.0,2.0 Q10.0,2.0 4.0,1.0 Q10.0,1.0 6.0,1.5 Q2.0,2.0 6.0,2.0 Z",
      PathStyle::FreeType,
      crate::explicit_answers::ContourKind::Mixed,
    )?;
    Ok(())
  }

  #[test]
  fn start_off_curve_to_path_scan_forward() -> Result<(), crate::outline::error::DrawError> {
    assert_off_curve_path_to_svg(
      "M4.0,1.0 Q10.0,1.0 6.0,1.5 Q2.0,2.0 6.0,2.0 Q10.0,2.0 4.0,1.0 Z",
      PathStyle::HarfBuzz,
      crate::explicit_answers::ContourKind::Mixed,
    )?;
    Ok(())
  }
}
