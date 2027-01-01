//! Descriptions shared by scalar editors, sparse records and external tools.
//! Arbitraries consume caller-supplied words. They never enumerate a product
//! of the fields and never consult a system random number generator.

use super::{Codec, Effect, Never, traversal};
use alloc::{
  string::{String, ToString},
  vec::Vec,
};
use console_core_state_machine::{EffectDependencies, Service};

pub enum Domain {
  Integer { min: i32, max: i32 },
  Choices(Vec<String>),
}

pub struct Property {
  pub key: &'static str,
  pub title: &'static str,
  pub domain: Domain,
}

pub type Entries = Vec<(&'static str, String)>;

pub enum Shape {
  Scalar(Domain),
  #[doc = "Optional known fields. Other keys are preserved as strings."]
  Record {
    properties: Vec<Property>,
    encode: fn(Entries) -> Result<String, Never>,
  },
}

#[derive(Debug, PartialEq, Eq)]
pub enum InvalidShape {
  EmptyDomain,
  ReversedBounds,
  DuplicateKey(&'static str),
  DuplicateChoice,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DrawError {
  Exhausted(Option<&'static str>),
  Invalid(InvalidShape),
  OutOfRange,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Generation<E> {
  Draw(traversal::Failure<DrawError>),
  Decode(E),
}

#[doc = "Derive tools from a schema whose external view is a scalar or sparse"]
#[doc = "record. The schema owns the conversion from field samples to its wire format."]
pub trait Structural: Codec<Encoded = str> {
  fn shape(&self) -> Result<Shape, Never>;

  fn pretty(&self, value: &Self::Value) -> Result<String, Self::Error> {
    self.encode(value)
  }

  #[must_use = "provide one draw per field"]
  fn arbitrary<I: Iterator<Item = u32>>(
    &self,
  ) -> impl Effect<Self::Value, Generation<Self::Error>, I> {
    move |words: &mut I| {
      let Ok(shape) = self.shape();
      let encoded = shape.sample().run(words).map_err(Generation::Draw)?;
      self.decode(&encoded).map_err(Generation::Decode)
    }
  }
}

impl Domain {
  pub(super) fn validate(&self) -> Result<(), InvalidShape> {
    match self {
      Self::Integer { min, max } => (min <= max)
        .then_some(())
        .ok_or(InvalidShape::ReversedBounds),
      Self::Choices(choices) => {
        let mut distinct = alloc::collections::BTreeSet::new();
        choices.first().ok_or(InvalidShape::EmptyDomain)?;

        for value in choices {
          distinct
            .insert(value)
            .then_some(())
            .ok_or(InvalidShape::DuplicateChoice)?;
        }

        Ok(())
      }
    }
  }

  fn select(&self, word: u32) -> Result<String, DrawError> {
    match self {
      Self::Choices(values) => choose(values, word),
      Self::Integer { min, max } => {
        let value = bounded_integer(*min..=*max, word)?;
        Ok(value.to_string())
      }
    }
  }
}

#[derive(Clone, Copy)]
struct Draw<'a>(&'a Property);

impl EffectDependencies for Draw<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

impl Shape {
  pub(super) fn validate(&self) -> Result<(), InvalidShape> {
    match self {
      Self::Scalar(domain) => domain.validate(),
      Self::Record { properties, .. } => {
        let mut keys = alloc::collections::BTreeSet::new();

        for property in properties {
          keys
            .insert(property.key)
            .then_some(())
            .ok_or(InvalidShape::DuplicateKey(property.key))?;
          property.domain.validate()?;
        }

        Ok(())
      }
    }
  }

  #[must_use = "provide a source of words"]
  fn sample<I: Iterator<Item = u32>>(
    &self,
  ) -> impl Effect<String, traversal::Failure<DrawError>, I> {
    move |words: &mut I| {
      self
        .validate()
        .map_err(|error| traversal::Failure::Operation(DrawError::Invalid(error)))?;

      match self {
        Self::Scalar(domain) => {
          let word = words
            .next()
            .ok_or(traversal::Failure::Operation(DrawError::Exhausted(None)))?;
          domain.select(word).map_err(traversal::Failure::Operation)
        }
        Self::Record { properties, encode } => {
          let entries = draw_fields(properties).run(words)?;
          let Ok(text) = encode(entries);
          Ok(text)
        }
      }
    }
  }
}

fn bounded_integer(bounds: core::ops::RangeInclusive<i32>, word: u32) -> Result<i32, DrawError> {
  let (min, max) = bounds.into_inner();
  (min <= max)
    .then_some(())
    .ok_or(DrawError::Invalid(InvalidShape::ReversedBounds))?;
  let low = i64::from(min);
  let width = i64::from(max)
    .checked_sub(low)
    .and_then(|n| n.checked_add(1))
    .ok_or(DrawError::OutOfRange)?;
  let offset = i64::from(word)
    .checked_rem(width)
    .ok_or(DrawError::OutOfRange)?;
  let value = low.checked_add(offset).ok_or(DrawError::OutOfRange)?;
  i32::try_from(value).map_err(|_| DrawError::OutOfRange)
}

fn choose(values: &[String], word: u32) -> Result<String, DrawError> {
  let width = u64::try_from(values.len()).map_err(|_| DrawError::OutOfRange)?;
  let offset = u64::from(word)
    .checked_rem(width)
    .ok_or(DrawError::OutOfRange)?;
  let index =
    console_core_number_conversion::checked_index(offset).map_err(|_| DrawError::OutOfRange)?;
  values.get(index).cloned().ok_or(DrawError::OutOfRange)
}

#[must_use = "run the field requests in declaration order"]
fn draw_fields<I: Iterator<Item = u32>>(
  properties: &[Property],
) -> impl Effect<Entries, traversal::Failure<DrawError>, I> {
  move |source: &mut I| {
    let requests: Vec<_> = properties.iter().map(Draw).collect();
    traversal::collect(&requests, |Draw(property)| {
      move |words: &mut I| {
        let word = words
          .next()
          .ok_or(DrawError::Exhausted(Some(property.key)))?;
        let value = property.domain.select(word)?;
        Ok((property.key, value))
      }
    })
    .run(source)
  }
}

#[cfg(kani)]
mod proofs {
  use super::*;

  #[kani::proof]
  fn arbitrary_words_cover_the_full_integer_range_without_overflow() {
    let word: u32 = kani::any();
    let value = bounded_integer(i32::MIN..=i32::MAX, word);
    let expected = i64::from(i32::MIN).checked_add(i64::from(word));
    assert_eq!(value.map(i64::from).ok(), expected);
  }
}
