//! The stored reading preferences. The two paint roles share one codec.
//! Size reads keep the clamping behaviour of older books. Checked writes
//! accept only sizes that the reader can display.

use super::{ColorRole, Paint, TextSize, Typeface, serialize};
use console_core_color::{Hue, Oklch};
use console_core_finite_numbers::FiniteF64;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_schema::{
  Choices, Codec, Integer, InvalidInteger, Schema, Shape, Structural, Unsigned,
};
use console_defaults::Preference;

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

#[cfg(test)]
mod tests {
  use super::*;
  use crate::reading::appearance::Appearance;
  use console_core_schema::{Effect, laws};
  use console_defaults::{Setting, Store, Unread};
  use std::path::{Path, PathBuf};

  struct Snapshot(Option<String>);

  impl Store for Snapshot {
    fn path(&mut self) -> Result<Option<PathBuf>, Never> {
      Ok(Some(PathBuf::from("defaults")))
    }

    fn read(&mut self, at: &Path) -> Result<String, Unread> {
      self.0.take().ok_or_else(|| Unread {
        at: at.to_owned(),
        fault: "read twice".to_string(),
      })
    }

    fn set(&mut self, _: &Path, _: Setting<'_>) -> Result<(), Never> {
      self.0 = Some(String::from("unexpected write"));
      Ok(())
    }
  }

  #[test]
  fn all_fields_come_from_one_snapshot() {
    let mut store = Snapshot(Some("books-typeface=fantasque\nbooks-background=0.1 0.2 0.3\nbooks-text=0.5 0.5 0.5\nbooks-text-size=40".to_owned()));
    let Ok(result) = Appearance::load().run(&mut store);
    assert_eq!(result.typeface, Typeface::Fantasque);
    assert_eq!(result.text_size, TextSize(40));
    assert!(matches!(result.background, Paint::Chosen(_)));
    assert!(matches!(result.text, Paint::Chosen(_)));
    assert_eq!(store.0, None);
  }

  #[test]
  fn invalid_paint_and_size_are_refused_before_writing() {
    let mut store = Snapshot(None);
    let Ok(preference) = ColorRole::Text.preference();
    let invalid = Paint::Chosen(Oklch {
      hue: Hue(f64::NAN),
      ..Oklch::BLACK
    });
    assert_eq!(PaintSchema.encode(&invalid), Err(InvalidPaint::Hue));
    let Ok(()) = preference.choose(invalid).run(&mut store);
    let Ok(()) = SIZE.choose(TextSize(900)).run(&mut store);
    assert_eq!(store.0, None);
    assert_eq!(laws::round_trip(&SIZE.schema, &TextSize::LARGEST), Ok(()));
    assert_eq!(laws::round_trip(&PaintSchema, &Paint::Desktop), Ok(()));
  }
}
