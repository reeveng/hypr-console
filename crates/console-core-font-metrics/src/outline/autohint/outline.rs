//! Outline representation and helpers for autohinting.

use crate::explicit_answers::{
  AxisComparison, CornerShape, Flag, LowerBound, Maximum, Minimum, PatternMatch, Requirements,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::{
  super::{
    DrawError, LocationRef, OutlineGlyph, OutlinePen, path,
    pen::PathStyle,
    unscaled::{UnscaledOutlineSink, UnscaledPoint},
  },
  QuirksMode,
  metrics::Scale,
};
use alloc::vec::Vec;
use console_core_font_reading::{
  tables::glyf::{PointFlags, PointMarker},
  types::{F2Dot14, F26Dot6, Point},
};
use core::ops::Range;

#[doc = " Hinting directions."]
#[doc = ""]
#[doc = " The values are such that `dir1 + dir2 == 0` when the directions are"]
#[doc = " opposite."]
#[doc = ""]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
#[repr(i8)]
pub enum Direction {
  #[doc = " Undetermined direction."]
  #[default]
  None,
  #[doc = " Toward the right."]
  Right,
  #[doc = " Toward the left."]
  Left,
  #[doc = " Toward the top."]
  Up,
  #[doc = " Toward the bottom."]
  Down,
}

impl Direction {
  #[doc = " Computes a direction from a vector."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L751>"]
  #[must_use]
  pub fn new(
    crate::arguments::DirectionVector { dx, dy }: crate::arguments::DirectionVector,
  ) -> Result<Self, Never> {
    let (dir, long_arm, short_arm) = match ::core::cmp::Ord::cmp(
      &::core::convert::identity(dy),
      &::core::convert::identity(dx),
    ) {
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {
        match Minimum::from(dy >= (dx).wrapping_neg()) {
          Minimum::Reached => (Direction::Up, dy, dx),
          Minimum::NotReached => (Direction::Left, (dx).wrapping_neg(), dy),
        }
      }
      ::core::cmp::Ordering::Less => match Minimum::from(dy >= (dx).wrapping_neg()) {
        Minimum::Reached => (Direction::Right, dx, dy),
        Minimum::NotReached => (Direction::Down, (dy).wrapping_neg(), dx),
      },
    };

    Ok(
      match Maximum::from(long_arm <= i32::wrapping_mul(14, short_arm.abs())) {
        Maximum::Within => Direction::None,
        Maximum::Outside => dir,
      },
    )
  }

  #[must_use]
  pub fn is_opposite(
    self,
    other: Self,
  ) -> Result<crate::explicit_answers::DirectionRelation, Never> {
    use crate::explicit_answers::DirectionRelation;
    Ok(match (self, other) {
      (Self::Left, Self::Right)
      | (Self::Right, Self::Left)
      | (Self::Up, Self::Down)
      | (Self::Down, Self::Up) => DirectionRelation::Opposite,
      _ => DirectionRelation::Other,
    })
  }

  #[must_use]
  pub fn is_same_axis(self, other: Self) -> Result<AxisComparison, Never> {
    let Ok(first) = self.normalize();
    let Ok(second) = other.normalize();
    Ok(AxisComparison::from(first == second))
  }

  #[must_use]
  pub(crate) fn normalize(self) -> Result<Self, Never> {
    Ok(match self {
      Self::Left => Self::Right,
      Self::Down => Self::Up,
      Self::Right | Self::Up | Self::None => self,
    })
  }
}

#[doc = " The overall orientation of an outline."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum Orientation {
  Clockwise,
  CounterClockwise,
}

#[doc = " A contour point with its original, scaled and hinted positions and links to its neighbors."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.h#L239>"]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub(crate) struct HintPoint {
  #[doc = " Describes the type and hinting state of the point."]
  pub flags: PointFlags,
  #[doc = " X coordinate in font units."]
  pub fx: i32,
  #[doc = " Y coordinate in font units."]
  pub fy: i32,
  #[doc = " Scaled X coordinate."]
  pub ox: i32,
  #[doc = " Scaled Y coordinate."]
  pub oy: i32,
  #[doc = " Hinted X coordinate."]
  pub x: i32,
  #[doc = " Hinted Y coordinate."]
  pub y: i32,
  #[doc = " Direction of inwards vector."]
  pub in_dir: Direction,
  #[doc = " Direction of outwards vector."]
  pub out_dir: Direction,
  #[doc = " Context dependent coordinate."]
  pub u: i32,
  #[doc = " Context dependent coordinate."]
  pub v: i32,
  #[doc = " Index of next point in contour."]
  pub next_ix: u16,
  #[doc = " Index of previous point in contour."]
  pub prev_ix: u16,
}

impl HintPoint {
  #[must_use]
  pub fn is_on_curve(&self) -> Result<crate::explicit_answers::CurvePosition, Never> {
    Ok(crate::explicit_answers::CurvePosition::from(matches!(
      {
        let Ok(parsed) = self.flags.curve_membership();
        parsed
      },
      console_core_font_reading::tables::glyf::CurveMembership::OnCurve
    )))
  }

  #[doc = " Returns the index of the next point in the contour."]
  #[must_use]
  pub fn next(&self) -> Result<u64, Never> {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.next_ix);

    Ok(migrated_value)
  }

  #[doc = " Returns the index of the previous point in the contour."]
  #[must_use]
  pub fn prev(&self) -> Result<u64, Never> {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.prev_ix);

    Ok(migrated_value)
  }

  #[inline(always)]
  #[must_use]
  fn as_contour_point(&self) -> Result<path::ContourPoint<F26Dot6>, Never> {
    Ok(path::ContourPoint {
      x: ({
        let Ok(value) = F26Dot6::from_bits(self.x);
        value
      }),
      y: ({
        let Ok(value) = F26Dot6::from_bits(self.y);
        value
      }),
      flags: self.flags,
    })
  }
}

#[derive(Default)]
pub(crate) struct Outline {
  pub units_per_em: i32,
  pub orientation: Option<Orientation>,
  pub points: Vec<HintPoint>,
  pub contours: Vec<Contour>,
  pub advance: i32,
}

impl Outline {
  #[doc = " Fills the outline from the given glyph."]
  pub fn fill(
    &mut self,
    glyph: &OutlineGlyph,
    coords: &[F2Dot14],
    quirks: QuirksMode,
  ) -> Result<(), DrawError> {
    let Ok(()) = self.clear();
    let advance = glyph.draw_unscaled(
      {
        let Ok(explicit_value) = LocationRef::new(coords);
        explicit_value
      },
      None,
      self,
    )?;
    self.advance = advance;
    self.units_per_em = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>({
        let Ok(explicit_value) = glyph.units_per_em();
        explicit_value
      });
      migrated_value
    };

    let near_limit = i32::wrapping_div(i32::wrapping_mul(20, self.units_per_em), 2048);
    let Ok(()) = self.link_points();
    let Ok(()) = self.mark_near_points(near_limit);
    let Ok(()) = self.compute_directions(near_limit);
    let Ok(()) = self.simplify_topology();

    match Equality::from(quirks == QuirksMode::Aot) {
      Equality::Equal => {
        let Ok(()) = self.check_remaining_weak_points(
          |explicit_argument_0, explicit_argument_1, explicit_argument_2, explicit_argument_3| {
            matches!(
              {
                let Ok(explicit_value) = is_corner_flat_aot(crate::arguments::CornerVectors {
                  in_x: explicit_argument_0,
                  in_y: explicit_argument_1,
                  out_x: explicit_argument_2,
                  out_y: explicit_argument_3,
                });
                explicit_value
              },
              CornerShape::Flat
            )
          },
        );
      }
      Equality::Unequal => {
        let Ok(()) = self.check_remaining_weak_points(
          |explicit_argument_0, explicit_argument_1, explicit_argument_2, explicit_argument_3| {
            matches!(
              {
                let Ok(explicit_value) = is_corner_flat_jit(crate::arguments::CornerVectors {
                  in_x: explicit_argument_0,
                  in_y: explicit_argument_1,
                  out_x: explicit_argument_2,
                  out_y: explicit_argument_3,
                });
                explicit_value
              },
              CornerShape::Flat
            )
          },
        );
      }
    }

    let Ok(()) = self.compute_orientation();
    Ok(())
  }

  #[doc = " Applies dimension specific scaling factors and deltas to each"]
  #[doc = " point in the outline."]
  pub fn scale(&mut self, scale: &Scale) -> Result<(), Never> {
    use super::metrics::fixed_mul;

    for point in &mut self.points {
      let x = i32::wrapping_add(
        {
          let Ok(explicit_value) = fixed_mul(point.fx, scale.x_scale);
          explicit_value
        },
        scale.x_delta,
      );
      let y = i32::wrapping_add(
        {
          let Ok(explicit_value) = fixed_mul(point.fy, scale.y_scale);
          explicit_value
        },
        scale.y_delta,
      );
      point.ox = x;
      point.x = x;
      point.oy = y;
      point.y = y;
    }

    Ok(())
  }

  pub fn clear(&mut self) -> Result<(), Never> {
    self.units_per_em = 0;
    self.points.clear();
    self.contours.clear();
    self.advance = 0;

    Ok(())
  }

  pub fn to_path(
    &self,
    style: PathStyle,
    pen: &mut impl OutlinePen,
  ) -> Result<(), path::ToPathError> {
    for contour in &self.contours {
      let Ok(indices) = console_core_number_conversion::indices({
        let Ok(explicit_value) = contour.range();
        explicit_value
      });
      let points = match self.points.get(indices) {
        Some(points) => points,
        None => continue,
      };

      match (
        points.first().map(|explicit_argument_0| {
          let Ok(explicit_value) = HintPoint::as_contour_point(explicit_argument_0);
          explicit_value
        }),
        points.last().map(|explicit_argument_0| {
          let Ok(explicit_value) = HintPoint::as_contour_point(explicit_argument_0);
          explicit_value
        }),
      ) {
        (Some(first_point), Some(last_point)) => {
          path::contour_to_path(
            points.iter().map(|explicit_argument_0| {
              let Ok(explicit_value) = HintPoint::as_contour_point(explicit_argument_0);
              explicit_value
            }),
            first_point,
            last_point,
            style,
            pen,
          )?;
        }
        (None, _) | (_, None) => {}
      }
    }

    Ok(())
  }
}

impl Outline {
  #[doc = " Sets next and previous indices for each point."]
  fn link_points(&mut self) -> Result<(), Never> {
    let points = self.points.as_mut_slice();

    for contour in &self.contours {
      let Ok(indices) = console_core_number_conversion::indices({
        let Ok(explicit_value) = contour.range();
        explicit_value
      });
      let points_3 = match points.get_mut(indices) {
        Some(points_2) => points_2,
        None => continue,
      };
      let Ok(first_ix) = console_core_number_conversion::wrapped::<_, u16>({
        let Ok(explicit_value) = contour.first();
        explicit_value
      });
      let Ok(mut prev_ix) = console_core_number_conversion::wrapped::<_, u16>({
        let Ok(explicit_value) = contour.last();
        explicit_value
      });

      let Ok(()) = Self::link_points_for_contour(points_3, first_ix, &mut prev_ix);

      match points_3.last_mut() {
        Some(last) => last.next_ix = first_ix,
        None => continue,
      }
    }

    Ok(())
  }

  fn link_points_for_contour(
    points_3: &mut [HintPoint],
    first_ix: u16,
    prev_ix: &mut u16,
  ) -> Result<(), Never> {
    for (ix, point) in points_3.iter_mut().enumerate() {
      let ix_2 = u16::wrapping_add(
        {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(ix);
          migrated_value
        },
        first_ix,
      );
      point.prev_ix = *prev_ix;
      *prev_ix = ix_2;
      point.next_ix = u16::wrapping_add(ix_2, 1);
    }

    Ok(())
  }

  #[doc = " Computes the near flag for each contour."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L1017>"]
  fn mark_near_points(&mut self, near_limit: i32) -> Result<(), Never> {
    let points = self.points.as_mut_slice();

    for contour in &self.contours {
      let Ok(mut prev_ix) = contour.last();

      for ix in {
        let Ok(explicit_value) = contour.range();
        explicit_value
      } {
        let point = *match points.font_record(ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        };
        let prev = match points.font_record_mut(prev_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        };

        let Ok(()) = Self::mark_near_points_for_range(near_limit, point, prev);

        prev_ix = ix;
      }
    }

    Ok(())
  }

  fn mark_near_points_for_range(
    near_limit: i32,
    point: HintPoint,
    prev: &mut HintPoint,
  ) -> Result<(), Never> {
    let out_x = i32::wrapping_sub(point.fx, prev.fx);
    let out_y = i32::wrapping_sub(point.fy, prev.fy);

    match LowerBound::from(i32::wrapping_add(out_x.abs(), out_y.abs()) < near_limit) {
      LowerBound::Below => {
        let Ok(()) = prev.flags.set_marker(PointMarker::NEAR);
      }
      LowerBound::NotBelow => {}
    }

    Ok(())
  }

  #[doc = " Compute directions of in and out vectors."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L1064>"]
  fn compute_directions(&mut self, near_limit: i32) -> Result<(), Never> {
    let points = self.points.as_mut_slice();

    for contour in &self.contours {
      match contour_directions(contour, points, near_limit) {
        Ok(()) => {}
        Err(_out_of_bounds) => return Ok(()),
      }
    }

    Ok(())
  }

  #[doc = " Simplify so that we can identify local extrema more reliably."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L1181>"]
  fn simplify_topology(&mut self) -> Result<(), Never> {
    let points = self.points.as_mut_slice();

    let Ok(fixed_index) = console_core_number_conversion::fixed_index(points.len());

    for i in 0..fixed_index {
      let point = *match points.font_record(i) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };

      match point.flags.marker_presence(PointMarker::WEAK_INTERPOLATION) {
        Ok(console_core_font_reading::Presence::Present) => continue,
        Ok(console_core_font_reading::Presence::Absent) => {}
      }

      match Requirements::from(matches!(
        (point.in_dir, point.out_dir),
        (Direction::None, Direction::None)
      )) {
        Requirements::Unmet => continue,
        Requirements::Met => {}
      }

      let u_index = {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(point.u);
        migrated_value
      };
      let v_index = {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(point.v);
        migrated_value
      };
      let next_u = *match points.font_record(u_index) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      let prev_v = *match points.font_record(v_index) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      let in_x = i32::wrapping_sub(point.fx, prev_v.fx);
      let in_y = i32::wrapping_sub(point.fy, prev_v.fy);
      let out_x = i32::wrapping_sub(next_u.fx, point.fx);
      let out_y = i32::wrapping_sub(next_u.fy, point.fy);

      match (in_x ^ out_x, in_y ^ out_y) {
        (0.., 0..) => {}
        _ => continue,
      }

      let Ok(()) = match points.font_record_mut(i) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      }
      .flags
      .set_marker(PointMarker::WEAK_INTERPOLATION);
      match points.font_record_mut(v_index) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      }
      .u = {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(u_index);
        migrated_value
      };
      match points.font_record_mut(u_index) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      }
      .v = {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(v_index);
        migrated_value
      };
    }

    Ok(())
  }

  #[doc = " Check for remaining weak points."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L1226>"]
  fn check_remaining_weak_points(
    &mut self,
    is_corner_flat: impl Fn(i32, i32, i32, i32) -> bool,
  ) -> Result<(), Never> {
    let points = self.points.as_mut_slice();

    let Ok(fixed_index) = console_core_number_conversion::fixed_index(points.len());

    for i in 0..fixed_index {
      let point = *match points.font_record(i) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };

      match point.flags.marker_presence(PointMarker::WEAK_INTERPOLATION) {
        Ok(console_core_font_reading::Presence::Present) => continue,
        Ok(console_core_font_reading::Presence::Absent) => {}
      }

      let make_weak = match (
        {
          let Ok(parsed) = point.flags.curve_membership();
          parsed
        },
        point.in_dir,
        point.out_dir,
      ) {
        (
          console_core_font_reading::tables::glyf::CurveMembership::OnCurve,
          Direction::None,
          Direction::None,
        ) => match flatten_corner(points, &point, &is_corner_flat) {
          Ok(flag) => flag,
          Err(_out_of_bounds) => return Ok(()),
        },
        (
          console_core_font_reading::tables::glyf::CurveMembership::OnCurve,
          incoming,
          outgoing,
        ) => {
          let Ok(selected_relation) = Self::check_relation(incoming, outgoing);
          selected_relation
        }
        (console_core_font_reading::tables::glyf::CurveMembership::OffCurve, _, _) => Flag::Set,
      };

      match make_weak {
        Flag::Set => {
          let Ok(()) = match points.font_record_mut(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(()),
          }
          .flags
          .set_marker(PointMarker::WEAK_INTERPOLATION);
        }
        Flag::Clear => {}
      }
    }

    Ok(())
  }

  fn check_relation(incoming: Direction, outgoing: Direction) -> Result<Flag, Never> {
    Ok({
      let Ok(relation) = incoming.is_opposite(outgoing);

      match (incoming == outgoing, relation) {
        (true, _) | (_, crate::explicit_answers::DirectionRelation::Opposite) => Flag::Set,
        _ => Flag::Clear,
      }
    })
  }

  #[doc = " Computes the overall winding order of the outline."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/base/ftoutln.c#L1049>"]
  fn compute_orientation(&mut self) -> Result<(), Never> {
    self.orientation = None;
    let points = self.points.as_slice();

    match points {
      [] => return Ok(()),
      [_, ..] => {}
    }

    #[must_use]
    fn point_to_i64(point: &HintPoint) -> Result<(i64, i64), Never> {
      Ok((
        ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i64>(point.fx);
          migrated_value
        }),
        ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i64>(point.fy);
          migrated_value
        }),
      ))
    }

    let mut area = 0i64;

    for contour in &self.contours {
      let last_ix = {
        let Ok(explicit_value) = contour.last();
        explicit_value
      };
      let first_ix = {
        let Ok(explicit_value) = contour.first();
        explicit_value
      };
      let (mut prev_x, mut prev_y) = {
        let Ok(explicit_value) = point_to_i64(match points.font_record(last_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        });
        explicit_value
      };

      let Ok(indices_inclusive) =
        console_core_number_conversion::indices_inclusive(first_ix..=last_ix);

      for point in match points.get(indices_inclusive) {
        Some(element) => element,
        None => return Ok(()),
      } {
        let (x, y) = {
          let Ok(explicit_value) = point_to_i64(point);
          explicit_value
        };

        {
          let amount =
            i64::wrapping_mul(i64::wrapping_sub(y, prev_y), i64::wrapping_add(x, prev_x));
          area = i64::wrapping_add(area, amount);
        };

        (prev_x, prev_y) = (x, y);
      }
    }

    use core::cmp::Ordering;
    self.orientation = match area.cmp(&0) {
      Ordering::Less => Some(Orientation::CounterClockwise),
      Ordering::Greater => Some(Orientation::Clockwise),
      Ordering::Equal => None,
    };

    Ok(())
  }
}

#[doc = " Offline or \"ahead of time\" version from ttfautohint."]
#[must_use]
fn is_corner_flat_aot(
  crate::arguments::CornerVectors {
    in_x,
    in_y,
    out_x,
    out_y,
  }: crate::arguments::CornerVectors,
) -> Result<CornerShape, Never> {
  let d_in = i32::wrapping_add(in_x.abs(), in_y.abs());
  let d_out = i32::wrapping_add(out_x.abs(), out_y.abs());
  let d_corner = i32::wrapping_add(
    i32::wrapping_add(in_x, out_x).abs(),
    i32::wrapping_add(in_y, out_y).abs(),
  );

  Ok(CornerShape::from(
    i32::wrapping_sub(i32::wrapping_add(d_in, d_out), d_corner)
      < i32::wrapping_shr(d_corner, 4_u32),
  ))
}

#[doc = " Runtime or \"just in time\" hinted version from FT."]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/base/ftcalc.c#L1026>"]
#[must_use]
fn is_corner_flat_jit(
  crate::arguments::CornerVectors {
    in_x,
    in_y,
    out_x,
    out_y,
  }: crate::arguments::CornerVectors,
) -> Result<CornerShape, Never> {
  let ax = i32::wrapping_add(in_x, out_x);
  let ay = i32::wrapping_add(in_y, out_y);

  #[must_use]
  fn hypot(Point { x, y }: Point<i32>) -> Result<i32, Never> {
    let abs_x = x.abs();
    let abs_y = y.abs();

    Ok(
      match crate::explicit_answers::UpperBound::from(abs_x > abs_y) {
        crate::explicit_answers::UpperBound::Above => {
          i32::wrapping_add(abs_x, i32::wrapping_shr(i32::wrapping_mul(3, abs_y), 3_u32))
        }
        crate::explicit_answers::UpperBound::NotAbove => {
          i32::wrapping_add(abs_y, i32::wrapping_shr(i32::wrapping_mul(3, abs_x), 3_u32))
        }
      },
    )
  }

  let Ok(d_in) = hypot(Point { x: in_x, y: in_y });
  let Ok(d_out) = hypot(Point { x: out_x, y: out_y });
  let Ok(d_hypot) = hypot(Point { x: ax, y: ay });

  Ok(CornerShape::from(
    i32::wrapping_sub(i32::wrapping_add(d_in, d_out), d_hypot)
      < i32::wrapping_shr(d_hypot, 4_u32),
  ))
}

#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct Contour {
  first_ix: u16,
  last_ix: u16,
}

impl Contour {
  #[must_use]
  pub fn first(self) -> Result<u64, Never> {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.first_ix);

    Ok(migrated_value)
  }

  #[must_use]
  pub fn last(self) -> Result<u64, Never> {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.last_ix);

    Ok(migrated_value)
  }

  #[must_use]
  pub fn next(self, index: u64) -> Result<u64, Never> {
    Ok(
      match Minimum::from(
        index
          >= ({
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u64>(self.last_ix);
            migrated_value
          }),
      ) {
        Minimum::Reached => {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u64>(self.first_ix);
          migrated_value
        }
        Minimum::NotReached => index.wrapping_add(1),
      },
    )
  }

  #[must_use]
  pub fn prev(self, index: u64) -> Result<u64, Never> {
    Ok(
      match Maximum::from(
        index
          <= ({
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, u64>(self.first_ix);
            migrated_value
          }),
      ) {
        Maximum::Within => {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u64>(self.last_ix);
          migrated_value
        }
        Maximum::Outside => index.wrapping_sub(1),
      },
    )
  }

  #[must_use]
  pub fn range(self) -> Result<Range<u64>, Never> {
    Ok(
      ({
        let Ok(explicit_value) = self.first();
        explicit_value
      })..({
        let Ok(explicit_value) = self.last();
        explicit_value
      })
      .wrapping_add(1),
    )
  }
}

impl UnscaledOutlineSink for Outline {
  fn try_reserve(&mut self, additional: u64) -> Result<(), DrawError> {
    let Ok(count) = console_core_number_conversion::index(additional);
    self
      .points
      .try_reserve(count.min(65_536))
      .map_err(|_| DrawError::InsufficientMemory)
  }

  fn push(&mut self, point: UnscaledPoint) -> Result<(), DrawError> {
    let new_point = HintPoint {
      flags: point.flags,
      fx: ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(point.x);
        migrated_value
      }),
      fy: ({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(point.y);
        migrated_value
      }),
      ..Default::default()
    };
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(self.points.len());
    let new_point_ix: u16 = fixed_index
      .try_into()
      .map_err(|_| DrawError::InsufficientMemory)?;

    match Flag::from(point.is_contour_start) {
      Flag::Set => {
        self.contours.push(Contour {
          first_ix: new_point_ix,
          last_ix: new_point_ix,
        });
      }
      Flag::Clear => match self.contours.last_mut() {
        Some(last_contour) => {
          last_contour.last_ix = u16::wrapping_add(last_contour.last_ix, 1);
        }
        None => {
          self.contours.push(Contour {
            first_ix: new_point_ix,
            last_ix: new_point_ix,
          });
        }
      },
    }

    self.points.push(new_point);
    Ok(())
  }
}

fn direction_start(
  contour: &Contour,
  points: &[HintPoint],
  near_limit2: i32,
) -> Result<u64, console_core_font_reading::ReadError> {
  let Ok(first_ix) = contour.first();
  let mut ix = first_ix;
  let Ok(mut prev_ix) = contour.prev(first_ix);
  let checked_value = points.font_record(first_ix)?;
  let mut point = *checked_value;

  let Ok(contour_steps) = console_core_number_conversion::fixed_index(points.len());

  for _previous in 0..contour_steps {
    match prev_ix.cmp(&first_ix) {
      core::cmp::Ordering::Equal => break,
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
    }

    let prev = ::core::result::Result::<&_, _>::copied(points.font_record(prev_ix))?;
    let out_x = i32::wrapping_sub(point.fx, prev.fx);
    let out_y = i32::wrapping_sub(point.fy, prev.fy);

    match Minimum::from(i32::wrapping_add(out_x.abs(), out_y.abs()) >= near_limit2) {
      Minimum::Reached => break,
      Minimum::NotReached => {}
    }

    point = prev;
    ix = prev_ix;
    let Ok(contour_prev) = contour.prev(prev_ix);
    prev_ix = contour_prev;
  }

  Ok(ix)
}

fn flatten_corner(
  points: &mut [HintPoint],
  point: &HintPoint,
  is_corner_flat: &impl Fn(i32, i32, i32, i32) -> bool,
) -> Result<Flag, console_core_font_reading::ReadError> {
  let Ok(u_index) = console_core_number_conversion::wrapped::<_, u64>(point.u);
  let Ok(v_index) = console_core_number_conversion::wrapped::<_, u64>(point.v);
  let next_u = ::core::result::Result::<&_, _>::copied(points.font_record(u_index))?;
  let prev_v = ::core::result::Result::<&_, _>::copied(points.font_record(v_index))?;

  match PatternMatch::from(is_corner_flat(
    i32::wrapping_sub(point.fx, prev_v.fx),
    i32::wrapping_sub(point.fy, prev_v.fy),
    i32::wrapping_sub(next_u.fx, point.fx),
    i32::wrapping_sub(next_u.fy, point.fy),
  )) {
    PatternMatch::Matched => {
      let Ok(u_index_i32) = console_core_number_conversion::wrapped::<_, i32>(u_index);
      let previous_point_target = points.font_record_mut(v_index)?;
      previous_point_target.u = u_index_i32;
      let Ok(v_index_i32) = console_core_number_conversion::wrapped::<_, i32>(v_index);
      let next_point_target = points.font_record_mut(u_index)?;
      next_point_target.v = v_index_i32;
    }
    PatternMatch::Mismatched => return Ok(Flag::Clear),
  }

  Ok(Flag::Set)
}

fn contour_directions(
  contour: &Contour,
  points: &mut [HintPoint],
  near_limit: i32,
) -> Result<(), console_core_font_reading::ReadError> {
  let near_limit2 = i32::wrapping_sub(i32::wrapping_mul(2, near_limit), 1);
  let first_ix = direction_start(contour, points, near_limit2)?;

  let first = points.font_record_mut(first_ix)?;
  let Ok(first_ix_i32) = console_core_number_conversion::wrapped::<_, i32>(first_ix);
  first.u = first_ix_i32;

  first.v = first_ix_i32;
  let mut next_ix = first_ix;
  let mut ix_2 = first_ix;

  let mut out_x = 0;
  let mut out_y = 0;

  let Ok(contour_steps_next) = console_core_number_conversion::fixed_index(points.len());

  'inner_loop_2: for _step in 0..=contour_steps_next {
    let point_ix = next_ix;
    let Ok(contour_item) = contour.next(point_ix);
    next_ix = contour_item;
    let point_2 = ::core::result::Result::<&_, _>::copied(points.font_record(point_ix))?;
    let next = points.font_record_mut(next_ix)?;

    out_x = i32::wrapping_add(out_x, next.fx.wrapping_sub(point_2.fx));

    out_y = i32::wrapping_add(out_y, next.fy.wrapping_sub(point_2.fy));

    match LowerBound::from(i32::wrapping_add(out_x.abs(), out_y.abs()) < near_limit) {
      LowerBound::Below => {
        let Ok(()) = next.flags.set_marker(PointMarker::WEAK_INTERPOLATION);

        match Equality::from(next_ix == first_ix) {
          Equality::Equal => break 'inner_loop_2,
          Equality::Unequal => continue 'inner_loop_2,
        }
      }
      LowerBound::NotBelow => {}
    }

    let Ok(out_dir) = Direction::new(crate::arguments::DirectionVector {
      dx: out_x,
      dy: out_y,
    });
    next.in_dir = out_dir;
    let Ok(ix_2_i32) = console_core_number_conversion::wrapped::<_, i32>(ix_2);
    next.v = ix_2_i32;
    let cur = points.font_record_mut(ix_2)?;
    let Ok(next_ix_i32) = console_core_number_conversion::wrapped::<_, i32>(next_ix);
    cur.u = next_ix_i32;
    cur.out_dir = out_dir;

    let Ok(mut inter_ix) = contour.next(ix_2);

    let Ok(contour_steps_next_next) = console_core_number_conversion::fixed_index(points.len());

    'intermediate: for _between in 0..contour_steps_next_next {
      match inter_ix.cmp(&next_ix) {
        core::cmp::Ordering::Equal => break 'intermediate,
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
      }

      let point_3 = points.font_record_mut(inter_ix)?;
      point_3.in_dir = out_dir;
      point_3.out_dir = out_dir;
      let Ok(contour_item_2) = contour.next(inter_ix);
      inter_ix = contour_item_2;
    }

    ix_2 = next_ix;

    let current_point_target = points.font_record_mut(ix_2)?;
    current_point_target.u = first_ix_i32;
    let Ok(ix_2_i32_2) = console_core_number_conversion::wrapped::<_, i32>(ix_2);
    let first_point_target = points.font_record_mut(first_ix)?;
    first_point_target.v = ix_2_i32_2;
    out_x = 0;
    out_y = 0;

    match Equality::from(next_ix == first_ix) {
      Equality::Equal => break 'inner_loop_2,
      Equality::Unequal => {}
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::super::super::{DrawSettings, pen::SvgPen};
  use super::*;
  use crate::{MetadataProvider, prelude::Size};
  use console_core_font_reading::{FontRef, TableProvider, types::GlyphId};

  #[test]
  fn direction_from_vectors() {
    assert_eq!(
      ({
        let Ok(explicit_value) =
          Direction::new(crate::arguments::DirectionVector { dx: -100, dy: 0 });
        explicit_value
      }),
      Direction::Left
    );
    assert_eq!(
      ({
        let Ok(explicit_value) =
          Direction::new(crate::arguments::DirectionVector { dx: 100, dy: 0 });
        explicit_value
      }),
      Direction::Right
    );
    assert_eq!(
      ({
        let Ok(explicit_value) =
          Direction::new(crate::arguments::DirectionVector { dx: 0, dy: -100 });
        explicit_value
      }),
      Direction::Down
    );
    assert_eq!(
      ({
        let Ok(explicit_value) =
          Direction::new(crate::arguments::DirectionVector { dx: 0, dy: 100 });
        explicit_value
      }),
      Direction::Up
    );
    assert_eq!(
      ({
        let Ok(explicit_value) =
          Direction::new(crate::arguments::DirectionVector { dx: 7, dy: 100 });
        explicit_value
      }),
      Direction::Up
    );

    assert_eq!(
      ({
        let Ok(explicit_value) =
          Direction::new(crate::arguments::DirectionVector { dx: 8, dy: 100 });
        explicit_value
      }),
      Direction::None
    );
  }

  #[test]
  fn direction_axes() {
    use Direction::*;
    let hori = [Left, Right];
    let vert = [Up, Down];

    for h in hori {
      let Ok(()) = direction_axes_for_hori(hori, vert, h);
    }

    for v in vert {
      for v2 in vert {
        let Ok(is_same_axis) = v.is_same_axis(v2);
        assert!(matches!(is_same_axis, AxisComparison::Same));

        match Equality::from(v == v2) {
          Equality::Unequal => {
            let Ok(is_opposite) = v.is_opposite(v2);
            assert!(matches!(
              is_opposite,
              crate::explicit_answers::DirectionRelation::Opposite
            ));
          }
          Equality::Equal => {
            let Ok(is_opposite) = v.is_opposite(v2);
            assert!(!matches!(
              is_opposite,
              crate::explicit_answers::DirectionRelation::Opposite
            ));
          }
        }
      }
    }
  }

  #[cfg(test)]
  fn direction_axes_for_hori(
    hori: [Direction; 2],
    vert: [Direction; 2],
    h: Direction,
  ) -> core::result::Result<(), Never> {
    for h2 in hori {
      let Ok(is_same_axis) = h.is_same_axis(h2);
      assert!(matches!(is_same_axis, AxisComparison::Same));

      match Equality::from(h == h2) {
        Equality::Unequal => {
          let Ok(is_opposite) = h.is_opposite(h2);
          assert!(matches!(
            is_opposite,
            crate::explicit_answers::DirectionRelation::Opposite
          ));
        }
        Equality::Equal => {
          let Ok(is_opposite) = h.is_opposite(h2);
          assert!(!matches!(
            is_opposite,
            crate::explicit_answers::DirectionRelation::Opposite
          ));
        }
      }
    }

    for v in vert {
      let Ok(is_same_axis) = h.is_same_axis(v);
      assert!(!matches!(is_same_axis, AxisComparison::Same));
      let Ok(is_opposite) = h.is_opposite(v);
      assert!(!matches!(
        is_opposite,
        crate::explicit_answers::DirectionRelation::Opposite
      ));
    }

    Ok(())
  }

  #[test]
  fn fill_outline() -> Result<(), crate::outline::error::DrawError> {
    let outline = make_outline(
      console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS,
      8,
    )?;
    use Direction::*;
    let expected = &[
      (107, 0, Left, Left, 3),
      (85, 0, Left, None, 2),
      (55, 26, None, Up, 2),
      (55, 71, Up, Up, 3),
      (55, 332, Up, Up, 3),
      (55, 360, Up, None, 2),
      (67, 411, None, None, 2),
      (93, 459, None, None, 2),
      (112, 481, None, Up, 1),
      (112, 504, Up, Right, 1),
      (168, 504, Right, Down, 1),
      (168, 483, Down, None, 1),
      (153, 473, None, None, 2),
      (126, 428, None, None, 2),
      (109, 366, None, Down, 2),
      (109, 332, Down, Down, 3),
      (109, 109, Down, Right, 1),
      (407, 109, Right, Right, 3),
      (427, 109, Right, None, 2),
      (446, 136, None, None, 2),
      (453, 169, None, Up, 2),
      (453, 178, Up, Up, 3),
      (453, 374, Up, Up, 3),
      (453, 432, Up, None, 2),
      (400, 483, None, Left, 2),
      (362, 483, Left, Left, 3),
      (109, 483, Left, Left, 3),
      (86, 483, Left, None, 2),
      (62, 517, None, Up, 2),
      (62, 555, Up, Up, 3),
      (62, 566, Up, None, 2),
      (64, 587, None, None, 2),
      (71, 619, None, None, 2),
      (76, 647, None, Right, 1),
      (103, 647, Right, Down, 9),
      (103, 644, Down, Down, 3),
      (103, 619, Down, None, 2),
      (131, 592, None, Right, 2),
      (155, 592, Right, Right, 3),
      (386, 592, Right, Right, 3),
      (437, 592, Right, None, 2),
      (489, 552, None, None, 2),
      (507, 485, None, Down, 2),
      (507, 443, Down, Down, 3),
      (507, 75, Down, Down, 3),
      (507, 40, Down, None, 2),
      (470, 0, None, Left, 2),
      (436, 0, Left, Left, 3),
    ];
    assert_eq!(outline.points.len(), expected.len());

    for (point, &(x, y, incoming, outgoing, flags)) in outline.points.iter().zip(expected) {
      assert_eq!((point.fx, point.fy), (x, y));
      assert_eq!((point.in_dir, point.out_dir), (incoming, outgoing));
      assert_eq!(point.flags.to_bits(), Ok(flags));
    }

    Ok(())
  }

  #[test]
  fn orientation() -> Result<(), crate::outline::error::DrawError> {
    let tt_outline = make_outline(
      console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS,
      8,
    )?;

    assert_eq!(tt_outline.orientation, Some(Orientation::CounterClockwise));
    let ps_outline = make_outline(console_core_font_fixtures::CANTARELL_VF_TRIMMED, 4)?;

    assert_eq!(ps_outline.orientation, Some(Orientation::Clockwise));
    Ok(())
  }

  fn make_outline(
    font_data: &[u8],
    glyph_id: u32,
  ) -> Result<Outline, crate::outline::error::DrawError> {
    let font = FontRef::new(font_data)?;
    let glyphs = font.outline_glyphs();
    let glyph = ({
      let Ok(explicit_value) = glyphs.get(GlyphId::from(glyph_id));
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture glyph",
    ))?;
    let mut outline = Outline::default();
    outline.fill(&glyph, &[], Default::default())?;

    Ok(outline)
  }

  #[test]
  fn mostly_off_curve_to_path_scan_backward() -> Result<(), crate::outline::error::DrawError> {
    compare_path_conversion(
      console_core_font_fixtures::MOSTLY_OFF_CURVE,
      PathStyle::FreeType,
    )?;
    Ok(())
  }

  #[test]
  fn mostly_off_curve_to_path_scan_forward() -> Result<(), crate::outline::error::DrawError> {
    compare_path_conversion(
      console_core_font_fixtures::MOSTLY_OFF_CURVE,
      PathStyle::HarfBuzz,
    )?;
    Ok(())
  }

  #[test]
  fn starting_off_curve_to_path_scan_backward() -> Result<(), crate::outline::error::DrawError> {
    compare_path_conversion(
      console_core_font_fixtures::STARTING_OFF_CURVE,
      PathStyle::FreeType,
    )?;
    Ok(())
  }

  #[test]
  fn starting_off_curve_to_path_scan_forward() -> Result<(), crate::outline::error::DrawError> {
    compare_path_conversion(
      console_core_font_fixtures::STARTING_OFF_CURVE,
      PathStyle::HarfBuzz,
    )?;
    Ok(())
  }

  #[test]
  fn cubic_to_path_scan_backward() -> Result<(), crate::outline::error::DrawError> {
    compare_path_conversion(console_core_font_fixtures::CUBIC_GLYF, PathStyle::FreeType)?;
    Ok(())
  }

  #[test]
  fn cubic_to_path_scan_forward() -> Result<(), crate::outline::error::DrawError> {
    compare_path_conversion(console_core_font_fixtures::CUBIC_GLYF, PathStyle::HarfBuzz)?;
    Ok(())
  }

  #[test]
  fn cff_to_path_scan_backward() -> Result<(), crate::outline::error::DrawError> {
    compare_path_conversion(
      console_core_font_fixtures::CANTARELL_VF_TRIMMED,
      PathStyle::FreeType,
    )?;
    Ok(())
  }

  #[test]
  fn cff_to_path_scan_forward() -> Result<(), crate::outline::error::DrawError> {
    compare_path_conversion(
      console_core_font_fixtures::CANTARELL_VF_TRIMMED,
      PathStyle::HarfBuzz,
    )?;
    Ok(())
  }

  #[doc = " Ensures autohint path conversion matches the base scaler path"]
  #[doc = " conversion for all glyphs in the given font with a certain"]
  #[doc = " path style."]
  fn compare_path_conversion(
    font_data: &[u8],
    path_style: PathStyle,
  ) -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(font_data)?;
    let maxp = font.maxp()?;
    let Ok(glyph_count) = maxp.num_glyphs();
    let glyphs = font.outline_glyphs();
    let mut results = Vec::new();

    for gid in 0..glyph_count {
      let glyph = ({
        let Ok(explicit_value) = glyphs.get(GlyphId::from(gid));
        explicit_value
      })
      .ok_or(console_core_font_reading::ReadError::MalformedData(
        "missing fixture glyph",
      ))?;

      let mut base_svg = SvgPen::default();
      let Ok(settings) = ({
        let Ok(explicit_value) = DrawSettings::unhinted(
          {
            let Ok(explicit_value) = Size::unscaled();
            explicit_value
          },
          LocationRef::default(),
        );
        explicit_value
      })
      .with_path_style(path_style);
      glyph.draw(settings, &mut base_svg)?;
      let base_svg_2 = base_svg.to_string();

      let mut outline = Outline::default();
      let autohint_svg = prepare_gid(path_style, &glyph, &mut outline)?;
      let autohint_svg_2 = autohint_svg.to_string();

      match Equality::from(base_svg_2 == autohint_svg_2) {
        Equality::Unequal => {
          results.push((gid, base_svg_2, autohint_svg_2));
        }
        Equality::Equal => {}
      }
    }

    assert!(
      results.is_empty(),
      "outline comparisons (glyph, expected, actual): {results:#?}"
    );

    Ok(())
  }

  fn prepare_gid(
    path_style: PathStyle,
    glyph: &OutlineGlyph<'_>,
    outline: &mut Outline,
  ) -> Result<SvgPen, crate::outline::error::DrawError> {
    outline.fill(glyph, &[], Default::default())?;

    for point in &mut outline.points {
      point.x = i32::wrapping_shl(point.fx, 6_u32);
      point.y = i32::wrapping_shl(point.fy, 6_u32);
    }

    let mut autohint_svg = SvgPen::default();
    outline.to_path(path_style, &mut autohint_svg)?;
    Ok(autohint_svg)
  }
}
