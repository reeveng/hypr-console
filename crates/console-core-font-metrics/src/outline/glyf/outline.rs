//! TrueType outline types.

use crate::explicit_answers::Flag;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_never::Never;
use core::mem::size_of;

use super::super::{
  DrawError, Hinting, OutlinePen,
  path::{ToPathError, to_path},
  pen::PathStyle,
};
use console_core_font_reading::tables::glyf::PointCoord;
use console_core_font_reading::{
  tables::glyf::{Glyph, PointFlags},
  types::{F26Dot6, Fixed, GlyphId, Point},
};

#[doc = " Maximum number of points we support in a single outline including"]
#[doc = " composites."]
#[doc = ""]
#[doc = " TrueType uses a 16 bit integer to store contour end points so"]
#[doc = " we must keep the total count within this value."]
#[doc = ""]
#[doc = " The maxp <https://learn.microsoft.com/en-us/typography/opentype/spec/maxp>"]
#[doc = " table encodes `maxCompositePoints` as a `uint16` so the spec enforces"]
#[doc = " this limit."]
const MAX_POINTS: u64 =
  ::console_core_number_conversion::const_wrapped_integer!(unsigned u16 => u64, u16::MAX);

#[doc = " Represents the information necessary to scale a glyph outline."]
#[doc = ""]
#[doc = " Contains a reference to the glyph data itself as well as metrics that"]
#[doc = " can be used to compute the memory requirements for scaling the glyph."]
#[derive(Clone, Default)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "A glyph and its components can independently contribute instructions, variation data and overlapping contours"
  )
)]
pub struct Outline<'a> {
  pub glyph_id: GlyphId,
  #[doc = " The associated top-level glyph for the outline."]
  pub glyph: Option<Glyph<'a>>,
  #[doc = " Sum of the point counts of all simple glyphs in an outline."]
  pub points: u64,
  #[doc = " Sum of the contour counts of all simple glyphs in an outline."]
  pub contours: u64,
  #[doc = " Maximum number of points in a single simple glyph."]
  pub max_simple_points: u64,
  #[doc = " \"Other\" points are the unscaled or original scaled points."]
  #[doc = ""]
  #[doc = " The size of these buffer is the same and this value tracks the size"]
  #[doc = " for one (not both) of the buffers. This is the maximum of"]
  #[doc = " `max_simple_points` and the total number of points for all component"]
  #[doc = " glyphs in a single composite glyph."]
  pub max_other_points: u64,
  #[doc = " Maximum size of the component delta stack."]
  #[doc = ""]
  #[doc = " For composite glyphs in variable fonts, delta values are computed"]
  #[doc = " for each component. This tracks the maximum stack depth necessary"]
  #[doc = " to store those values during processing."]
  pub max_component_delta_stack: u64,
  #[doc = " Number of entries in the hinting value stack."]
  pub max_stack: u64,
  #[doc = " Number of CVT entries for copy-on-write support."]
  pub cvt_count: u64,
  #[doc = " Number of storage area entries for copy-on-write support."]
  pub storage_count: u64,
  #[doc = " Maximum number of points in the twilight zone for hinting."]
  pub max_twilight_points: u64,
  #[doc = " True if any component of a glyph has bytecode instructions."]
  pub has_hinting: bool,
  #[doc = " True if the glyph requires variation delta processing."]
  pub has_variations: bool,
  #[doc = " True if the glyph contains any simple or compound overlap flags."]
  pub has_overlaps: bool,
}

impl Outline<'_> {
  pub(super) fn embedded_hinting(&self, hinting: Hinting) -> Result<Flag, Never> {
    Ok(match hinting {
      Hinting::None => Flag::Clear,
      Hinting::Embedded => Flag::from(self.has_hinting),
    })
  }

  #[doc = " Returns the minimum size in bytes required to scale an outline based"]
  #[doc = " on the computed sizes."]
  #[must_use]
  pub fn required_buffer_size(&self, hinting: Hinting) -> Result<u64, Never> {
    let mut size = 0;
    let Ok(hinted) = self.embedded_hinting(hinting);

    {
      let Ok(fixed_index) =
        console_core_number_conversion::fixed_index(size_of::<Point<F26Dot6>>());
      let amount = u64::within_limits_multiply(self.points, fixed_index);
      size = u64::within_limits_add(size, amount);
    };

    {
      let Ok(amount) = self.required_buffer_size_amount(hinted);
      size = u64::within_limits_add(size, amount);
    };

    {
      let Ok(fixed_index) = console_core_number_conversion::fixed_index(size_of::<u16>());
      let amount = u64::within_limits_multiply(self.contours, fixed_index);
      size = u64::within_limits_add(size, amount);
    };

    {
      let Ok(fixed_index) = console_core_number_conversion::fixed_index(size_of::<PointFlags>());
      let amount = u64::within_limits_multiply(self.points, fixed_index);
      size = u64::within_limits_add(size, amount);
    };

    match Flag::from(self.has_variations) {
      Flag::Set => {
        {
          let Ok(fixed_index) =
            console_core_number_conversion::fixed_index(size_of::<Point<Fixed>>());
          let amount = u64::within_limits_multiply(self.max_simple_points, fixed_index);
          size = u64::within_limits_add(size, amount);
        };

        {
          let Ok(fixed_index) =
            console_core_number_conversion::fixed_index(size_of::<Point<Fixed>>());
          let amount = u64::within_limits_multiply(self.max_simple_points, fixed_index);
          size = u64::within_limits_add(size, amount);
        };

        {
          let Ok(fixed_index) =
            console_core_number_conversion::fixed_index(size_of::<Point<Fixed>>());
          let amount = u64::within_limits_multiply(self.max_component_delta_stack, fixed_index);
          size = u64::within_limits_add(size, amount);
        };
      }
      Flag::Clear => {}
    }

    match hinted {
      Flag::Set => {
        {
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(size_of::<i32>());
          let amount = u64::within_limits_multiply(self.max_stack, fixed_index);
          size = u64::within_limits_add(size, amount);
        };

        {
          let amount = u64::within_limits_multiply(
            u64::within_limits_add(self.cvt_count, self.storage_count),
            {
              let Ok(converted) = console_core_number_conversion::fixed_index(size_of::<i32>());
              converted
            },
          );
          size = u64::within_limits_add(size, amount);
        };

        {
          let Ok(fixed_index) =
            console_core_number_conversion::fixed_index(size_of::<Point<F26Dot6>>());
          let amount = u64::within_limits_multiply(
            self.max_twilight_points,
            u64::within_limits_add(u64::within_limits_multiply(fixed_index, 2), {
              let Ok(converted) =
                console_core_number_conversion::fixed_index(size_of::<PointFlags>());
              converted
            }),
          );
          size = u64::within_limits_add(size, amount);
        };
      }
      Flag::Clear => {}
    }

    match size {
      0 => {}
      _ => {
        {
          let Ok(amount) =
            ::console_core_number_conversion::fixed_index(core::mem::align_of::<i32>());
          size = u64::within_limits_add(size, {
            let Ok(native_position) = console_core_number_conversion::fitted::<_, u64>({
              let Ok(native_position_) = ::console_core_number_conversion::index(amount);
              native_position_
            });
            native_position
          });
        };
      }
    }

    Ok(size)
  }

  fn required_buffer_size_amount(&self, hinted: Flag) -> Result<u64, Never> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(size_of::<Point<i32>>());
    Ok(u64::within_limits_multiply(
      u64::within_limits_multiply(self.max_other_points, fixed_index),
      match hinted {
        Flag::Set => 2,
        Flag::Clear => 1,
      },
    ))
  }

  pub(super) fn ensure_point_count_limit(&self) -> Result<(), DrawError> {
    match crate::explicit_answers::UpperBound::from(self.points > MAX_POINTS) {
      crate::explicit_answers::UpperBound::Above => Err(DrawError::TooManyPoints(self.glyph_id)),
      crate::explicit_answers::UpperBound::NotAbove => Ok(()),
    }
  }
}

#[derive(Debug)]
pub struct ScaledOutline<'a, C>
where
  C: PointCoord,
{
  pub points: &'a mut [Point<C>],
  pub flags: &'a mut [PointFlags],
  pub contours: &'a mut [u16],
  pub phantom_points: [Point<C>; 4],
  pub hdmx_width: Option<u8>,
}

impl<'a, C> ScaledOutline<'a, C>
where
  C: PointCoord,
{
  pub(crate) fn new(
    points: &'a mut [Point<C>],
    phantom_points: [Point<C>; 4],
    flags: &'a mut [PointFlags],
    contours: &'a mut [u16],
    hdmx_width: Option<u8>,
  ) -> Result<Self, Never> {
    let x_shift = match &phantom_points {
      [element, ..] => element,
    }
    .x;

    match console_core_computer_concepts::Equality::from(x_shift == C::zeroed()) {
      console_core_computer_concepts::Equality::Unequal => {
        for point in points.iter_mut() {
          point.x = point.x - x_shift;
        }
      }
      console_core_computer_concepts::Equality::Equal => {}
    }

    Ok(Self {
      points,
      flags,
      contours,
      phantom_points,
      hdmx_width,
    })
  }

  #[must_use]
  pub fn adjusted_lsb(&self) -> Result<C, Never> {
    Ok(
      match &self.phantom_points {
        [element, ..] => element,
      }
      .x,
    )
  }

  #[must_use]
  pub fn adjusted_advance_width(&self) -> Result<C, Never> {
    Ok(match self.hdmx_width {
      Some(hdmx_width) => C::from_i32({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(hdmx_width);
        migrated_value
      }),
      None => {
        match &self.phantom_points {
          [_, element, ..] => element,
        }
        .x - match &self.phantom_points {
          [element, ..] => element,
        }
        .x
      }
    })
  }

  pub fn to_path(
    &self,
    path_style: PathStyle,
    pen: &mut impl OutlinePen,
  ) -> Result<(), ToPathError> {
    to_path(self.points, self.flags, self.contours, path_style, pen)
  }
}
