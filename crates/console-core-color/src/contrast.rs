//! Colors, and how far apart two of them are.
//!
//! Blends interpolate in Oklab with premultiplied alpha and clip to sRGB.
//! A share is a finite number by its type and is clamped to 0..=1.
//! Readable ink chooses opaque black or white by the higher WCAG contrast.
//!
//! Every color on this desktop is declared as a hue and how much of it, and
//! the lightness is worked out here rather than chosen: a color is told what
//! it has to be readable against and comes back as the softest shade that
//! clears it. That is the whole reason this file exists. Picking pastels by
//! eye and then measuring them afterwards gets a palette that passed once;
//! asking for the palest color that still clears 7:1 gets one that goes on
//! clearing it when the ground behind it changes.
//!
//! Oklch in, sRGB out. Lightness in oklch is close to lightness as an eye
//! reads it, so a binary search on it converges on the answer from either side
//! and the hue does not drift while it happens.
//!
//! What "clears it" means is two things at once. WCAG's ratio is the one the
//! law asks for and the one every checker reports. APCA is the one that knows
//! which of the two colors is the paper, and on a dark desktop that is the
//! difference that decides whether a shade is actually readable. They
//! disagree, and where they disagree this asks for both and takes whichever
//! binds harder. See `Floor`.
//!
//! ## Why a color is not three numbers, and a pair is not two strings
//!
//! `oklch_to_rgb(lightness, chroma, hue)` was three `f64` in an order that was
//! right because someone remembered it, and the compiler took them in any
//! order and said nothing. `Oklch` names its three, so the order is gone: a
//! color is written `Oklch { lightness, chroma, hue }` and there is nothing
//! left to get backwards.
//!
//! The pairs are worse, because they are asymmetric and read as if they are
//! not. `lightness_contrast(ink, ground)` answers a signed number whose sign is which of the
//! two is the paper, so swapping them does not fail, it lies. `HexColor` and
//! `Ground` are one word each at the call site and the swap stops compiling.
//! `contrast` takes them too, though its arithmetic is symmetric: every caller
//! has an ink and a ground in hand, and a reader should not have to know which
//! of the two functions cares.

use crate::{Color, Rgba};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_bytes::hex::{self, Case};
use console_core_finite_numbers::FiniteF64;
use console_core_never::Never;
use console_core_number_conversion::{fitted, toward_zero_u8};

use std::{cmp::Ordering, fmt};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Short(pub String);

impl fmt::Display for Short {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str(&self.0)
  }
}

impl std::error::Error for Short {}

const TO_LMS: [[f64; 3]; 3] = [
  [0.4122214708, 0.5363325363, 0.0514459929],
  [0.2119034982, 0.6806995451, 0.1073969566],
  [0.0883024619, 0.2817188376, 0.6299787005],
];

const FROM_LMS: [[f64; 3]; 3] = [
  [4.0767416621, -3.3077115913, 0.2309699292],
  [-1.2684380046, 2.6097574011, -0.3413193965],
  [-0.0041960863, -0.7034186147, 1.7076147010],
];

const TO_LAB: [[f64; 3]; 3] = [
  [0.2104542553, 0.7936177850, -0.0040720468],
  [1.9779984951, -2.4285922050, 0.4505937099],
  [0.0259040371, 0.7827717662, -0.8086757660],
];

const FROM_LAB: [[f64; 2]; 3] = [
  [0.3963377774, 0.2158037573],
  [-0.1055613458, -0.0638541728],
  [-0.0894841775, -1.2914855480],
];

enum TransferCurve {
  Linear,
  Power,
}

impl From<bool> for TransferCurve {
  fn from(linear: bool) -> Self {
    match linear {
      true => Self::Linear,
      false => Self::Power,
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the channel is a normalized linear RGB component passed to the sRGB transfer function"
  )
)]
fn to_srgb(channel: f64) -> Result<f64, Never> {
  Ok(match TransferCurve::from(channel <= 0.0031308) {
    TransferCurve::Linear => 12.92 * channel,
    TransferCurve::Power => 1.055 * channel.powf(1.0 / 2.4) - 0.055,
  })
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the channel is a normalized sRGB component passed to the inverse transfer function"
  )
)]
pub fn to_linear(channel: f64) -> Result<f64, Never> {
  Ok(match TransferCurve::from(channel <= 0.04045) {
    TransferCurve::Linear => channel / 12.92,
    TransferCurve::Power => ((channel + 0.055) / 1.055).powf(2.4),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the wrapped hue angle is measured in degrees"
  )
)]
pub struct Hue(pub f64);

impl fmt::Display for Hue {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(out)
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "lightness and chroma are dimensionless coordinates in the Oklch color space"
  )
)]
pub struct Oklch {
  pub lightness: f64,
  pub chroma: f64,
  pub hue: Hue,
}

#[derive(Debug, Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "all three fields are dimensionless Cartesian coordinates in the Oklab color space"
  )
)]
struct Oklab {
  lightness: f64,
  a: f64,
  b: f64,
}

impl Color {
  pub fn linear_rgb(self) -> Result<[f64; 3], Never> {
    let [Ok(red), Ok(green), Ok(blue)] = [self.red, self.green, self.blue].map(to_linear);
    Ok([red, green, blue])
  }

  pub fn luminance(self) -> Result<f64, Never> {
    let Ok([red, green, blue]) = self.linear_rgb();
    Ok(0.2126 * red + 0.7152 * green + 0.0722 * blue)
  }

  pub fn oklch(self) -> Result<Oklch, Never> {
    let Ok(Oklab { lightness, a, b }) = Oklab::of(self);

    Ok(Oklch {
      lightness,
      chroma: a.hypot(b),
      hue: Hue(b.atan2(a).to_degrees().rem_euclid(360.0)),
    })
  }
}

impl Oklab {
  fn of(color: Color) -> Result<Self, Never> {
    let Ok(linear) = color.linear_rgb();
    let mut roots = [0.0; 3];

    for (root, row) in roots.iter_mut().zip(TO_LMS) {
      let mixed: f64 = row
        .iter()
        .zip(&linear)
        .map(|(weight, channel)| weight * channel)
        .sum();

      *root = mixed.cbrt();
    }

    let mut lab = [0.0; 3];

    for (axis, row) in lab.iter_mut().zip(TO_LAB) {
      let mixed: f64 = row
        .iter()
        .zip(&roots)
        .map(|(weight, root)| weight * root)
        .sum();

      *axis = mixed;
    }

    let [lightness, a, b] = lab;

    Ok(Self { lightness, a, b })
  }

  fn rgb(self) -> Result<[f64; 3], Never> {
    let cubed =
      FROM_LAB.map(|[on_a, on_b]| (self.lightness + on_a * self.a + on_b * self.b).powi(3));
    let mut rgb = [0.0; 3];

    for (channel, row) in rgb.iter_mut().zip(FROM_LMS) {
      let mixed: f64 = row
        .iter()
        .zip(&cubed)
        .map(|(weight, cube)| weight * cube)
        .sum();
      let Ok(said) = to_srgb(mixed);

      *channel = said;
    }

    Ok(rgb)
  }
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

  pub fn of(color: Rgba) -> Result<Oklch, Never> {
    Color::from(color).oklch()
  }

  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "lightness is the dimensionless Oklch lightness coordinate"
    )
  )]
  pub fn at(self, lightness: f64) -> Result<Self, Never> {
    Ok(Oklch { lightness, ..self })
  }

  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "chroma is the dimensionless radial coordinate in the Oklch color space"
    )
  )]
  pub fn with(self, chroma: f64) -> Result<Self, Never> {
    Ok(Oklch { chroma, ..self })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ansi<'a>(pub &'a str);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ground<'a>(pub &'a str);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
  Length(u32),
  Digit(char),
}

impl fmt::Display for ParseError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      ParseError::Length(many) => {
        write!(to, "a color is six hex digits, and this is {many}")
      }
      ParseError::Digit(said) => write!(to, "{said} is not a hex digit"),
    }
  }
}

impl std::error::Error for ParseError {}

impl Rgba {
  pub const OPAQUE: u8 = 0xff;
  pub const BLACK: Self = Self {
    red: 0,
    green: 0,
    blue: 0,
    alpha: Self::OPAQUE,
  };
  pub const WHITE: Self = Self {
    red: 255,
    green: 255,
    blue: 255,
    alpha: Self::OPAQUE,
  };

  pub fn of(six: &str) -> Result<Rgba, ParseError> {
    let said = six_digits(six)?;
    let mut digits = said.chars();
    let red = band(&mut digits)?;
    let green = band(&mut digits)?;
    let blue = band(&mut digits)?;

    Ok(Rgba {
      red,
      green,
      blue,
      alpha: Rgba::OPAQUE,
    })
  }

  pub fn from_argb(color: u32) -> Result<Self, Never> {
    let [alpha, red, green, blue] = color.to_be_bytes();

    Ok(Self {
      red,
      green,
      blue,
      alpha,
    })
  }

  pub fn from_unit_rgb([red, green, blue]: [f64; 3]) -> Result<Option<Self>, Never> {
    Color {
      red,
      green,
      blue,
      alpha: 1.0,
    }
    .rgba()
  }

  pub fn argb(self) -> Result<u32, Never> {
    Ok(u32::from_be_bytes([
      self.alpha, self.red, self.green, self.blue,
    ]))
  }

  pub fn luminance(self) -> Result<f64, Never> {
    Color::from(self).luminance()
  }

  pub fn readable_ink(self) -> Result<Self, Never> {
    let Ok(luminance) = self.luminance();
    let lit = luminance + 0.05;

    Ok(match (1.05 / lit).partial_cmp(&(lit / 0.05)) {
      Some(Ordering::Equal | Ordering::Greater) => Self::WHITE,
      Some(Ordering::Less) | None => Self::BLACK,
    })
  }

  pub fn at(self, alpha: u8) -> Result<Rgba, Never> {
    Ok(Rgba { alpha, ..self })
  }
}

fn six_digits(six: &str) -> Result<&str, ParseError> {
  let said = match six.strip_prefix('#') {
    Some(after) => after,
    None => six,
  };
  let Ok(many) = fitted::<_, u32>(said.chars().count());

  match many {
    6 => Ok(said),
    many_2 => Err(ParseError::Length(many_2)),
  }
}

fn next_digit(digits: &mut impl Iterator<Item = char>) -> Result<char, ParseError> {
  match digits.next() {
    Some(digit) => Ok(digit),
    None => Err(ParseError::Length(0)),
  }
}

fn band(digits: &mut impl Iterator<Item = char>) -> Result<u8, ParseError> {
  let high = next_digit(digits)?;
  let low = next_digit(digits)?;
  let sixteens = nibble(high)?;
  let ones = nibble(low)?;

  Ok(sixteens.within_limits_multiply(16).within_limits_add(ones))
}

fn nibble(digit: char) -> Result<u8, ParseError> {
  match digit.to_digit(16) {
    Some(many) => {
      let Ok(byte) = toward_zero_u8(f64::from(many));

      Ok(byte)
    }
    None => Err(ParseError::Digit(digit)),
  }
}

#[derive(Debug, Clone, Copy)]
pub struct Blend {
  pub front: Rgba,
  pub back: Rgba,
  pub share: FiniteF64,
}

pub fn mix(blend: Blend) -> Result<Rgba, Never> {
  let share = f64::from(blend.share).clamp(0.0, 1.0);
  let foreground = Color::from(blend.front);
  let background = Color::from(blend.back);
  let front = share * foreground.alpha;
  let back = (1.0 - share) * background.alpha;
  let alpha = front + back;

  match alpha.total_cmp(&0.0) {
    Ordering::Equal => {
      return Ok(Rgba {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 0,
      });
    }
    Ordering::Less | Ordering::Greater => {}
  }

  let Ok(a) = Oklab::of(foreground);
  let Ok(b) = Oklab::of(background);
  let mixed = Oklab {
    lightness: (a.lightness * front + b.lightness * back) / alpha,
    a: (a.a * front + b.a * back) / alpha,
    b: (a.b * front + b.b * back) / alpha,
  };
  let Ok([red, green, blue]) = mixed.rgb();
  Color {
    red,
    green,
    blue,
    alpha,
  }
  .clipped_rgba()
}

impl From<Oklch> for Color {
  fn from(color: Oklch) -> Self {
    let radians = color.hue.0.to_radians();
    let lab = Oklab {
      lightness: color.lightness,
      a: color.chroma * radians.cos(),
      b: color.chroma * radians.sin(),
    };
    let Ok([red, green, blue]) = lab.rgb();
    Self {
      red,
      green,
      blue,
      alpha: 1.0,
    }
  }
}

pub fn oklch_to_rgb(color: Oklch) -> Result<[f64; 3], Never> {
  let rgb = Color::from(color);
  Ok([rgb.red, rgb.green, rgb.blue])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gamut {
  Inside,
  Outside,
}

impl From<bool> for Gamut {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Inside,
      false => Self::Outside,
    }
  }
}

pub fn in_gamut(color: Oklch) -> Result<Gamut, Never> {
  let Ok(rgb) = oklch_to_rgb(color);

  for channel in rgb {
    match Gamut::from((-0.0001..=1.0001).contains(&channel)) {
      Gamut::Inside => {}
      Gamut::Outside => return Ok(Gamut::Outside),
    }
  }

  Ok(Gamut::Inside)
}

pub fn fit(color: Oklch) -> Result<f64, Never> {
  let Ok(whole) = in_gamut(color);

  match whole {
    Gamut::Inside => return Ok(color.chroma),
    Gamut::Outside => {}
  }

  let (mut low, mut high) = (0.0, color.chroma);

  for _ in 0..40 {
    let middle = (low + high) / 2.0;

    let Ok(narrowed) = color.with(middle);
    let Ok(gamut) = in_gamut(narrowed);

    match gamut {
      Gamut::Inside => low = middle,
      Gamut::Outside => high = middle,
    }
  }

  Ok(low)
}

pub fn hexcode(color: Oklch) -> Result<String, Never> {
  let Ok(fitted) = fit(color);
  let Ok(narrowed) = color.with(fitted);
  let Ok(rgb) = oklch_to_rgb(narrowed);

  let mut code = String::new();

  for channel in rgb {
    let rounded = (channel.clamp(0.0, 1.0) * 255.0).round_ties_even();
    let Ok(byte) = toward_zero_u8(rounded);

    let Ok(()) = hex::append(&mut code, &[byte], Case::Lower);
  }

  Ok(code)
}

fn channel_byte(pair: Option<&[u8]>) -> Result<u8, Never> {
  let digits = match pair {
    // The permissive contrast reader also accepts a sign and a single digit.
    Some([b'+', low]) => [b'0', *low],
    Some([high, low]) => [*high, *low],
    Some(_) | None => {
      console_core_logging::warn!("a color is too short to hold three channels; read as zero");
      return Ok(0);
    }
  };

  match hex::decode_pair(digits) {
    Ok(value) => Ok(value),
    Err(_not_hex) => {
      match std::str::from_utf8(&digits) {
        Ok(text) => {
          console_core_logging::warn!("{text:?} in a color is not a hex number; read as zero");
        }
        Err(_not_text) => {
          console_core_logging::warn!("a color holds bytes that are not text; read as zero");
        }
      }
      Ok(0)
    }
  }
}

fn bytes(code: &str) -> Result<[u8; 3], Never> {
  let mut pairs = code.trim_start_matches('#').as_bytes().chunks_exact(2);
  let mut out = [0u8; 3];

  for channel in &mut out {
    let Ok(value) = channel_byte(pairs.next());
    *channel = value;
  }

  Ok(out)
}

fn channels(code: &str) -> Result<[f64; 3], Never> {
  let Ok(bytes) = rgba(code);
  let color = Color::from(bytes);

  Ok([color.red, color.green, color.blue])
}

fn rgba(code: &str) -> Result<Rgba, Never> {
  let Ok([red, green, blue]) = bytes(code);

  Ok(Rgba {
    red,
    green,
    blue,
    alpha: Rgba::OPAQUE,
  })
}

pub fn luminance(code: &str) -> Result<f64, Never> {
  let Ok(color) = rgba(code);

  color.luminance()
}

pub fn contrast(ink: Ansi<'_>, ground: Ground<'_>) -> Result<f64, Never> {
  let Ok(first) = luminance(ink.0);
  let Ok(second) = luminance(ground.0);

  Ok((first.max(second) + 0.05) / (first.min(second) + 0.05))
}

const BLACK_THRESHOLD: f64 = 0.022;
const BLACK_CLAMP: f64 = 1.414;

const GROUND_ON_LIGHT: f64 = 0.56;
const INK_ON_LIGHT: f64 = 0.57;
const INK_ON_DARK: f64 = 0.62;
const GROUND_ON_DARK: f64 = 0.65;
const SCALE: f64 = 1.14;
const OFFSET: f64 = 0.027;

const CLIP: f64 = 0.1;

const SAME: f64 = 0.0005;

fn apca_luminance(code: &str) -> Result<f64, Never> {
  let Ok([red, green, blue]) = channels(code);

  let luminance =
    0.2126729 * red.powf(2.4) + 0.7151522 * green.powf(2.4) + 0.0721750 * blue.powf(2.4);

  Ok(match luminance.partial_cmp(&BLACK_THRESHOLD) {
    Some(Ordering::Greater) => luminance,
    Some(Ordering::Less | Ordering::Equal) | None => {
      luminance + (BLACK_THRESHOLD - luminance).powf(BLACK_CLAMP)
    }
  })
}

fn scaled_contrast(ink: Ansi<'_>, ground: Ground<'_>) -> Result<(f64, f64), Never> {
  let Ok(text) = apca_luminance(ink.0);
  let Ok(background) = apca_luminance(ground.0);

  match (background - text).abs().partial_cmp(&SAME) {
    Some(Ordering::Less) => return Ok((0.0, 0.0)),
    Some(Ordering::Equal | Ordering::Greater) | None => {}
  }

  Ok(match background.partial_cmp(&text) {
    Some(Ordering::Greater) => (
      (background.powf(GROUND_ON_LIGHT) - text.powf(INK_ON_LIGHT)) * SCALE,
      -OFFSET,
    ),
    Some(Ordering::Less | Ordering::Equal) | None => (
      (background.powf(GROUND_ON_DARK) - text.powf(INK_ON_DARK)) * SCALE,
      OFFSET,
    ),
  })
}

pub fn lightness_contrast(ink: Ansi<'_>, ground: Ground<'_>) -> Result<f64, Never> {
  let Ok((raw, offset)) = scaled_contrast(ink, ground);

  Ok(match raw.abs().partial_cmp(&CLIP) {
    Some(Ordering::Less) => 0.0,
    Some(Ordering::Equal | Ordering::Greater) | None => (raw + offset) * 100.0,
  })
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "both thresholds are dimensionless: a WCAG contrast ratio and an APCA lightness contrast score"
  )
)]
pub struct Floor {
  pub ratio: f64,
  pub lightness_contrast: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clears {
  Yes,
  No,
}

impl From<bool> for Clears {
  fn from(clears_floor: bool) -> Self {
    match clears_floor {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

impl Floor {
  pub fn cleared_by(self, ink: Ansi<'_>, ground: Ground<'_>) -> Result<Clears, Never> {
    let Ok(contrast) = contrast(ink, ground);
    let Ok(lightness_contrast) = lightness_contrast(ink, ground);

    Ok(match Clears::from(contrast >= self.ratio) {
      Clears::Yes => Clears::from(lightness_contrast.abs() >= self.lightness_contrast),
      Clears::No => Clears::No,
    })
  }

  pub fn clears_all(self, ink: Ansi<'_>, grounds: &[String]) -> Result<Clears, Never> {
    for ground in grounds {
      let Ok(cleared) = self.cleared_by(ink, Ground(ground));

      match cleared {
        Clears::Yes => {}
        Clears::No => return Ok(Clears::No),
      }
    }

    Ok(Clears::Yes)
  }
}

impl fmt::Display for Floor {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      out,
      "{}:1 and Contrast {}",
      self.ratio, self.lightness_contrast
    )
  }
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "alpha is the dimensionless fraction of foreground mixed into each channel"
  )
)]
pub fn over(ink: Ansi<'_>, ground: Ground<'_>, alpha: f64) -> Result<String, Never> {
  let Ok(top) = bytes(ink.0);
  let Ok(bottom) = bytes(ground.0);

  let mut code = String::new();

  for (front, back) in top.iter().zip(bottom) {
    let mixed = f64::from(*front) * alpha + f64::from(back) * (1.0 - alpha);

    let rounded = mixed.round_ties_even();
    let Ok(byte) = toward_zero_u8(rounded);

    let Ok(()) = hex::append(&mut code, &[byte], Case::Lower);
  }

  Ok(code)
}

#[derive(Clone, Copy)]
enum Search {
  Lightest,
  Darkest,
}

fn clearing_at<'a>(
  from: Oklch,
  grounds: &'a [String],
  floor: Floor,
) -> Result<impl Fn(f64) -> Clears + 'a, Never> {
  Ok(move |lightness| {
    let Ok(at) = from.at(lightness);
    let Ok(code) = hexcode(at);
    let Ok(clears) = floor.clears_all(Ansi(&code), grounds);

    clears
  })
}

fn search(
  lightness: std::ops::RangeInclusive<f64>,
  way: Search,
  clears: impl Fn(f64) -> Clears,
) -> Result<f64, Never> {
  let (mut low, mut high) = lightness.into_inner();

  for _step in 0..48 {
    let middle = (low + high) / 2.0;

    match (way, clears(middle)) {
      (Search::Lightest, Clears::Yes) | (Search::Darkest, Clears::No) => high = middle,
      (Search::Lightest, Clears::No) | (Search::Darkest, Clears::Yes) => low = middle,
    }
  }

  Ok(match way {
    Search::Lightest => high,
    Search::Darkest => low,
  })
}

fn climb_lighter(
  from: Oklch,
  grounds: &[String],
  floor: Floor,
  clears: impl Fn(f64) -> Clears,
) -> Result<f64, Short> {
  match clears(1.0) {
    Clears::Yes => {
      let Ok(returned) = search(from.lightness..=1.0, Search::Lightest, clears);

      Ok(returned)
    }
    Clears::No => {
      let hue = from.hue;

      Err(Short(format!(
        "nothing at hue {hue} clears {floor} against {grounds:?}"
      )))
    }
  }
}

fn climb_darker(
  from: Oklch,
  ceilings: &[String],
  floor: Floor,
  clears: impl Fn(f64) -> Clears,
) -> Result<f64, Short> {
  match clears(0.0) {
    Clears::Yes => {
      let Ok(returned) = search(0.0..=from.lightness, Search::Darkest, clears);

      Ok(returned)
    }
    Clears::No => {
      let hue = from.hue;

      Err(Short(format!(
        "nothing at hue {hue} clears {floor} under {ceilings:?}"
      )))
    }
  }
}

pub fn lightest_clearing(from: Oklch, grounds: &[String], floor: Floor) -> Result<f64, Short> {
  match grounds {
    [] => return Ok(from.lightness),
    [_, ..] => {}
  }

  let Ok(clears) = clearing_at(from, grounds, floor);

  match clears(from.lightness) {
    Clears::Yes => Ok(from.lightness),
    Clears::No => climb_lighter(from, grounds, floor, clears),
  }
}

pub fn darkest_clearing(from: Oklch, ceilings: &[String], floor: Floor) -> Result<f64, Short> {
  match ceilings {
    [] => return Ok(from.lightness),
    [_, ..] => {}
  }

  let Ok(clears) = clearing_at(from, ceilings, floor);

  match clears(from.lightness) {
    Clears::Yes => Ok(from.lightness),
    Clears::No => climb_darker(from, ceilings, floor, clears),
  }
}

pub fn to_oklch(code: &str) -> Result<Oklch, Never> {
  let Ok(color) = rgba(code);

  Oklch::of(color)
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "amount is an offset in the dimensionless Oklch lightness coordinate"
  )
)]
pub fn lift(code: &str, amount: f64) -> Result<String, Never> {
  let Ok(color) = to_oklch(code);
  let Ok(lifted) = color.at((color.lightness + amount).min(1.0));

  hexcode(lifted)
}

#[cfg(test)]
mod the_channels {
  use super::*;

  #[test]
  fn contrast_reads_each_channel_independently() {
    assert_eq!(bytes("#aB+F80"), Ok([0xab, 15, 128]));
    assert_eq!(bytes("aBxx80"), Ok([0xab, 0, 128]));
  }

  #[test]
  fn six_hex_digits_are_three_channels_and_an_opaque_fourth() {
    assert_eq!(
      Rgba::of("deadbe"),
      Ok(Rgba {
        red: 0xde,
        green: 0xad,
        blue: 0xbe,
        alpha: 0xff
      })
    );
  }

  #[test]
  fn a_leading_hash_is_the_same_color() {
    assert_eq!(Rgba::of("#1a2b3c"), Rgba::of("1a2b3c"));
  }

  #[test]
  fn a_color_the_wrong_length_says_so_rather_than_coming_out_black() {
    assert_eq!(Rgba::of("1a2b3"), Err(ParseError::Length(5)));
    assert_eq!(Rgba::of(""), Err(ParseError::Length(0)));
  }

  #[test]
  fn something_that_is_not_a_color_names_the_digit_it_gave_up_on() {
    assert_eq!(Rgba::of("ff00zz"), Err(ParseError::Digit('z')));
  }

  #[test]
  fn what_the_palette_spends_is_read_back_the_same_either_case() {
    assert_eq!(Rgba::of("FF8800"), Rgba::of("ff8800"));
  }
}

#[cfg(test)]
mod the_space {
  use super::*;
  use std::error::Error;

  #[test]
  fn oklch_round_trips_without_byte_quantization() {
    let original = Color::from([0.123456789, 0.432109876, 0.812345678, 1.0]);
    let Ok(perceptual) = original.oklch();
    let result = Color::from(perceptual);
    assert!((original.red - result.red).abs() < 0.000001);
    assert!((original.green - result.green).abs() < 0.000001);
    assert!((original.blue - result.blue).abs() < 0.000001);
    assert_eq!(original.alpha, result.alpha);
  }

  fn round_trip(six: &str) -> Result<String, ParseError> {
    let color = Rgba::of(six)?;
    let Ok(oklch) = Oklch::of(color);
    let Ok(again) = hexcode(oklch);

    Ok(again)
  }

  #[test]
  fn a_color_the_palette_spends_comes_back_as_itself() -> Result<(), Box<dyn Error>> {
    for six in [
      "110b12", "231b26", "372c3a", "723b5f", "8a7d8e", "f7e7f3", "ffc2e7",
    ] {
      let again = round_trip(six)?;

      assert_eq!(again, six, "{six} did not survive the space");
    }

    Ok(())
  }

  #[test]
  fn the_ends_of_every_channel_survive() -> Result<(), Box<dyn Error>> {
    for six in ["000000", "ffffff", "ff0000", "00ff00", "0000ff"] {
      let again = round_trip(six)?;

      assert_eq!(again, six, "{six} did not survive the space");
    }

    Ok(())
  }

  #[test]
  fn gray_has_no_chroma_to_speak_of() -> Result<(), Box<dyn Error>> {
    let color = Rgba::of("808080")?;
    let Ok(oklch) = Oklch::of(color);

    assert!(oklch.chroma < 0.0001, "gray came out with a hue: {oklch:?}");

    Ok(())
  }
}

#[cfg(test)]
mod the_blends {
  use super::*;
  use std::error::Error;

  #[test]
  fn the_midpoint_follows_oklab() -> Result<(), Box<dyn Error>> {
    for (front_hex, back_hex, expected_hex) in [
      ("ffffff", "000000", "636363"),
      ("ff0000", "0000ff", "8c53a2"),
    ] {
      let front = Rgba::of(front_hex)?;
      let back = Rgba::of(back_hex)?;
      let expected = Rgba::of(expected_hex)?;
      let half = "0.5".parse::<FiniteF64>()?;
      let Ok(blended) = mix(Blend {
        front,
        back,
        share: half,
      });

      assert_eq!(blended, expected);
    }

    Ok(())
  }

  #[test]
  fn an_invisible_color_does_not_tint_the_mix() -> Result<(), Box<dyn Error>> {
    let red = Rgba::of("ff0000")?;
    let Ok(front) = red.at(0);
    let back = Rgba::of("0000ff")?;
    let half = "0.5".parse::<FiniteF64>()?;
    let Ok(blended) = mix(Blend {
      front,
      back,
      share: half,
    });
    let Ok(expected) = back.at(128);

    assert_eq!(blended, expected);
    let Ok(transparent) = mix(Blend {
      front,
      back: front,
      share: half,
    });

    assert_eq!(transparent.alpha, 0);

    Ok(())
  }

  #[test]
  fn a_share_is_bounded() -> Result<(), Box<dyn Error>> {
    for (said, expected) in [("-1", Rgba::WHITE), ("2", Rgba::BLACK)] {
      let share = said.parse::<FiniteF64>()?;
      let Ok(blended) = mix(Blend {
        front: Rgba::BLACK,
        back: Rgba::WHITE,
        share,
      });

      assert_eq!(blended, expected);
    }

    Ok(())
  }
}
