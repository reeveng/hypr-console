use crate::StrictNum;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_geometry::Bounds;
use console_core_never::Never;
use core::cmp::Ordering;
use core::convert::TryFrom;

use crate::{FiniteF32, IntSize, LengthU32, Point, Size, Transform, WithinLimitsRound};

#[cfg(all(not(feature = "std"), feature = "no-std-float"))]
use crate::NoStdFloat;

#[derive(Copy, Clone, PartialEq, Debug)]
pub struct IntRect {
  x: i32,
  y: i32,
  width: LengthU32,
  height: LengthU32,
}

impl IntRect {
  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public rectangle constructor takes x, y, width and height in that order"
    )
  )]
  pub fn from_xywh(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(horizontal) = Self::span(x, width);
    let Ok(vertical) = Self::span(y, height);

    Ok(horizontal.zip(vertical).map(|(across, down)| Self {
      x,
      y,
      width: across,
      height: down,
    }))
  }

  fn span(origin: i32, length: u32) -> Result<Option<LengthU32>, Never> {
    let delta = match i32::try_from(length) {
      Ok(delta) => delta,
      Err(_outside_integer_range) => return Ok(None),
    };

    Ok(
      origin
        .checked_add(delta)
        .and_then(|_| LengthU32::new(length)),
    )
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public rectangle constructor takes left, top, right and bottom in that order"
    )
  )]
  pub fn from_ltrb(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(horizontal) = Self::extent(left..right);
    let Ok(vertical) = Self::extent(top..bottom);

    match horizontal.zip(vertical) {
      Some((width, height)) => Self::from_xywh(left, top, width, height),
      None => Ok(None),
    }
  }

  fn extent(edges: core::ops::Range<i32>) -> Result<Option<u32>, Never> {
    let length = match edges.end.checked_sub(edges.start) {
      Some(length) => length,
      None => return Ok(None),
    };

    Ok(match u32::try_from(length) {
      Ok(value) => Some(value),
      Err(_negative_length) => None,
    })
  }

  pub fn x(&self) -> core::result::Result<i32, console_core_never::Never> {
    Ok(self.x)
  }

  pub fn y(&self) -> core::result::Result<i32, console_core_never::Never> {
    Ok(self.y)
  }

  pub fn width(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(self.width.get())
  }

  pub fn height(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(self.height.get())
  }

  pub fn left(&self) -> core::result::Result<i32, console_core_never::Never> {
    Ok(self.x)
  }

  pub fn top(&self) -> core::result::Result<i32, console_core_never::Never> {
    Ok(self.y)
  }

  pub fn right(&self) -> core::result::Result<i32, console_core_never::Never> {
    Ok(i32::wrapping_add(self.x, {
      let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, i32>(self.width.get());
      numeric_value
    }))
  }

  pub fn bottom(&self) -> core::result::Result<i32, console_core_never::Never> {
    Ok(i32::wrapping_add(self.y, {
      let Ok(numeric_value) =
        console_core_number_conversion::wrapped::<_, i32>(self.height.get());
      numeric_value
    }))
  }

  pub fn size(&self) -> core::result::Result<IntSize, console_core_never::Never> {
    let Ok(int_size) = IntSize::from_wh_safe(self.width, self.height);

    Ok(int_size)
  }

  pub fn contains(
    &self,
    other: &Self,
  ) -> core::result::Result<crate::ContainsAnswer, console_core_never::Never> {
    let Ok(right) = self.right();
    let Ok(other_right) = other.right();
    let Ok(bottom) = self.bottom();
    let Ok(other_bottom) = other.bottom();
    Ok(crate::ContainsAnswer::from(matches!(
      (
        self.x <= other.x,
        self.y <= other.y,
        right >= other_right,
        bottom >= other_bottom
      ),
      (true, true, true, true)
    )))
  }

  pub fn intersect(
    &self,
    other: &Self,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let left = self.x.max(other.x);
    let top = self.y.max(other.y);

    let Ok(own_right) = self.right();
    let Ok(other_right) = other.right();
    let right = own_right.min(other_right);
    let Ok(own_bottom) = self.bottom();
    let Ok(other_bottom) = other.bottom();
    let bottom = own_bottom.min(other_bottom);

    Self::from_ltrb(left, top, right, bottom)
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public inset takes the horizontal then the vertical extent"
    )
  )]
  pub fn inset(
    &self,
    dx: i32,
    dy: i32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(left) = self.left();
    let Ok(int_rect) = IntRect::from_ltrb(
      i32::wrapping_add(left, dx),
      i32::wrapping_add(
        {
          let Ok(explicit_value) = self.top();
          explicit_value
        },
        dy,
      ),
      i32::wrapping_sub(
        {
          let Ok(explicit_value) = self.right();
          explicit_value
        },
        dx,
      ),
      i32::wrapping_sub(
        {
          let Ok(explicit_value) = self.bottom();
          explicit_value
        },
        dy,
      ),
    );

    Ok(int_rect)
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public outset takes the horizontal then the vertical pixel extent"
    )
  )]
  pub fn make_outset(
    &self,
    dx: i32,
    dy: i32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(left) = self.left();
    let Ok(int_rect) = IntRect::from_ltrb(
      left.within_limits_subtract(dx),
      ({
        let Ok(explicit_value) = self.top();
        explicit_value
      })
      .within_limits_subtract(dy),
      ({
        let Ok(explicit_value) = self.right();
        explicit_value
      })
      .within_limits_add(dx),
      ({
        let Ok(explicit_value) = self.bottom();
        explicit_value
      })
      .within_limits_add(dy),
    );

    Ok(int_rect)
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public translation takes the horizontal then the vertical offset"
    )
  )]
  pub fn translate(
    &self,
    tx: i32,
    ty: i32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(int_rect) = IntRect::from_xywh(
      i32::wrapping_add(
        {
          let Ok(explicit_value) = self.x();
          explicit_value
        },
        tx,
      ),
      i32::wrapping_add(
        {
          let Ok(explicit_value) = self.y();
          explicit_value
        },
        ty,
      ),
      {
        let Ok(explicit_value) = self.width();
        explicit_value
      },
      {
        let Ok(explicit_value) = self.height();
        explicit_value
      },
    );

    Ok(int_rect)
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public position takes x then y"
    )
  )]
  pub fn translate_to(
    &self,
    x: i32,
    y: i32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(width) = self.width();
    let Ok(height) = self.height();
    let Ok(int_rect) = IntRect::from_xywh(x, y, width, height);

    Ok(int_rect)
  }

  #[cfg_attr(
    dylint_lib = "explicit004_no_panic",
    expect(
      explicit004_no_panic,
      reason = "Increasing signed 32-bit bounds remain ordered and finite in f32, and Rect permits bounds that round to the same coordinate"
    )
  )]
  pub fn to_rect(&self) -> core::result::Result<FloatRectangle, console_core_never::Never> {
    let Ok(rect) = FloatRectangle::from_ltrb(
      {
        let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
          <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(self.x),
        );
        _converted_number
      },
      {
        let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
          <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(self.y),
        );
        _converted_number
      },
      ({
        let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
          <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(self.x),
        );
        _converted_number
      }) + {
        let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_u64(
          <::core::primitive::u64 as ::core::convert::From<::core::primitive::u32>>::from(
            self.width.get(),
          ),
        );
        _converted_number
      },
      ({
        let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
          <::core::primitive::i64 as ::core::convert::From<::core::primitive::i32>>::from(self.y),
        );
        _converted_number
      }) + {
        let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_u64(
          <::core::primitive::u64 as ::core::convert::From<::core::primitive::u32>>::from(
            self.height.get(),
          ),
        );
        _converted_number
      },
    );

    Ok(rect.unwrap())
  }
}

#[cfg(test)]
mod int_rect_tests {
  use super::*;
  use crate::test_support::{Required, TestFailure};

  #[test]
  fn tests() -> Result<(), TestFailure> {
    assert_eq!(IntRect::from_xywh(0, 0, 0, 0), Ok(None));
    assert_eq!(IntRect::from_xywh(0, 0, 1, 0), Ok(None));
    assert_eq!(IntRect::from_xywh(0, 0, 0, 1), Ok(None));

    assert_eq!(IntRect::from_xywh(0, 0, u32::MAX, u32::MAX), Ok(None));
    assert_eq!(IntRect::from_xywh(0, 0, 1, u32::MAX), Ok(None));
    assert_eq!(IntRect::from_xywh(0, 0, u32::MAX, 1), Ok(None));

    assert_eq!(IntRect::from_xywh(i32::MAX, 0, 1, 1), Ok(None));
    assert_eq!(IntRect::from_xywh(0, i32::MAX, 1, 1), Ok(None));

    let Ok(made_apart) = IntRect::from_xywh(1, 2, 3, 4);
    let apart = made_apart.required()?;
    let Ok(made_far) = IntRect::from_xywh(11, 12, 13, 14);
    let far = made_far.required()?;
    assert_eq!(apart.intersect(&far), Ok(None));

    let Ok(made_around) = IntRect::from_xywh(1, 2, 30, 40);
    let around = made_around.required()?;
    assert_eq!(around.intersect(&far), IntRect::from_xywh(11, 12, 13, 14));

    let Ok(made_overlapping) = IntRect::from_xywh(11, 12, 50, 60);
    let overlapping = made_overlapping.required()?;
    assert_eq!(
      around.intersect(&overlapping),
      IntRect::from_xywh(11, 12, 20, 30)
    );

    Ok(())
  }
}

#[derive(Copy, Clone, PartialEq, Hash, Eq)]
pub struct FloatRectangle {
  bounds: Bounds<FiniteF32>,
}

impl core::fmt::Debug for FloatRectangle {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.debug_struct("Rect")
      .field("left", &self.bounds.x0.get())
      .field("top", &self.bounds.y0.get())
      .field("right", &self.bounds.x1.get())
      .field("bottom", &self.bounds.y1.get())
      .finish()
  }
}

impl FloatRectangle {
  pub const EMPTY: Self = Self {
    bounds: Bounds {
      x0: FiniteF32::ZERO,
      y0: FiniteF32::ZERO,
      x1: FiniteF32::ZERO,
      y1: FiniteF32::ZERO,
    },
  };

  #[doc = "At the origin the far edges are the validated dimensions themselves. No offset addition can overflow."]
  pub(crate) fn at_origin(
    dimensions: console_core_geometry::Size<crate::NonZeroPositiveF32>,
  ) -> Result<Self, console_core_never::Never> {
    Ok(Self {
      bounds: Bounds {
        x1: FiniteF32::from(dimensions.width),
        y1: FiniteF32::from(dimensions.height),
        ..Self::EMPTY.bounds
      },
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public rectangle constructor takes left, top, right and bottom in that order"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "Floating rectangle bounds are in path coordinate units"
    )
  )]
  pub fn from_ltrb(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let horizontal = FiniteF32::new(left).zip(FiniteF32::new(right));
    let vertical = FiniteF32::new(top).zip(FiniteF32::new(bottom));

    match horizontal.zip(vertical) {
      Some(((x0, x1), (y0, y1))) => Self::from_bounds(Bounds { x0, y0, x1, y1 }),
      None => Ok(None),
    }
  }

  fn from_bounds(bounds: Bounds<FiniteF32>) -> Result<Option<Self>, Never> {
    let horizontal = bounds.x0.get().partial_cmp(&bounds.x1.get());
    let vertical = bounds.y0.get().partial_cmp(&bounds.y1.get());

    match (horizontal, vertical) {
      (Some(Ordering::Less | Ordering::Equal), Some(Ordering::Less | Ordering::Equal)) => {}
      (Some(Ordering::Greater) | None, _) | (_, Some(Ordering::Greater) | None) => {
        return Ok(None);
      }
    }

    let Ok(width) = checked_f32_sub(CheckedF32SubArguments {
      end: bounds.x1,
      start: bounds.x0,
    });
    let Ok(height) = checked_f32_sub(CheckedF32SubArguments {
      end: bounds.y1,
      start: bounds.y0,
    });
    Ok(width.zip(height).map(|_| Self { bounds }))
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public rectangle constructor takes x, y, width and height in that order"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "Floating rectangle dimensions are in path coordinate units"
    )
  )]
  pub fn from_xywh(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(rect) = FloatRectangle::from_ltrb(x, y, w + x, h + y);

    Ok(rect)
  }

  pub fn left(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.x0.get())
  }

  pub fn top(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.y0.get())
  }

  pub fn right(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.x1.get())
  }

  pub fn bottom(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.y1.get())
  }

  pub fn x(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.x0.get())
  }

  pub fn y(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.y0.get())
  }

  #[inline]
  pub fn width(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.x1.get() - self.bounds.x0.get())
  }

  #[inline]
  pub fn height(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.y1.get() - self.bounds.y0.get())
  }

  #[inline]
  pub fn is_empty(&self) -> core::result::Result<crate::Emptiness, console_core_never::Never> {
    Ok(
      match crate::Emptiness::from(self.bounds.x0 == self.bounds.x1) {
        crate::Emptiness::Empty => crate::Emptiness::Empty,
        crate::Emptiness::NonEmpty => crate::Emptiness::from(self.bounds.y0 == self.bounds.y1),
      },
    )
  }

  pub fn round(&self) -> core::result::Result<Option<IntRect>, console_core_never::Never> {
    let Ok(own_left) = self.left();
    let left = i32::within_limits_round(own_left);
    let Ok(own_top) = self.top();
    let top = i32::within_limits_round(own_top);
    let Ok(own_right) = self.right();
    let right = i32::within_limits_round(own_right);
    let Ok(own_bottom) = self.bottom();
    let bottom = i32::within_limits_round(own_bottom);
    let Ok(int_rect) = IntRect::from_xywh(
      left,
      top,
      {
        let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(
          core::cmp::max(1, right.within_limits_subtract(left)),
        );
        numeric_value
      },
      {
        let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(
          core::cmp::max(1, bottom.within_limits_subtract(top)),
        );
        numeric_value
      },
    );

    Ok(int_rect)
  }

  pub fn round_out(&self) -> core::result::Result<Option<IntRect>, console_core_never::Never> {
    let Ok(own_left) = self.left();
    let left = i32::within_limits_round_down(own_left);
    let Ok(own_top) = self.top();
    let top = i32::within_limits_round_down(own_top);
    let Ok(own_right) = self.right();
    let right = i32::within_limits_round_up(own_right);
    let Ok(own_bottom) = self.bottom();
    let bottom = i32::within_limits_round_up(own_bottom);
    let Ok(int_rect) = IntRect::from_xywh(
      left,
      top,
      {
        let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(
          core::cmp::max(1, right.within_limits_subtract(left)),
        );
        numeric_value
      },
      {
        let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(
          core::cmp::max(1, bottom.within_limits_subtract(top)),
        );
        numeric_value
      },
    );

    Ok(int_rect)
  }

  pub fn intersect(
    &self,
    other: &Self,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let left = ({
      let Ok(explicit_value) = self.x();
      explicit_value
    })
    .max({
      let Ok(explicit_value) = other.x();
      explicit_value
    });
    let top = ({
      let Ok(explicit_value) = self.y();
      explicit_value
    })
    .max({
      let Ok(explicit_value) = other.y();
      explicit_value
    });

    let Ok(own_right) = self.right();
    let Ok(other_right) = other.right();
    let right = own_right.min(other_right);
    let Ok(own_bottom) = self.bottom();
    let Ok(other_bottom) = other.bottom();
    let bottom = own_bottom.min(other_bottom);

    let Ok(rect) = FloatRectangle::from_ltrb(left, top, right, bottom);

    Ok(rect)
  }

  pub fn join(
    &self,
    other: &Self,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(is_empty) = other.is_empty();

    match is_empty {
      crate::Emptiness::Empty => {
        return Ok(Some(*self));
      }
      crate::Emptiness::NonEmpty => {}
    }

    let Ok(own_is_empty) = self.is_empty();

    match own_is_empty {
      crate::Emptiness::Empty => {
        return Ok(Some(*other));
      }
      crate::Emptiness::NonEmpty => {}
    }

    let left = ({
      let Ok(explicit_value) = self.x();
      explicit_value
    })
    .min({
      let Ok(explicit_value) = other.x();
      explicit_value
    });
    let top = ({
      let Ok(explicit_value) = self.y();
      explicit_value
    })
    .min({
      let Ok(explicit_value) = other.y();
      explicit_value
    });

    let Ok(own_right) = self.right();
    let Ok(other_right) = other.right();
    let right = own_right.max(other_right);
    let Ok(own_bottom) = self.bottom();
    let Ok(other_bottom) = other.bottom();
    let bottom = own_bottom.max(other_bottom);

    let Ok(rect) = FloatRectangle::from_ltrb(left, top, right, bottom);

    Ok(rect)
  }

  pub fn from_points(
    points: &[Point],
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    match points {
      [] => Ok(None),
      [Point { x, y }] => Self::from_xywh(*x, *y, 0.0, 0.0),
      [first, second] => Self::from_pair(*first, *second),
      [first, remaining @ ..] => Self::from_many(*first, remaining),
    }
  }

  fn from_pair(first: Point, second: Point) -> Result<Option<Self>, Never> {
    let (left, right) = match first.x.partial_cmp(&second.x) {
      Some(Ordering::Less) => (first.x, second.x),
      Some(Ordering::Equal | Ordering::Greater) | None => (second.x, first.x),
    };
    let (top, bottom) = match first.y.partial_cmp(&second.y) {
      Some(Ordering::Less) => (first.y, second.y),
      Some(Ordering::Equal | Ordering::Greater) | None => (second.y, first.y),
    };
    Self::from_ltrb(left, top, right, bottom)
  }

  fn from_many(first: Point, remaining: &[Point]) -> Result<Option<Self>, Never> {
    use console_core_single_instruction_multiple_data::Float32x4;

    let (second, paired) = match (remaining.len().is_multiple_of(2), remaining) {
      (false, [second, rest @ ..]) => (*second, rest),
      (true, _) | (false, []) => (first, remaining),
    };
    let initial: Float32x4 = Float32x4::from([first.x, first.y, second.x, second.y]);
    let mut min = initial;
    let mut max = initial;
    let mut accum = Float32x4::default();

    for [a, b] in paired.as_chunks::<2>().0 {
      let xy = Float32x4::from([a.x, a.y, b.x, b.y]);
      accum *= xy;
      let Ok(minimum) = min.min(xy);
      let Ok(maximum) = max.max(xy);
      min = minimum;
      max = maximum;
    }

    match Equality::from(accum * Float32x4::default() == Float32x4::default()) {
      Equality::Unequal => {
        return Ok(None);
      }
      Equality::Equal => {}
    }

    let [min_x0, min_y0, min_x1, min_y1] = <[f32; 4]>::from(min);
    let [max_x0, max_y0, max_x1, max_y1] = <[f32; 4]>::from(max);

    Self::from_ltrb(
      min_x0.min(min_x1),
      min_y0.min(min_y1),
      max_x0.max(max_x1),
      max_y0.max(max_y1),
    )
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public inset takes the horizontal then the vertical extent"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "The inset extents are in path coordinate units"
    )
  )]
  pub fn inset(
    &self,
    dx: f32,
    dy: f32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(left) = self.left();
    let Ok(top) = self.top();
    let Ok(right) = self.right();
    let Ok(bottom) = self.bottom();
    let Ok(rect) = FloatRectangle::from_ltrb(left + dx, top + dy, right - dx, bottom - dy);

    Ok(rect)
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public outset takes the horizontal then the vertical extent"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "The outset extents are in path coordinate units"
    )
  )]
  pub fn outset(
    &self,
    dx: f32,
    dy: f32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(inset) = self.inset(-dx, -dy);

    Ok(inset)
  }

  pub fn transform(
    &self,
    ts: Transform,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(is_identity) = ts.is_identity();

    Ok(match is_identity {
      crate::IsIdentityAnswer::Yes => Some(*self),
      crate::IsIdentityAnswer::No => {
        let Ok(has_skew) = ts.has_skew();

        match has_skew {
          crate::HasSkewAnswer::Yes => {
            let Ok(left) = self.left();
            let Ok(top) = self.top();
            let Ok(lt) = Point::from_xy(left, top);
            let Ok(right) = self.right();
            let Ok(own_top) = self.top();
            let Ok(rt) = Point::from_xy(right, own_top);
            let Ok(own_left) = self.left();
            let Ok(bottom) = self.bottom();
            let Ok(lb) = Point::from_xy(own_left, bottom);
            let Ok(own_right) = self.right();
            let Ok(own_bottom) = self.bottom();
            let Ok(rb) = Point::from_xy(own_right, own_bottom);
            let mut pts = [lt, rt, lb, rb];
            let Ok(()) = ts.map_points(&mut pts);
            let Ok(rect) = Self::from_points(&pts);

            rect
          }
          crate::HasSkewAnswer::No => {
            let Ok(left) = self.left();
            let Ok(top) = self.top();
            let Ok(lt) = Point::from_xy(left, top);
            let Ok(right) = self.right();
            let Ok(bottom) = self.bottom();
            let Ok(rb) = Point::from_xy(right, bottom);
            let mut pts = [lt, rb];
            let Ok(()) = ts.map_points(&mut pts);
            let Ok(rect) = Self::from_points(&pts);

            rect
          }
        }
      }
    })
  }

  pub fn bbox_transform(
    &self,
    bbox: NonZeroRect,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(width) = self.width();
    let Ok(height) = self.height();
    let Ok(bbox_width) = bbox.width();
    let Ok(bbox_height) = bbox.height();

    Self::from_xywh(
      self.bounds.x0.get() * bbox_width + bbox.bounds.x0.get(),
      self.bounds.y0.get() * bbox_height + bbox.bounds.y0.get(),
      width * bbox_width,
      height * bbox_height,
    )
  }

  pub fn to_non_zero_rect(
    &self,
  ) -> core::result::Result<Option<NonZeroRect>, console_core_never::Never> {
    let Ok(non_zero_rect) = NonZeroRect::from_xywh(
      {
        let Ok(explicit_value) = self.x();
        explicit_value
      },
      {
        let Ok(explicit_value) = self.y();
        explicit_value
      },
      {
        let Ok(explicit_value) = self.width();
        explicit_value
      },
      {
        let Ok(explicit_value) = self.height();
        explicit_value
      },
    );

    Ok(non_zero_rect)
  }
}

fn checked_f32_sub(
  CheckedF32SubArguments { end, start }: CheckedF32SubArguments,
) -> core::result::Result<Option<f32>, console_core_never::Never> {
  let difference = f64::from(end.get()) - f64::from(start.get());

  let representable = f64::from(f32::MIN)..=f64::from(f32::MAX);
  Ok(representable.contains(&difference).then(|| {
    let Ok(value) = console_core_number_conversion::nearest_f32_from_f64(difference);
    value
  }))
}

struct CheckedF32SubArguments {
  end: FiniteF32,
  start: FiniteF32,
}

#[cfg(test)]
mod rect_tests {
  use super::*;
  use crate::test_support::{Required, TestFailure};

  #[test]
  fn origin_rectangles_match_the_checked_constructors() -> Result<(), TestFailure> {
    assert_eq!(
      FloatRectangle::from_xywh(0.0, 0.0, 0.0, 0.0),
      Ok(Some(FloatRectangle::EMPTY))
    );
    assert_eq!(
      NonZeroRect::from_xywh(0.0, 0.0, 1.0, 1.0),
      Ok(Some(NonZeroRect::UNIT))
    );

    for (width, height) in [(3.5, 2.0), (f32::from_bits(1), f32::MAX), (f32::MAX, 1.0)] {
      let Ok(made) = Size::from_wh(width, height);
      let size = made.required()?;
      let Ok(rectangle) = size.at_origin();
      assert_eq!(size.to_rect(0.0, 0.0), Ok(Some(rectangle)));
      assert_eq!(rectangle.width(), Ok(width));
      assert_eq!(rectangle.height(), Ok(height));
    }

    assert_eq!(
      FloatRectangle::from_ltrb(f32::MIN, 0.0, f32::MAX, 1.0),
      Ok(None)
    );
    Ok(())
  }

  #[test]
  fn tests() -> Result<(), TestFailure> {
    assert_eq!(FloatRectangle::from_ltrb(10.0, 10.0, 5.0, 10.0), Ok(None));
    assert_eq!(FloatRectangle::from_ltrb(10.0, 10.0, 10.0, 5.0), Ok(None));
    assert_eq!(
      FloatRectangle::from_ltrb(f32::NAN, 10.0, 10.0, 10.0),
      Ok(None)
    );
    assert_eq!(
      FloatRectangle::from_ltrb(10.0, f32::NAN, 10.0, 10.0),
      Ok(None)
    );
    assert_eq!(
      FloatRectangle::from_ltrb(10.0, 10.0, f32::NAN, 10.0),
      Ok(None)
    );
    assert_eq!(
      FloatRectangle::from_ltrb(10.0, 10.0, 10.0, f32::NAN),
      Ok(None)
    );
    assert_eq!(
      FloatRectangle::from_ltrb(10.0, 10.0, 10.0, f32::INFINITY),
      Ok(None)
    );

    let Ok(made_positive) = FloatRectangle::from_ltrb(10.0, 20.0, 30.0, 40.0);
    let positive = made_positive.required()?;
    assert_eq!(positive.left(), Ok(10.0));
    assert_eq!(positive.top(), Ok(20.0));
    assert_eq!(positive.right(), Ok(30.0));
    assert_eq!(positive.bottom(), Ok(40.0));
    assert_eq!(positive.width(), Ok(20.0));
    assert_eq!(positive.height(), Ok(20.0));

    let Ok(made_negative) = FloatRectangle::from_ltrb(-30.0, 20.0, -10.0, 40.0);
    let negative = made_negative.required()?;
    assert_eq!(negative.width(), Ok(20.0));
    assert_eq!(negative.height(), Ok(20.0));

    Ok(())
  }

  #[test]
  fn transform() -> Result<(), TestFailure> {
    let Ok(made_original) = FloatRectangle::from_ltrb(1.0, 2.0, 3.0, 4.0);
    let original = made_original.required()?;

    let Ok(identity) = Transform::identity();
    assert_eq!(original.transform(identity), Ok(Some(original)));

    let Ok(scale) = Transform::from_scale_factors(crate::ScaleFactors { x: 1.0, y: 2.0 });
    assert_eq!(
      original.transform(scale),
      FloatRectangle::from_ltrb(1.0, 4.0, 3.0, 8.0)
    );

    let Ok(skew_x) = Transform::from_skew(1.0, 0.0);
    assert_eq!(
      original.transform(skew_x),
      FloatRectangle::from_ltrb(3.0, 2.0, 7.0, 4.0)
    );

    let Ok(skew_y) = Transform::from_skew(0.0, 2.0);
    assert_eq!(
      original.transform(skew_y),
      FloatRectangle::from_ltrb(1.0, 4.0, 3.0, 10.0)
    );

    Ok(())
  }
}

#[derive(Copy, Clone, PartialEq)]
pub struct NonZeroRect {
  bounds: Bounds<FiniteF32>,
}

impl core::fmt::Debug for NonZeroRect {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.debug_struct("NonZeroRect")
      .field("left", &self.bounds.x0.get())
      .field("top", &self.bounds.y0.get())
      .field("right", &self.bounds.x1.get())
      .field("bottom", &self.bounds.y1.get())
      .finish()
  }
}

impl NonZeroRect {
  pub const UNIT: Self = Self {
    bounds: Bounds {
      x0: FiniteF32::ZERO,
      y0: FiniteF32::ZERO,
      x1: FiniteF32::ONE,
      y1: FiniteF32::ONE,
    },
  };

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public rectangle constructor takes left, top, right and bottom in that order"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "Floating rectangle bounds are in path coordinate units"
    )
  )]
  pub fn from_ltrb(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(rectangle) = FloatRectangle::from_ltrb(left, top, right, bottom);
    let bounds = match rectangle {
      Some(finite) => finite.bounds,
      None => return Ok(None),
    };

    let horizontal = left.partial_cmp(&right);
    let vertical = top.partial_cmp(&bottom);

    Ok(match (horizontal, vertical) {
      (Some(Ordering::Less), Some(Ordering::Less)) => Some(Self { bounds }),
      (Some(Ordering::Equal | Ordering::Greater) | None, _)
      | (_, Some(Ordering::Equal | Ordering::Greater) | None) => None,
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public rectangle constructor takes x, y, width and height in that order"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "Floating rectangle dimensions are in path coordinate units"
    )
  )]
  pub fn from_xywh(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(non_zero_rect) = Self::from_ltrb(x, y, w + x, h + y);

    Ok(non_zero_rect)
  }

  pub fn left(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.x0.get())
  }

  pub fn top(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.y0.get())
  }

  pub fn right(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.x1.get())
  }

  pub fn bottom(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.y1.get())
  }

  pub fn x(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.x0.get())
  }

  pub fn y(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.y0.get())
  }

  pub fn width(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.x1.get() - self.bounds.x0.get())
  }

  pub fn height(&self) -> core::result::Result<f32, console_core_never::Never> {
    Ok(self.bounds.y1.get() - self.bounds.y0.get())
  }

  #[cfg_attr(
    dylint_lib = "explicit004_no_panic",
    expect(
      explicit004_no_panic,
      reason = "NonZeroRect validates both dimensions as strictly positive finite differences at construction"
    )
  )]
  pub fn size(&self) -> core::result::Result<Size, console_core_never::Never> {
    let Ok(width) = self.width();
    let Ok(height) = self.height();
    let Ok(size) = Size::from_wh(width, height);

    Ok(size.unwrap())
  }

  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "The public position takes x then y"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "Floating positions are in path coordinate units"
    )
  )]
  pub fn translate_to(
    &self,
    x: f32,
    y: f32,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(width) = self.width();
    let Ok(height) = self.height();
    let Ok(non_zero_rect) = Self::from_xywh(x, y, width, height);

    Ok(non_zero_rect)
  }

  pub fn transform(
    &self,
    ts: Transform,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(is_identity) = ts.is_identity();

    Ok(match is_identity {
      crate::IsIdentityAnswer::Yes => Some(*self),
      crate::IsIdentityAnswer::No => {
        let Ok(rect) = self.to_rect();
        let Ok(transform) = rect.transform(ts);
        let Ok(non_zero_rect) = match transform {
          Some(value) => value,
          None => return Ok(None),
        }
        .to_non_zero_rect();

        non_zero_rect
      }
    })
  }

  pub fn bbox_transform(
    &self,
    bbox: NonZeroRect,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(width) = self.width();
    let Ok(height) = self.height();
    let Ok(bbox_width) = bbox.width();
    let Ok(bbox_height) = bbox.height();

    Self::from_xywh(
      self.bounds.x0.get() * bbox_width + bbox.bounds.x0.get(),
      self.bounds.y0.get() * bbox_height + bbox.bounds.y0.get(),
      width * bbox_width,
      height * bbox_height,
    )
  }

  pub fn to_rect(&self) -> core::result::Result<FloatRectangle, console_core_never::Never> {
    let Ok(width) = self.width();
    let Ok(height) = self.height();
    let Ok(rect) =
      FloatRectangle::from_xywh(self.bounds.x0.get(), self.bounds.y0.get(), width, height);

    Ok(
      match (
        rect,
        FloatRectangle {
          bounds: self.bounds,
        },
      ) {
        (::core::option::Option::Some(present), _) => present,
        (::core::option::Option::None, alternate) => alternate,
      },
    )
  }

  pub fn to_int_rect(&self) -> core::result::Result<Option<IntRect>, console_core_never::Never> {
    use console_core_number_conversion::{toward_zero_i32, toward_zero_u32};

    let Ok(width) = self.width();
    let Ok(height) = self.height();
    let Ok(x) = toward_zero_i32(f64::from(self.bounds.x0.get().floor()));
    let Ok(y) = toward_zero_i32(f64::from(self.bounds.y0.get().floor()));
    let Ok(w) = toward_zero_u32(f64::from(width.ceil()));
    let Ok(h) = toward_zero_u32(f64::from(height.ceil()));

    IntRect::from_xywh(x, y, w.max(1), h.max(1))
  }
}
