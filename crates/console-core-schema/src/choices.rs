use super::{Effect, Never, Schema, String, ToOwned, first_by_key, unique_by_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Variant<T> {
  pub encoded: &'static str,
  pub value: T,
}

#[derive(Clone, Copy)]
pub struct Choices<T: 'static>(pub &'static [Variant<T>]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unknown {
  Encoding,
  Value,
}

impl<T: Copy + PartialEq> Choices<T> {
  #[doc = "For whitespace-tolerant file readers. Prefer the exact spelling,"]
  #[doc = "then accept a unique match ignoring surrounding whitespace."]
  pub fn decode_trimmed(&self, encoded: &str) -> Result<T, Unknown> {
    match self.read(encoded, &mut ()) {
      Ok(exact) => Ok(exact),
      Err(Unknown::Encoding) => self.trimmed_match(encoded.trim()),
      Err(Unknown::Value) => Err(Unknown::Value),
    }
  }

  fn trimmed_match(&self, text: &str) -> Result<T, Unknown> {
    let Ok(found) = unique_by_key(self.0, text, |item| item.encoded.trim()).run(&mut ());
    found.map(|item| item.value).ok_or(Unknown::Encoding)
  }

  #[doc = "Borrow the schema's exact spelling when writing to a bounded buffer."]
  pub fn spelling(&self, value: &T) -> Result<&'static str, Unknown> {
    let Ok(found) = first_by_key(self.0, value, |item| &item.value).run(&mut ());
    found.map(|item| item.encoded).ok_or(Unknown::Value)
  }
}

impl<T: Copy + PartialEq> Schema for Choices<T> {
  type Value = T;
  type Description = &'static [Variant<T>];
  type Encoded = str;
  type Requirements = ();
  type Error = Unknown;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(self.0)
  }

  fn check(&self, value: &T) -> Result<(), Unknown> {
    self.spelling(value).map(|_| ())
  }

  fn read(&self, encoded: &str, _: &mut ()) -> Result<T, Unknown> {
    let Ok(found) = first_by_key(self.0, encoded, |item| item.encoded).run(&mut ());
    found.map(|item| item.value).ok_or(Unknown::Encoding)
  }

  fn write(&self, value: &T, _: &mut ()) -> Result<String, Unknown> {
    self.spelling(value).map(ToOwned::to_owned)
  }
}

impl<T: Copy + PartialEq> super::Structural for Choices<T> {
  fn shape(&self) -> Result<super::Shape, Never> {
    let choices = self.0.iter().map(|item| item.encoded.to_owned()).collect();
    Ok(super::Shape::Scalar(super::Domain::Choices(choices)))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::Codec;

  #[test]
  fn whitespace_tolerance_is_explicit_and_never_guesses_between_spellings() {
    let choices = Choices(&[
      Variant {
        encoded: "x",
        value: 1,
      },
      Variant {
        encoded: "x\n",
        value: 2,
      },
      Variant {
        encoded: "y\n",
        value: 3,
      },
    ]);
    assert_eq!(choices.decode_trimmed("x"), Ok(1));
    assert_eq!(choices.decode_trimmed("x\n"), Ok(2));
    assert_eq!(choices.decode_trimmed(" x "), Err(Unknown::Encoding));
    assert_eq!(choices.decode_trimmed(" y "), Ok(3));
    assert_eq!(choices.decode(" y "), Err(Unknown::Encoding));
  }
}
