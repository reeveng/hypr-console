//! Straight-alpha sRGB colors. [`Color`] keeps extended-range sRGB channels
//! in double precision. Alpha is coverage and never scales the stored RGB.
//! [`Rgba`] and [`Srgba`] are the byte and single-precision interchange formats.
//! Black is 0.0 and reference white is 1.0. [`Color::rgba`] rejects
//! out-of-range values and [`Color::clipped_rgba`] clips them to the gamut.
//! [`Color::from_hex_literal`] accepts opaque `#RGB` and `#RRGGBB` literals.
//! The default `std` feature adds palettes, contrast and perceptual color math.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_number_conversion::{nearest_f32_from_f64, toward_zero_u8};
use core::fmt;

#[cfg(feature = "std")]
mod contrast;
#[cfg(feature = "std")]
pub use contrast::*;
#[cfg(feature = "std")]
pub mod palette;
#[cfg(feature = "std")]
pub mod temperature;

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Hue(pub f64);

impl fmt::Display for Hue {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(out)
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Oklch {
  pub lightness: f64,
  pub chroma: f64,
  pub hue: Hue,
}

impl Oklch {
  pub const BLACK: Self = Self {
    lightness: 0.0,
    chroma: 0.0,
    hue: Hue(0.0),
  };

  pub const WHITE: Self = Self {
    lightness: 1.0,
    ..Self::BLACK
  };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba<Channel = u8> {
  pub red: Channel,
  pub green: Channel,
  pub blue: Channel,
  pub alpha: Channel,
}

pub type Color = Rgba<f64>;

pub type Srgba = Rgba<f32>;

impl<Channel> Rgba<Channel>
where
  Self: From<[u8; 4]>,
{
  pub fn from_hex_literal(text: &str) -> Result<Option<Self>, Never> {
    let pairs = match text.trim().as_bytes() {
      &[b'#', r, g, b] => [[r, r], [g, g], [b, b]],
      &[b'#', r, rr, g, gg, b, bb] => [[r, rr], [g, gg], [b, bb]],
      _other_format => return Ok(None),
    };

    Ok(match pairs.map(console_core_bytes::hex::decode_pair) {
      [Ok(red), Ok(green), Ok(blue)] => Some(Self::from([red, green, blue, 255])),
      _invalid_digits => None,
    })
  }
}

impl From<Rgba> for Color {
  fn from(value: Rgba) -> Self {
    Self {
      red: f64::from(value.red) / 255.0,
      green: f64::from(value.green) / 255.0,
      blue: f64::from(value.blue) / 255.0,
      alpha: f64::from(value.alpha) / 255.0,
    }
  }
}

impl From<Srgba> for Color {
  fn from(value: Srgba) -> Self {
    Self {
      red: f64::from(value.red),
      green: f64::from(value.green),
      blue: f64::from(value.blue),
      alpha: f64::from(value.alpha),
    }
  }
}

impl Color {
  pub fn rgba(self) -> Result<Option<Rgba>, Never> {
    let channels = [self.red, self.green, self.blue, self.alpha];
    let in_range = channels.iter().all(|value| (0.0..=1.0).contains(value));
    Ok(in_range.then(|| {
      let Ok(bytes) = self.clipped_rgba();
      bytes
    }))
  }

  pub fn clipped_rgba(self) -> Result<Rgba, Never> {
    let [Ok(red), Ok(green), Ok(blue), Ok(alpha)] = [self.red, self.green, self.blue, self.alpha]
      .map(|value| toward_zero_u8(value.clamp(0.0, 1.0) * 255.0 + 0.5));
    Ok(Rgba {
      red,
      green,
      blue,
      alpha,
    })
  }

  pub fn srgba(self) -> Result<Srgba, Never> {
    let [Ok(red), Ok(green), Ok(blue), Ok(alpha)] =
      [self.red, self.green, self.blue, self.alpha].map(nearest_f32_from_f64);
    Ok(Srgba {
      red,
      green,
      blue,
      alpha,
    })
  }
}

impl<Channel> From<[Channel; 4]> for Rgba<Channel> {
  fn from([red, green, blue, alpha]: [Channel; 4]) -> Self {
    Self {
      red,
      green,
      blue,
      alpha,
    }
  }
}

impl From<[u8; 4]> for Color {
  fn from(bytes: [u8; 4]) -> Self {
    Self::from(Rgba::<u8>::from(bytes))
  }
}

impl From<[u8; 4]> for Srgba {
  fn from(bytes: [u8; 4]) -> Self {
    let color = Color::from(bytes);
    let Ok(single) = color.srgba();
    single
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn hex_literals_share_the_byte_and_float_conversions() {
    let bytes = [0xaa, 0xbb, 0xcc, 0xff];

    for text in ["#abc", "#ABC", " #AAbbCC "] {
      assert_eq!(Color::from_hex_literal(text), Ok(Some(Color::from(bytes))));
      assert_eq!(Srgba::from_hex_literal(text), Ok(Some(Srgba::from(bytes))));
      assert_eq!(
        Rgba::<u8>::from_hex_literal(text),
        Ok(Some(Rgba::<u8>::from(bytes)))
      );
    }

    for text in [
      "#😀ab", "#éa", "#猫", "#ééé", "#abcdefg", "#ggg", "red", "abc", "#ffff",
    ] {
      assert_eq!(Color::from_hex_literal(text), Ok(None), "{text}");
    }
  }

  #[test]
  fn every_channel_round_trips_through_the_working_color() {
    for channel in 0..=255_u8 {
      let input = Rgba {
        red: channel,
        green: !channel,
        blue: 93,
        alpha: channel,
      };
      let color = Color::from(input);
      assert_eq!(color.rgba(), Ok(Some(input)));
      let Ok(single) = color.srgba();
      assert_eq!(Color::from(single).rgba(), Ok(Some(input)));
    }
  }

  #[test]
  fn precision_and_transparent_rgb_survive_until_quantization() {
    let input = Srgba::from([0.12345, 0.45678, 0.98765, 0.0]);
    assert_eq!(
      Srgba::from([255, 0, 0, 0]),
      Srgba::from([1.0, 0.0, 0.0, 0.0])
    );
    let color = Color::from(input);
    assert_eq!(color.srgba(), Ok(input));
    let extended = Color {
      red: -0.5,
      green: 1.5,
      blue: 0.5,
      ..color
    };
    assert_eq!(extended.rgba(), Ok(None));
    assert_eq!(
      extended.clipped_rgba(),
      Ok(Rgba {
        red: 0,
        green: 255,
        blue: 128,
        alpha: 0
      })
    );
    assert_eq!(
      Color {
        red: f64::NAN,
        ..color
      }
      .rgba(),
      Ok(None)
    );
  }
}
