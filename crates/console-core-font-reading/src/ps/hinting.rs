//! Hinting parameters.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_font_types::Fixed;

pub const MAX_BLUE_VALUES: usize = 7;

#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub struct Blues {
  values: [(Fixed, Fixed); MAX_BLUE_VALUES],
  len: u32,
}

impl Blues {
  pub fn new(mut values: impl Iterator<Item = Fixed>) -> Result<Self, console_core_never::Never> {
    let mut blues = Self::default();

    for slot in &mut blues.values {
      let first = match values.next() {
        Some(value) => value,
        None => break,
      };
      let second = match values.next() {
        Some(value) => value,
        None => break,
      };
      *slot = (first, second);
      blues.len = blues.len.within_limits_add(1);
    }

    Ok(blues)
  }

  pub fn values(&self) -> Result<&[(Fixed, Fixed)], console_core_never::Never> {
    let Ok(indices) = console_core_number_conversion::indices_to(..u64::from(self.len));

    Ok(match self.values.get(indices) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => &[],
    })
  }
}

pub const MAX_STEM_SNAPS: usize = 12;

#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub struct StemSnaps {
  values: [Fixed; MAX_STEM_SNAPS],
  len: u32,
}

impl StemSnaps {
  pub fn new(values: impl Iterator<Item = Fixed>) -> Result<Self, console_core_never::Never> {
    let mut snaps = Self::default();

    for (value, target_value) in values.take(MAX_STEM_SNAPS).zip(&mut snaps.values) {
      *target_value = value;
      {
        let (explicit_arithmetic_amount, explicit_arithmetic_place) = (1, &mut snaps.len);
        *explicit_arithmetic_place = ::core::primitive::u32::wrapping_add(
          *explicit_arithmetic_place,
          explicit_arithmetic_amount,
        )
      };
    }

    Ok(snaps)
  }

  pub fn values(&self) -> Result<&[Fixed], console_core_never::Never> {
    let Ok(indices) = console_core_number_conversion::indices_to(..u64::from(self.len));

    Ok(match self.values.get(indices) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => &[],
    })
  }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HintingParams {
  pub blues: Blues,
  pub family_blues: Blues,
  pub other_blues: Blues,
  pub family_other_blues: Blues,
  pub blue_scale: Fixed,
  pub blue_shift: Fixed,
  pub blue_fuzz: Fixed,
  pub language_group: i32,
}

impl Default for HintingParams {
  fn default() -> Self {
    let Ok(value_1) = Fixed::from_f64(0.039625);
    let Ok(value_2) = Fixed::from_i32(7);

    Self {
      blues: Blues::default(),
      other_blues: Blues::default(),
      family_blues: Blues::default(),
      family_other_blues: Blues::default(),

      blue_scale: value_1,
      blue_shift: value_2,
      blue_fuzz: Fixed::ONE,
      language_group: 0,
    }
  }
}
