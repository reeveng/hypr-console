//! Helpers for selecting a font size and location in variation space.

use console_core_iteration::reject::*;
use crate::explicit_answers::DefaultClass;
use alloc::vec;
use alloc::vec::Vec;
use console_core_font_reading::types::Fixed;
use console_core_never::Never;

#[doc = " Type for a normalized variation coordinate."]
pub type NormalizedCoord = console_core_font_reading::types::F2Dot14;

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "This newtype stores the fractional component of a measurement in PixelsPerEm"
  )
)]
#[doc = "Font size in device pixels per em."]
#[derive(Copy, Clone, Default, PartialEq, PartialOrd, Debug)]
pub struct PixelsPerEm(pub f32);

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "This newtype stores the fractional component of a measurement in FontUnits"
  )
)]
#[doc = "Distance in the design grid of the font."]
#[derive(Copy, Clone, Default, PartialEq, PartialOrd, Debug)]
pub struct FontUnits(pub f32);

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "This newtype stores the fractional component of a measurement in Pixels"
  )
)]
#[doc = "Distance in bitmap pixels."]
#[derive(Copy, Clone, Default, PartialEq, PartialOrd, Debug)]
pub struct Pixels(pub f32);

#[doc = " Font size in pixels per em units."]
#[doc = ""]
#[doc = " Sizes in this crate are represented as a ratio of pixels to the size of"]
#[doc = " the em square defined by the font. This is equivalent to the `px` unit"]
#[doc = " in CSS (assuming a DPI scale factor of 1.0)."]
#[doc = ""]
#[doc = " To retrieve metrics and outlines in font units, use the [unscaled](Self::unscaled)"]
#[doc = " constructor on this type."]
#[derive(Copy, Clone, PartialEq, PartialOrd, Debug)]
pub struct Size(Option<f32>);

impl Size {
  #[doc = " Creates a new font size from the given value in pixels per em units."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "Size constructs the ratio of device pixels to one em from a numeric scale"
    )
  )]
  pub fn new(ppem: f32) -> Result<Self, Never> {
    Ok(Self(Some(ppem)))
  }

  #[doc = " Creates a new font size for generating unscaled metrics or outlines in"]
  #[doc = " font units."]
  #[must_use]
  pub fn unscaled() -> Result<Self, Never> {
    Ok(Self(None))
  }

  #[doc = " Returns the raw size in pixels per em units."]
  #[doc = ""]
  #[doc = " Results in `None` if the size is unscaled."]
  #[must_use]
  pub fn ppem(self) -> Result<Option<f32>, Never> {
    Ok(self.0)
  }

  #[doc = " Computes a linear scale factor for this font size and the given units"]
  #[doc = " per em value which can be retrieved from the [Metrics](crate::metrics::Metrics)"]
  #[doc = " type or from the [head](console_core_font_reading::tables::head::Head) table."]
  #[doc = ""]
  #[doc = " Returns 1.0 for an unscaled size or when `units_per_em` is 0."]
  #[must_use]
  pub fn linear_scale(self, units_per_em: u16) -> Result<f32, Never> {
    Ok(match self.0.reject(|_| units_per_em == 0) {
      Some(ppem) => ppem / f32::from(units_per_em),
      None => 1.0,
    })
  }

  #[doc = " Computes a fixed point linear scale factor that matches FreeType."]
  #[must_use]
  pub(crate) fn fixed_linear_scale(self, units_per_em: u16) -> Result<Fixed, Never> {
    Ok(match self.0.reject(|_| units_per_em == 0) {
      Some(ppem) => {
        ({
          let Ok(value) = Fixed::from_bits({
            let Ok(migrated_value) =
              console_core_number_conversion::toward_zero_i32(f64::from(ppem * 64.));
            migrated_value
          });
          value
        }) / ({
          let Ok(value) = Fixed::from_bits({
            let Ok(migrated_value) =
              console_core_number_conversion::wrapped::<_, i32>(units_per_em);
            migrated_value
          });
          value
        })
      }
      None => {
        let Ok(value) = Fixed::from_bits(i32::wrapping_mul(0x10000, 64));
        value
      }
    })
  }
}

#[doc = " Reference to an ordered sequence of normalized variation coordinates."]
#[doc = ""]
#[doc = " To convert from user coordinates see [`crate::AxisCollection::location`]."]
#[doc = ""]
#[doc = " This type represents a position in the variation space where each"]
#[doc = " coordinate corresponds to an axis (in the same order as the `fvar` table)"]
#[doc = " and is a normalized value in the range `[-1..1]`."]
#[doc = ""]
#[doc = " See [Coordinate Scales and Normalization](https://learn.microsoft.com/en-us/typography/opentype/spec/otvaroverview#coordinate-scales-and-normalization)"]
#[doc = " for further details."]
#[doc = ""]
#[doc = " If the array is larger in length than the number of axes, extraneous"]
#[doc = " values are ignored. If it is smaller, unrepresented axes are assumed to be"]
#[doc = " at their default positions (i.e. 0)."]
#[doc = ""]
#[doc = " A value of this type constructed with `default()` represents the default"]
#[doc = " position for each axis."]
#[doc = ""]
#[doc = " Normalized coordinates are ignored for non-variable fonts."]
#[derive(Copy, Clone, Default, Debug)]
pub struct LocationRef<'a>(&'a [NormalizedCoord]);

impl<'a> LocationRef<'a> {
  #[doc = " Creates a new sequence of normalized coordinates from the given array."]
  #[must_use]
  pub fn new(coords: &'a [NormalizedCoord]) -> Result<Self, Never> {
    Ok(Self(coords))
  }

  #[doc = " Returns the underlying array of normalized coordinates."]
  #[must_use]
  pub fn coords(&self) -> Result<&'a [NormalizedCoord], Never> {
    Ok(self.0)
  }

  #[doc = " Returns true if this represents the default location in variation"]
  #[doc = " space."]
  #[doc = ""]
  #[doc = " This is represented a set of normalized coordinates that is either"]
  #[doc = " empty or contains all zeroes."]
  #[must_use]
  pub fn is_default(&self) -> Result<DefaultClass, Never> {
    Ok(DefaultClass::from(
      self.0.is_empty() || self.0.iter().all(|coord| *coord == NormalizedCoord::ZERO),
    ))
  }

  #[doc = " Returns the underlying coordinate array if any of the entries are"]
  #[doc = " non-zero. Otherwise returns the empty slice."]
  #[doc = ""]
  #[doc = " This allows internal routines to bypass expensive variation code"]
  #[doc = " paths by just checking for an empty slice."]
  #[must_use]
  pub(crate) fn effective_coords(&self) -> Result<&'a [NormalizedCoord], Never> {
    let Ok(is_default) = self.is_default();

    Ok(match is_default {
      DefaultClass::Default => &[],
      DefaultClass::Other => self.0,
    })
  }
}

impl<'a> From<&'a [NormalizedCoord]> for LocationRef<'a> {
  fn from(value: &'a [NormalizedCoord]) -> Self {
    Self(value)
  }
}

impl<'a> IntoIterator for LocationRef<'a> {
  type IntoIter = core::slice::Iter<'a, NormalizedCoord>;
  type Item = &'a NormalizedCoord;

  fn into_iter(self) -> Self::IntoIter {
    self.0.iter()
  }
}

impl<'a> IntoIterator for &'_ LocationRef<'a> {
  type IntoIter = core::slice::Iter<'a, NormalizedCoord>;
  type Item = &'a NormalizedCoord;

  fn into_iter(self) -> Self::IntoIter {
    self.0.iter()
  }
}

#[doc = " Ordered sequence of normalized variation coordinates."]
#[doc = ""]
#[doc = " To produce from user coordinates see [`crate::AxisCollection::location`]."]
#[doc = ""]
#[doc = " This is an owned version of [`LocationRef`]. See the documentation on that"]
#[doc = " type for more detail."]
#[derive(Clone, Debug, Hash, Eq, PartialEq, Default)]
pub struct Location {
  coords: Vec<NormalizedCoord>,
}

impl Location {
  #[doc = " Creates a new location with the given number of normalized coordinates."]
  #[doc = ""]
  #[doc = " Coordinates default to zero. The OpenType axis count is a 16-bit field."]
  #[must_use]
  pub fn new(
    len: ::console_core_application_programming_interface_compatibility::NativeSize,
  ) -> Result<Self, Never> {
    Ok(Self {
      coords: vec![NormalizedCoord::default(); len.min(65_535)],
    })
  }

  #[doc = " Returns the underlying slice of normalized coordinates."]
  #[must_use]
  pub fn coords(&self) -> Result<&[NormalizedCoord], Never> {
    Ok(self.coords.as_slice())
  }

  #[doc = " Returns a mutable reference to the underlying slice of normalized"]
  #[doc = " coordinates."]
  pub fn coords_mut(&mut self) -> Result<&mut [NormalizedCoord], Never> {
    Ok(self.coords.as_mut_slice())
  }
}

impl<'a> From<&'a Location> for LocationRef<'a> {
  fn from(value: &'a Location) -> Self {
    LocationRef({
      let Ok(explicit_value) = value.coords();
      explicit_value
    })
  }
}

impl<'a> IntoIterator for &'a Location {
  type IntoIter = core::slice::Iter<'a, NormalizedCoord>;
  type Item = &'a NormalizedCoord;

  fn into_iter(self) -> Self::IntoIter {
    ({
      let Ok(explicit_value) = self.coords();
      explicit_value
    })
    .iter()
  }
}

impl<'a> IntoIterator for &'a mut Location {
  type IntoIter = core::slice::IterMut<'a, NormalizedCoord>;
  type Item = &'a mut NormalizedCoord;

  fn into_iter(self) -> Self::IntoIter {
    ({
      let Ok(explicit_value) = self.coords_mut();
      explicit_value
    })
    .iter_mut()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{FontRef, MetadataProvider};

  #[test]
  fn effective_coords() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::AVAR2_CHECKER)?;
    let Ok(location) = ({
      let value = font.axes();
      value
    })
    .location([("AVAR", 50.0), ("AVWK", 75.0)]);
    let loc_ref = LocationRef::from(&location);
    let Ok(is_default) = loc_ref.is_default();
    assert!(!matches!(is_default, DefaultClass::Default));
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(
      ({
        let Ok(explicit_value) = loc_ref.effective_coords();
        explicit_value
      })
      .len(),
    );
    assert_eq!(fixed_index, 2);
    Ok(())
  }

  #[test]
  fn effective_coords_for_default() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::AVAR2_CHECKER)?;
    let Ok(location) = ({
      let value = font.axes();
      value
    })
    .location([("AVAR", 0.0), ("AVWK", 0.0)]);
    let loc_ref = LocationRef::from(&location);
    let Ok(is_default) = loc_ref.is_default();
    assert!(matches!(is_default, DefaultClass::Default));
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(
      ({
        let Ok(explicit_value) = loc_ref.effective_coords();
        explicit_value
      })
      .len(),
    );
    assert_eq!(fixed_index, 0);
    assert_eq!(
      match console_core_number_conversion::fixed_index(
        ({
          let Ok(explicit_value) = loc_ref.coords();
          explicit_value
        })
        .len()
      ) {
        Ok(length) => length,
      },
      2
    );
    Ok(())
  }
}
