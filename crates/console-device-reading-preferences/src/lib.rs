//! The stored reading preferences. The two paint roles share one codec.
//! Size reads keep the clamping behaviour of older books. Checked writes
//! accept only sizes that the reader can display.

#![forbid(unsafe_code)]

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::{Hue, Oklch};
use console_core_finite_numbers::FiniteF64;
use console_core_never::Never;
use console_core_number_conversion::{fitted, whole_u32};
use console_core_schema::{
  Choices, Codec, Integer, InvalidInteger, Schema, Shape, Structural, Unsigned,
};
use console_core_words::Words;
use console_device_preferences::{LocalDefaults, Preference};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextScale(pub f64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Paint {
  Desktop,
  Chosen(Oklch),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
#[schema(word)]
pub enum ColorRole {
  #[words(word = "background", key = "books-background")]
  Background,
  #[words(word = "text", key = "books-text")]
  Text,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Words)]
#[schema(word)]
pub enum Typeface {
  #[default]
  #[words(word = "serif", says = "Serif")]
  Serif,
  #[words(word = "sans-serif", says = "Sans Serif")]
  SansSerif,
  #[words(word = "monospaced", says = "Monospaced")]
  Monospaced,
  #[words(word = "fantasque", says = "Fantasque")]
  Fantasque,
}

pub const TYPEFACES: &[Typeface] = Typeface::VARIANTS;

impl Typeface {
  #[must_use]
  pub fn family(self) -> Result<&'static str, Never> {
    Ok(match self {
      Typeface::Serif => console_core_fonts::SERIF,
      Typeface::SansSerif => console_core_fonts::LETTERS,
      Typeface::Monospaced => console_core_fonts::MONOSPACED,
      Typeface::Fantasque => console_core_fonts::ICONS,
    })
  }

  pub fn choose(self) -> Result<(), Never> {
    LocalDefaults::run(FACE.choose(self))
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextSize(pub u32);

impl Default for TextSize {
  fn default() -> Self {
    SIZE.fallback
  }
}

impl TextSize {
  pub const SMALLEST: TextSize = TextSize(14);

  pub const LARGEST: TextSize = TextSize(44);

  const STEP: u32 = 2;

  fn within(size: u32) -> Result<TextSize, Never> {
    Ok(TextSize(
      size.clamp(TextSize::SMALLEST.0, TextSize::LARGEST.0),
    ))
  }

  pub fn larger(self) -> Result<TextSize, Never> {
    TextSize::within(self.0.within_limits_add(TextSize::STEP))
  }

  pub fn smaller(self) -> Result<TextSize, Never> {
    TextSize::within(self.0.within_limits_subtract(TextSize::STEP))
  }

  pub fn scaled(self, by: TextScale) -> Result<TextSize, Never> {
    let Ok(size) = whole_u32(f64::from(self.0) * by.0);

    TextSize::within(size)
  }

  pub fn heading(self) -> Result<u32, Never> {
    Ok(self.0.within_limits_multiply(15).within_limits_divide(11))
  }

  pub fn choose(self) -> Result<(), Never> {
    LocalDefaults::run(SIZE.choose(self))
  }
}

#[must_use]
pub fn serialize(paint: Paint) -> Result<String, Never> {
  Ok(match paint {
    Paint::Desktop => DESKTOP.to_string(),
    Paint::Chosen(color) => format!("{} {} {}", color.lightness, color.chroma, color.hue),
  })
}

impl ColorRole {
  pub fn choose(self, paint: Paint) -> Result<(), Never> {
    let Ok(preference) = self.preference();
    LocalDefaults::run(preference.choose(paint))
  }
}

pub const FACE: Preference<Choices<Typeface>> = Preference {
  key: "books-typeface",
  schema: Typeface::SCHEMA,
  fallback: Typeface::Serif,
};

pub const SIZE: Preference<SizeSchema> = Preference {
  key: "books-text-size",
  schema: SizeSchema,
  fallback: TextSize(22),
};

pub struct SizeSchema;

impl Schema for SizeSchema {
  type Value = TextSize;
  type Encoded = str;
  type Description = core::ops::RangeInclusive<TextSize>;
  type Requirements = ();
  type Error = InvalidInteger;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(TextSize::SMALLEST..=TextSize::LARGEST)
  }

  fn check(&self, value: &TextSize) -> Result<(), InvalidInteger> {
    let Ok(bounds) = self.describe();
    bounds
      .contains(value)
      .then_some(())
      .ok_or(InvalidInteger::OutOfRange)
  }

  fn read(&self, input: &str, _: &mut ()) -> Result<TextSize, InvalidInteger> {
    let size = Unsigned(0..=u32::MAX).decode(input)?;
    let Ok(fitted_size) = TextSize::within(size);
    Ok(fitted_size)
  }

  fn write(&self, size: &TextSize, _: &mut ()) -> Result<String, InvalidInteger> {
    Ok(size.0.to_string())
  }
}

impl Structural for SizeSchema {
  fn shape(&self) -> Result<Shape, Never> {
    let Ok(bounds) = self.describe();
    let Ok(min) = fitted(bounds.start().0);
    let Ok(max) = fitted(bounds.end().0);
    Integer(min..=max).shape()
  }
}

pub const DESKTOP: &str = "desktop";

impl ColorRole {
  pub fn preference(self) -> Result<Preference<PaintSchema>, Never> {
    let Ok(key) = self.key();
    Ok(Preference {
      key,
      fallback: Paint::Desktop,
      schema: PaintSchema,
    })
  }
}

pub struct PaintSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidPaint {
  Components,
  Lightness,
  Chroma,
  Hue,
}

impl PaintSchema {
  pub fn components([lightness, chroma, hue]: [&str; 3]) -> Result<Paint, InvalidPaint> {
    let light = lightness
      .parse::<FiniteF64>()
      .map_err(|_| InvalidPaint::Lightness)?;
    let strength = chroma
      .parse::<FiniteF64>()
      .map_err(|_| InvalidPaint::Chroma)?;
    let angle = hue.parse::<FiniteF64>().map_err(|_| InvalidPaint::Hue)?;
    Ok(Paint::Chosen(Oklch {
      lightness: f64::from(light),
      chroma: f64::from(strength),
      hue: Hue(f64::from(angle)),
    }))
  }
}

impl Schema for PaintSchema {
  type Value = Paint;
  type Encoded = str;
  type Description = (&'static str, [&'static str; 3]);
  type Requirements = ();
  type Error = InvalidPaint;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok((DESKTOP, ["lightness", "chroma", "hue"]))
  }

  fn check(&self, value: &Paint) -> Result<(), InvalidPaint> {
    match value {
      Paint::Desktop => Ok(()),
      Paint::Chosen(color) => {
        color
          .lightness
          .is_finite()
          .then_some(())
          .ok_or(InvalidPaint::Lightness)?;
        color
          .chroma
          .is_finite()
          .then_some(())
          .ok_or(InvalidPaint::Chroma)?;
        color
          .hue
          .0
          .is_finite()
          .then_some(())
          .ok_or(InvalidPaint::Hue)
      }
    }
  }

  fn read(&self, raw: &str, _: &mut ()) -> Result<Paint, InvalidPaint> {
    let mut components = raw.split_whitespace();

    match (
      components.next(),
      components.next(),
      components.next(),
      components.next(),
    ) {
      (Some(DESKTOP), None, None, None) => Ok(Paint::Desktop),
      (Some(lightness), Some(chroma), Some(hue), None) => {
        Self::components([lightness, chroma, hue])
      }
      _ => Err(InvalidPaint::Components),
    }
  }

  fn write(&self, value: &Paint, _: &mut ()) -> Result<String, InvalidPaint> {
    let Ok(text) = serialize(*value);
    Ok(text)
  }
}
