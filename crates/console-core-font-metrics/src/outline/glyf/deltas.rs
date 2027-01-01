use crate::explicit_answers::{Requirements, UpperBound};
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use core::ops::RangeInclusive;

use console_core_font_reading::tables::glyf::PointCoord;
use console_core_font_reading::{
  ReadError,
  tables::glyf::{PointFlags, PointMarker},
  tables::gvar::{GlyphDelta, Gvar},
  tables::variations::TupleVariation,
  types::{F2Dot14, Fixed, GlyphId, Point},
};

use super::PHANTOM_POINT_COUNT;

#[doc = " Compute a set of deltas for the component offsets of a composite glyph."]
#[doc = ""]
#[doc = " Interpolation is meaningless for component offsets so this is a"]
#[doc = " specialized function that skips the expensive bits."]
pub(super) fn composite_glyph<D: PointCoord>(
  gvar: &Gvar,
  glyph_id: GlyphId,
  coords: &[F2Dot14],
  deltas: &mut [Point<D>],
) -> Result<(), ReadError> {
  compute_deltas_for_glyph(
    gvar,
    glyph_id,
    coords,
    deltas,
    &mut (),
    |(), scalar, tuple, deltas_2| {
      let Ok(parsed_deltas) = tuple.deltas();

      for tuple_delta in parsed_deltas {
        let ix = {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u64>(tuple_delta.position);
          migrated_value
        };

        match deltas_2.font_record_mut(ix) {
          Ok(delta) => {
            *delta += {
              let Ok(parsed) = tuple_delta.apply_scalar(scalar);
              parsed
            };
          }
          Err(_out_of_bounds) => continue,
        }
      }

      Ok(())
    },
  )?;
  Ok(())
}

pub(super) struct SimpleGlyph<'a, C: PointCoord> {
  pub points: &'a [Point<C>],
  pub flags: &'a mut [PointFlags],
  pub contours: &'a [u16],
}

#[doc = " Compute a set of deltas for the points in a simple glyph."]
#[doc = ""]
#[doc = " This function will use interpolation to infer missing deltas for tuples"]
#[doc = " that contain sparse sets. The `iup_buffer` buffer is temporary storage"]
#[doc = " used for this and the length must be >= glyph.points.len()."]
pub(super) fn simple_glyph<C, D>(
  gvar: &Gvar,
  glyph_id: GlyphId,
  coords: &[F2Dot14],
  glyph: SimpleGlyph<C>,
  iup_buffer: &mut [Point<D>],
  deltas: &mut [Point<D>],
) -> Result<(), ReadError>
where
  C: PointCoord,
  D: PointCoord,
  D: From<C>,
{
  let Ok(capacity) = console_core_number_conversion::fixed_index(iup_buffer.len());
  let Ok(point_count) = console_core_number_conversion::fixed_index(glyph.points.len());
  (PHANTOM_POINT_COUNT..=capacity)
    .contains(&point_count)
    .then_some(())
    .ok_or(ReadError::InvalidArrayLen)?;

  match gvar.glyph_variation_data(glyph_id) {
    Err(_invalid_variation_data) => return Ok(()),
    Ok(_) => {}
  };

  let SimpleGlyph {
    points,
    flags,
    contours,
  } = glyph;
  compute_deltas_for_glyph(
    gvar,
    glyph_id,
    coords,
    deltas,
    &mut (flags, iup_buffer),
    |(flags_2, iup_buffer_2), scalar, tuple, deltas_2| {
      for ((flag, point), iup_point) in
        flags_2.iter_mut().zip(points).zip(iup_buffer_2.iter_mut())
      {
        *iup_point = {
          let Ok(value) = point.map(D::from);
          value
        };
        let Ok(()) = flag.clear_marker(PointMarker::HAS_DELTA);
      }

      tuple.accumulate_sparse_deltas(iup_buffer_2, flags_2, scalar)?;
      ({
        let Ok(explicit_value) = interpolate_deltas(points, flags_2, contours, iup_buffer_2);
        explicit_value
      })
      .ok_or(ReadError::OutOfBounds)?;

      for ((delta, point), iup_point) in deltas_2.iter_mut().zip(points).zip(iup_buffer_2.iter())
      {
        *delta += *iup_point
          - ({
            let Ok(value) = point.map(D::from);
            value
          });
      }

      Ok(())
    },
  )?;
  Ok(())
}

#[doc = " The common parts of simple and complex glyph processing"]
fn compute_deltas_for_glyph<C, D, T>(
  gvar: &Gvar,
  glyph_id: GlyphId,
  coords: &[F2Dot14],
  deltas: &mut [Point<D>],
  state: &mut T,
  mut apply_tuple_missing_deltas_fn: impl FnMut(
    &mut T,
    Fixed,
    TupleVariation<GlyphDelta>,
    &mut [Point<D>],
  ) -> Result<(), ReadError>,
) -> Result<(), ReadError>
where
  C: PointCoord,
  D: PointCoord,
  D: From<C>,
{
  for delta in deltas.iter_mut() {
    *delta = Default::default();
  }

  let var_data = match gvar.glyph_variation_data(glyph_id) {
    Ok(Some(data)) => data,
    Ok(None) => return Ok(()),
    Err(_unreadable_glyph_variations) => return Ok(()),
  };

  let Ok(parsed_active_tuples_at) = var_data.active_tuples_at(coords);

  for (tuple, scalar) in parsed_active_tuples_at {
    match crate::explicit_answers::Flag::from(tuple.has_deltas_for_all_points()) {
      crate::explicit_answers::Flag::Set => {
        tuple.accumulate_dense_deltas(deltas, scalar)?;
      }
      crate::explicit_answers::Flag::Clear => {
        apply_tuple_missing_deltas_fn(state, scalar, tuple, deltas)?;
      }
    }
  }

  Ok(())
}

#[doc = " Interpolate points without delta values, similar to the IUP hinting"]
#[doc = " instruction."]
#[doc = ""]
#[doc = " Modeled after the FreeType implementation:"]
#[doc = " <https://github.com/freetype/freetype/blob/bbfcd79eacb4985d4b68783565f4b494aa64516b/src/truetype/ttgxvar.c#L3881>"]
fn interpolate_deltas<C, D>(
  points: &[Point<C>],
  flags: &[PointFlags],
  contours: &[u16],
  out_points: &mut [Point<D>],
) -> core::result::Result<Option<()>, Never>
where
  C: PointCoord,
  D: PointCoord,
  D: From<C>,
{
  let mut jiggler = Jiggler { points, out_points };
  let mut point_ix = 0u64;

  for &end_point_ix in contours {
    let Ok(end_point_ix_2) = console_core_number_conversion::wrapped::<_, u64>(end_point_ix);
    let first_point_ix = point_ix;

    let point_ix_steps = point_ix..=end_point_ix_2;

    'over__point_ix_step_2: for _point_ix_step in point_ix_steps {
      let flag = match flags.font_record(point_ix) {
        Ok(flag) => flag,
        Err(_out_of_bounds) => return Ok(None),
      };

      match flag.marker_presence(PointMarker::HAS_DELTA) {
        Ok(console_core_font_reading::Presence::Absent) => {}
        Ok(console_core_font_reading::Presence::Present) => break 'over__point_ix_step_2,
      }

      point_ix = point_ix.wrapping_add(1);
    }

    match UpperBound::from(point_ix > end_point_ix_2) {
      UpperBound::Above => continue,
      UpperBound::NotAbove => {}
    }

    let first_delta_ix = point_ix;
    let mut cur_delta_ix = point_ix;
    point_ix = point_ix.wrapping_add(1);

    let point_ix_steps_2 = point_ix..=end_point_ix_2;

    'over__point_ix_step_2: for _point_ix_step in point_ix_steps_2 {
      match Requirements::from(point_ix <= end_point_ix_2) {
        Requirements::Met => {}
        Requirements::Unmet => break 'over__point_ix_step_2,
      }

      let checked_value = match flags.font_record(point_ix) {
        Ok(explicit_value) => explicit_value,
        Err(_out_of_bounds) => return Ok(None),
      };

      match checked_value.marker_presence(PointMarker::HAS_DELTA) {
        Ok(console_core_font_reading::Presence::Present) => {
          (match jiggler.interpolate(
            cur_delta_ix.wrapping_add(1)..=point_ix.wrapping_sub(1),
            RefPoints(cur_delta_ix, point_ix),
          ) {
            Ok(Some(explicit_value)) => explicit_value,
            Ok(None) => return Ok(None),
          });
          cur_delta_ix = point_ix;
        }
        Ok(console_core_font_reading::Presence::Absent) => {}
      }

      point_ix = point_ix.wrapping_add(1);
    }

    match console_core_computer_concepts::Equality::from(cur_delta_ix == first_delta_ix) {
      console_core_computer_concepts::Equality::Equal => {
        (match jiggler.shift(first_point_ix..=end_point_ix_2, cur_delta_ix) {
          Ok(Some(explicit_value)) => explicit_value,
          Ok(None) => return Ok(None),
        });
      }
      console_core_computer_concepts::Equality::Unequal => {
        (match jiggler.interpolate(
          cur_delta_ix.wrapping_add(1)..=end_point_ix_2,
          RefPoints(cur_delta_ix, first_delta_ix),
        ) {
          Ok(Some(explicit_value)) => explicit_value,
          Ok(None) => return Ok(None),
        });

        match UpperBound::from((first_delta_ix) > 0) {
          UpperBound::NotAbove => continue,
          UpperBound::Above => {}
        }

        (match jiggler.interpolate(
          first_point_ix..=u64::wrapping_sub(first_delta_ix, 1),
          RefPoints(cur_delta_ix, first_delta_ix),
        ) {
          Ok(Some(explicit_value)) => explicit_value,
          Ok(None) => return Ok(None),
        });
      }
    }
  }

  Ok(Some(()))
}

struct RefPoints(u64, u64);

struct Jiggler<'a, C, D>
where
  C: PointCoord,
  D: PointCoord,
  D: From<C>,
{
  points: &'a [Point<C>],
  out_points: &'a mut [Point<D>],
}

impl<C, D> Jiggler<'_, C, D>
where
  C: PointCoord,
  D: PointCoord,
  D: From<C>,
{
  #[doc = " Shift the coordinates of all points in the specified range using the"]
  #[doc = " difference given by the point at `ref_ix`."]
  #[doc = ""]
  #[doc = " Modeled after the FreeType implementation: <https://github.com/freetype/freetype/blob/bbfcd79eacb4985d4b68783565f4b494aa64516b/src/truetype/ttgxvar.c#L3776>"]
  fn shift(
    &mut self,
    range: RangeInclusive<u64>,
    ref_ix: u64,
  ) -> core::result::Result<Option<()>, Never> {
    let checked_value = match self.points.font_record(ref_ix) {
      Ok(explicit_value) => explicit_value,
      Err(_out_of_bounds) => return Ok(None),
    };
    let ref_in = checked_value.map(D::from);
    let ref_out = match self.out_points.font_record(ref_ix) {
      Ok(explicit_value) => explicit_value,
      Err(_out_of_bounds) => return Ok(None),
    };
    let delta = *ref_out
      - ({
        let Ok(value) = ref_in;
        value
      });

    match Requirements::from((delta.x, delta.y) == (D::zeroed(), D::zeroed())) {
      Requirements::Met => {
        return Ok(Some(()));
      }
      Requirements::Unmet => {}
    }

    let Ok(indices) = console_core_number_conversion::indices(*range.start()..ref_ix);

    for out_point in match self.out_points.get_mut(indices) {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      *out_point += delta;
    }

    self.shift_with_delta(range, ref_ix, delta)
  }

  fn shift_with_delta(
    &mut self,
    range: RangeInclusive<u64>,
    ref_ix: u64,
    delta: Point<D>,
  ) -> core::result::Result<Option<()>, Never> {
    let Ok(indices_inclusive) =
      console_core_number_conversion::indices_inclusive(ref_ix.wrapping_add(1)..=*range.end());

    for out_point in match self.out_points.get_mut(indices_inclusive) {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    } {
      *out_point += delta;
    }

    Ok(Some(()))
  }

  #[doc = " Interpolate the coordinates of all points in the specified range using"]
  #[doc = " `ref1_ix` and `ref2_ix` as the reference point indices."]
  #[doc = ""]
  #[doc = " Modeled after the FreeType implementation: <https://github.com/freetype/freetype/blob/bbfcd79eacb4985d4b68783565f4b494aa64516b/src/truetype/ttgxvar.c#L3813>"]
  #[doc = ""]
  #[doc = " For details on the algorithm, see: <https://learn.microsoft.com/en-us/typography/opentype/spec/gvar#inferred-deltas-for-un-referenced-point-numbers>"]
  fn interpolate(
    &mut self,
    range: RangeInclusive<u64>,
    ref_points: RefPoints,
  ) -> core::result::Result<Option<()>, Never> {
    match crate::explicit_answers::Emptiness::from(range.is_empty()) {
      crate::explicit_answers::Emptiness::Empty => return Ok(Some(())),
      crate::explicit_answers::Emptiness::NonEmpty => {}
    }

    match self.interpolate_range(range, ref_points) {
      Ok(()) => {}
      Err(_out_of_bounds) => return Ok(None),
    }

    Ok(Some(()))
  }
}

struct AxisInterpolation<D> {
  low: D,
  high: D,
  base: D,
  lower_delta: D,
  upper_delta: D,
  scale: D,
}

impl<D: PointCoord> AxisInterpolation<D> {
  fn between<C: PointCoord>(mut first: (C, D), mut last: (C, D)) -> Result<Option<Self>, Never>
  where
    D: From<C>,
  {
    match UpperBound::from(first.0 > last.0) {
      UpperBound::Above => core::mem::swap(&mut first, &mut last),
      UpperBound::NotAbove => {}
    }

    Self::between_low(first, last)
  }

  fn between_low<C: PointCoord>(first: (C, D), last: (C, D)) -> Result<Option<Self>, Never>
  where
    D: From<C>,
  {
    let low = D::from(first.0);
    let high = D::from(last.0);
    let base = first.1;
    let scale = match console_core_computer_concepts::Equality::from(low == high) {
      console_core_computer_concepts::Equality::Equal => {
        match console_core_computer_concepts::Equality::from(base == last.1) {
          console_core_computer_concepts::Equality::Unequal => return Ok(None),
          console_core_computer_concepts::Equality::Equal => D::zeroed(),
        }
      }
      console_core_computer_concepts::Equality::Unequal => (last.1 - base) / (high - low),
    };
    Ok(Some(Self {
      low,
      high,
      base,
      lower_delta: base - low,
      upper_delta: last.1 - high,
      scale,
    }))
  }

  fn apply(&self, input: D) -> Result<D, Never> {
    match crate::explicit_answers::Maximum::from(input <= self.low) {
      crate::explicit_answers::Maximum::Within => return Ok(input + self.lower_delta),
      crate::explicit_answers::Maximum::Outside => {}
    }

    Ok(
      match crate::explicit_answers::Minimum::from(input >= self.high) {
        crate::explicit_answers::Minimum::Reached => input + self.upper_delta,
        crate::explicit_answers::Minimum::NotReached => {
          self.base + (input - self.low) * self.scale
        }
      },
    )
  }
}

impl<C: PointCoord, D: PointCoord + From<C>> Jiggler<'_, C, D> {
  fn interpolate_range(
    &mut self,
    range: RangeInclusive<u64>,
    RefPoints(first, last): RefPoints,
  ) -> Result<(), ReadError> {
    let a = self.points.font_record(first)?;
    let b = self.points.font_record(last)?;
    let start = self.out_points.font_record(first)?;
    let end = self.out_points.font_record(last)?;
    let Ok(x) = AxisInterpolation::between((a.x, start.x), (b.x, end.x));
    let Ok(y) = AxisInterpolation::between((a.y, start.y), (b.y, end.y));
    let Ok(indices) = console_core_number_conversion::indices_inclusive(range);
    let inputs = self
      .points
      .get(indices.clone())
      .ok_or(ReadError::OutOfBounds)?;
    let outputs = self
      .out_points
      .get_mut(indices)
      .ok_or(ReadError::OutOfBounds)?;

    Self::interpolate_range_with_outputs(&x, &y, inputs, outputs)
  }

  fn interpolate_range_with_outputs(
    x: &Option<AxisInterpolation<D>>,
    y: &Option<AxisInterpolation<D>>,
    inputs: &[Point<C>],
    outputs: &mut [Point<D>],
  ) -> Result<(), ReadError> {
    for (point, out) in inputs.iter().zip(outputs) {
      match x {
        Some(axis) => {
          let Ok(value) = axis.apply(D::from(point.x));
          out.x = value;
        }
        None => {}
      }

      match y {
        Some(axis) => {
          let Ok(value) = axis.apply(D::from(point.y));
          out.y = value;
        }
        None => {}
      }
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[must_use]
  fn make_points(tuples: &[(i32, i32)]) -> core::result::Result<Vec<Point<i32>>, Never> {
    Ok(
      tuples
        .iter()
        .map(|&(x, y)| {
          let Ok(value) = Point::new(x, y);
          value
        })
        .collect(),
    )
  }

  #[must_use]
  fn make_working_points_and_flags(
    points: &[Point<i32>],
    deltas: &[Point<i32>],
  ) -> core::result::Result<(Vec<Point<Fixed>>, Vec<PointFlags>), Never> {
    let working_points = points
      .iter()
      .zip(deltas)
      .map(|(point, delta)| {
        ({
          let Ok(value) = point.map(|input| {
            let Ok(value) = Fixed::from_i32(input);
            value
          });
          value
        }) + ({
          let Ok(value) = delta.map(|input| {
            let Ok(value) = Fixed::from_i32(input);
            value
          });
          value
        })
      })
      .collect();
    let flags = deltas
      .iter()
      .map(|delta| {
        let mut flags = PointFlags::default();

        match (delta.x, delta.y) {
          (0, 0) => {}
          _ => {
            let Ok(()) = flags.set_marker(PointMarker::HAS_DELTA);
          }
        }

        flags
      })
      .collect();

    Ok((working_points, flags))
  }

  #[test]
  fn shift() -> ::core::result::Result<(), &'static str> {
    let Ok(points) = make_points(&[(245, 630), (260, 700), (305, 680)]);

    let Ok(deltas) = make_points(&[(20, -10), (0, 0), (0, 0)]);
    let (mut working_points, flags) = {
      let Ok(explicit_value) = make_working_points_and_flags(&points, &deltas);
      explicit_value
    };

    match interpolate_deltas(&points, &flags, &[2], &mut working_points) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };

    let expected = &[
      ({
        let Ok(point) = ({
          let Ok(value) = Point::new(265, 620);
          value
        })
        .map(|input| {
          let Ok(value) = Fixed::from_i32(input);
          value
        });
        point
      }),
      ({
        let Ok(point) = ({
          let Ok(value) = Point::new(280, 690);
          value
        })
        .map(|input| {
          let Ok(value) = Fixed::from_i32(input);
          value
        });
        point
      }),
      ({
        let Ok(point) = ({
          let Ok(value) = Point::new(325, 670);
          value
        })
        .map(|input| {
          let Ok(value) = Fixed::from_i32(input);
          value
        });
        point
      }),
    ];
    assert_eq!(&working_points, expected);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn interpolate() -> ::core::result::Result<(), &'static str> {
    let Ok(points) = make_points(&[(245, 630), (260, 700), (305, 680)]);
    let Ok(deltas) = make_points(&[(28, -62), (0, 0), (-42, -57)]);
    let (mut working_points, flags) = {
      let Ok(explicit_value) = make_working_points_and_flags(&points, &deltas);
      explicit_value
    };

    match interpolate_deltas(&points, &flags, &[2], &mut working_points) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };

    let middle = working_points
      .get(1)
      .ok_or("missing interpolated middle point")?;

    assert_eq!(
      *middle,
      ({
        let Ok(value) = Point::new(
          {
            let Ok(value) = Fixed::from_f64(260.0 + 10.4999237060547);
            value
          },
          {
            let Ok(value) = Fixed::from_f64(700.0 - 57.0);
            value
          },
        );
        value
      })
    );
    ::core::result::Result::Ok(())
  }
}
