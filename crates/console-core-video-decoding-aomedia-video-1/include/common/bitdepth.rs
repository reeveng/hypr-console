#![forbid(unsafe_code)]
use crate::include::common::intops::clip;
use crate::src::align::Align8;
use crate::src::align::Align16;
use crate::src::align::ArrayDefault;
use std::ffi::c_int;
use std::ffi::c_uint;
use std::fmt;
use std::fmt::Display;
use std::fmt::Formatter;
use std::ops::Add;
use std::ops::Div;
use std::ops::Mul;
use std::ops::Rem;
use std::ops::Shr;
use zerocopy::FromBytes;
use zerocopy::IntoBytes;

pub trait FromPrimitive<T> {
  fn from_prim(t: T) -> Self;
}

pub trait ToPrimitive<T> {
  fn to_prim(self) -> T;
}

pub trait AsPrimitive {
  fn as_<T>(self) -> T
  where
    Self: ToPrimitive<T>;
}

impl<T, U> ToPrimitive<U> for T
where
  U: FromPrimitive<T>,
{
  fn to_prim(self) -> U {
    FromPrimitive::from_prim(self)
  }
}

impl<U> AsPrimitive for U {
  fn as_<T>(self) -> T
  where
    Self: ToPrimitive<T>,
  {
    self.to_prim()
  }
}

mod primitive_casts {
  use super::FromPrimitive;

  macro_rules! impl_FromPrimitive {
      ($T:ty => $U:ty) => {
          impl FromPrimitive<$T> for $U {
              fn from_prim(t: $T) -> $U {
                  t as $U
              }
          }
      };
      ($T:ty => {$($U:ty),*}) => {
          $(impl_FromPrimitive!($T => $U);)*
      };
      ($T:ty => {$($U:ty),*, ...}) => {
          $(impl_FromPrimitive!($T => $U);)*
          impl_FromPrimitive!($T => {u8, u16, u32, u64, u128, usize});
          impl_FromPrimitive!($T => {i8, i16, i32, i64, i128, isize});
          impl_FromPrimitive!($T => {f32, f64});
      };
  }

  impl_FromPrimitive!(u8 => {char, ...});
  impl_FromPrimitive!(u16 => {, ...});
  impl_FromPrimitive!(u32 => {, ...});
  impl_FromPrimitive!(u64 => {, ...});
  impl_FromPrimitive!(u128 => {, ...});
  impl_FromPrimitive!(usize => {, ...});

  impl_FromPrimitive!(i8 => {, ...});
  impl_FromPrimitive!(i16 => {, ...});
  impl_FromPrimitive!(i32 => {, ...});
  impl_FromPrimitive!(i64 => {, ...});
  impl_FromPrimitive!(i128 => {, ...});
  impl_FromPrimitive!(isize => {, ...});

  impl_FromPrimitive!(f32 => {, ...});
  impl_FromPrimitive!(f64 => {, ...});
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BPC {
  BPC8,
  BPC16,
}

impl BPC {
  #[must_use]
  pub fn from_bitdepth_max(bitdepth_max: c_int) -> Self {
    match bitdepth_max {
      255 => Self::BPC8,
      _ => Self::BPC16,
    }
  }

  #[must_use]
  pub const fn bitdepth(&self) -> u8 {
    match self {
      Self::BPC8 => 8,
      Self::BPC16 => 16,
    }
  }

  #[doc = ""]
  #[doc = "`T` is generally meant to be `usize` or `isize`."]
  #[must_use]
  pub fn pxstride<T>(&self, n: T) -> T
  where
    T: Copy + Eq + From<u8> + Div<Output = T> + Rem<Output = T>,
  {
    let scale = T::from(match self {
      Self::BPC8 => 1,
      Self::BPC16 => 2,
    });
    assert!(
      n % scale == T::from(0),
      "pixel stride must be a whole number of samples"
    );
    n / scale
  }

  #[doc = ""]
  #[doc = "`T` is generally meant to be `usize` or `isize`."]
  #[must_use]
  pub fn coef_stride<T>(&self, n: T) -> T
  where
    T: Copy + Eq + From<u8> + Div<Output = T> + Rem<Output = T>,
  {
    let scale = T::from(match self {
      Self::BPC8 => 2,
      Self::BPC16 => 4,
    });
    assert!(
      n % scale == T::from(0),
      "coefficient stride must be a whole number of samples"
    );
    n / scale
  }
}

pub trait BitDepth: Clone + Copy {
  const BPC: BPC;
  const BITDEPTH: u8 = Self::BPC.bitdepth();

  type Pixel: Copy
    + Ord
    + Add<Output = Self::Pixel>
    + Mul<Output = Self::Pixel>
    + Shr<u8, Output = Self::Pixel>
    + From<u8>
    + Into<u16>
    + Into<i32>
    + TryFrom<i32>
    + FromPrimitive<u16>
    + FromPrimitive<c_int>
    + FromPrimitive<c_uint>
    + ToPrimitive<i16>
    + ToPrimitive<c_int>
    + ToPrimitive<c_uint>
    + FromBytes
    + IntoBytes
    + zerocopy::KnownLayout
    + zerocopy::Immutable;

  type AlignPixelX8: Copy;

  type Coef: Copy
    + From<i16>
    + Into<i32>
    + FromPrimitive<i16>
    + FromPrimitive<u16>
    + FromPrimitive<c_int>
    + FromPrimitive<c_uint>
    + ToPrimitive<c_int>
    + ToPrimitive<c_uint>
    + Add<Output = Self::Coef>
    + FromBytes
    + IntoBytes
    + zerocopy::KnownLayout
    + zerocopy::Immutable
    + Display;

  type Entry: Copy
    + Default
    + ArrayDefault
    + FromPrimitive<i16>
    + FromPrimitive<c_int>
    + ToPrimitive<c_int>
    + IntoBytes
    + FromBytes
    + zerocopy::KnownLayout
    + zerocopy::Immutable;

  type Scaling: AsRef<[u8]> + AsMut<[u8]> + ArrayDefault + Copy;
  const SCALING_BITS: u32;
  const SCALING_SIZE: usize = 1_usize.wrapping_shl(Self::SCALING_BITS);

  type BitDepthMax;

  type DisplayPixel: Display;

  fn new(bitdepth_max: Self::BitDepthMax) -> Self;

  #[doc = "construct a [`BitDepth`], [`BitDepth::from_c`] is a uniform way to"]
  #[doc = "construct a [`BitDepth`] from its C representation, a [`c_int`]."]
  #[doc = ""]
  #[doc = "Since [`BitDepth`]-dependent `fn` ptr types use type erasure, they"]
  #[doc = "always pass the `bitdepth_max` last argument (even for `8bpc``fn`s"]
  #[doc = "where it's superfluous (it's constant)), so we need to convert from"]
  #[doc = "that `bitdepth_max: c_int` arg back to a [`BitDepth`]."]
  fn from_c(bitdepth_max: c_int) -> Self;

  #[must_use]
  fn into_c(self) -> c_int {
    <Self::Pixel as Into<c_int>>::into(self.bitdepth_max())
  }

  fn pixel_copy(dest: &mut [Self::Pixel], src: &[Self::Pixel], n: usize) {
    match (dest.get_mut(..n), src.get(..n)) {
      (Some(destination), Some(source)) => {
        assert!(destination.len() == source.len());
        destination.copy_from_slice(source);
      }
      _outside_rows => panic!("pixel copy exceeds the source or destination span"),
    }
  }

  fn pixel_set(dest: &mut [Self::Pixel], val: Self::Pixel, n: usize) {
    match dest.get_mut(..n) {
      Some(destination) => destination.fill(val),
      None => panic!("pixel fill exceeds the destination span"),
    }
  }

  fn display(pixel: Self::Pixel) -> Self::DisplayPixel;

  #[must_use]
  fn iclip_pixel<T>(&self, pixel: T) -> Self::Pixel
  where
    T: Copy + Ord + TryInto<Self::Pixel> + ToPrimitive<Self::Pixel>,
    Self::Pixel: Into<T>,
  {
    clip(pixel, Self::Pixel::from(0_u8), self.bitdepth_max())
  }

  #[must_use]
  fn pxstride<T>(n: T) -> T
  where
    T: Copy + Eq + From<u8> + Div<Output = T> + Rem<Output = T>,
  {
    Self::BPC.pxstride(n)
  }

  fn bitdepth(&self) -> u8;

  fn bitdepth_max(&self) -> Self::Pixel;

  fn get_intermediate_bits(&self) -> u8;

  const PREP_BIAS: i16;

  #[must_use]
  fn sub_prep_bias(pixel: i32) -> i16 {
    match ::console_core_number_conversion::wrapped::<_, ::core::primitive::i16>(
      ::core::primitive::i32::wrapping_sub(pixel, i32::from(Self::PREP_BIAS)),
    ) {
      ::core::result::Result::Ok(converted_position) => converted_position,
    }
  }
}

#[derive(Clone, Copy)]
pub struct BitDepth8;

impl BitDepth for BitDepth8 {
  const BPC: BPC = BPC::BPC8;

  type Pixel = u8;

  type AlignPixelX8 = Align8<[Self::Pixel; 0]>;

  type Coef = i16;

  type Entry = i8;

  type Scaling = [u8; Self::SCALING_SIZE];
  const SCALING_BITS: u32 = 8;

  type BitDepthMax = ();

  type DisplayPixel = DisplayPixel8;

  fn new(_bitdepth_max: Self::BitDepthMax) -> Self {
    Self
  }

  fn from_c(_bitdepth_max: c_int) -> Self {
    Self::new(())
  }

  fn display(pixel: Self::Pixel) -> Self::DisplayPixel {
    DisplayPixel8(pixel)
  }

  fn bitdepth(&self) -> u8 {
    Self::BITDEPTH
  }

  fn bitdepth_max(&self) -> Self::Pixel {
    255
  }

  fn get_intermediate_bits(&self) -> u8 {
    4
  }

  const PREP_BIAS: i16 = 0;
}

#[derive(Clone, Copy)]
pub struct BitDepth16 {
  bitdepth_max: <Self as BitDepth>::BitDepthMax,
}

impl BitDepth for BitDepth16 {
  const BPC: BPC = BPC::BPC16;

  type Pixel = u16;

  type AlignPixelX8 = Align16<[Self::Pixel; 0]>;

  type Coef = i32;

  type Entry = i16;

  type Scaling = [u8; Self::SCALING_SIZE];
  const SCALING_BITS: u32 = 12;

  type BitDepthMax = Self::Pixel;

  type DisplayPixel = DisplayPixel16;

  fn new(bitdepth_max: Self::BitDepthMax) -> Self {
    Self { bitdepth_max }
  }

  fn from_c(bitdepth_max: c_int) -> Self {
    Self::new(bitdepth_max.as_())
  }

  fn display(pixel: Self::Pixel) -> Self::DisplayPixel {
    DisplayPixel16(pixel)
  }

  fn bitdepth(&self) -> u8 {
    match ::console_core_number_conversion::wrapped::<_, ::core::primitive::u8>(
      ::core::primitive::u32::wrapping_sub(Self::Pixel::BITS, self.bitdepth_max.leading_zeros()),
    ) {
      ::core::result::Result::Ok(converted_position) => converted_position,
    }
  }

  fn bitdepth_max(&self) -> Self::Pixel {
    self.bitdepth_max
  }

  #[doc = "- 2 for 12 bits/component."]
  fn get_intermediate_bits(&self) -> u8 {
    ::core::primitive::u8::wrapping_sub(14, self.bitdepth())
  }

  #[doc = "Subtract a bias to ensure the output fits in [`i16`]."]
  const PREP_BIAS: i16 = 8192;
}

pub struct DisplayPixel8(<BitDepth8 as BitDepth>::Pixel);

impl Display for DisplayPixel8 {
  fn fmt(&self, f: &mut Formatter) -> fmt::Result {
    write!(f, "{:02x}", self.0)
  }
}

pub struct DisplayPixel16(<BitDepth16 as BitDepth>::Pixel);

impl Display for DisplayPixel16 {
  fn fmt(&self, f: &mut Formatter) -> fmt::Result {
    write!(f, "{:03x}", self.0)
  }
}

pub type LeftPixelRow<Pixel> = [Pixel; 4];
pub type LeftPixelRow2px<Pixel> = [Pixel; 2];
