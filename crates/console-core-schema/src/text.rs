//! Preserve a string exactly and apply the same domain rule in both directions.
use super::{Never, Schema, String, ToOwned};

#[derive(Clone, Copy)]
pub struct Text<E>(pub fn(&str) -> Result<(), E>);

impl<E> Text<E> {
  #[doc = "Validate borrowed input without allocating an owned string."]
  pub fn validate_str<'a>(&self, text: &'a str) -> Result<&'a str, E> {
    (self.0)(text)?;
    Ok(text)
  }
}

impl<E> Schema for Text<E> {
  type Value = String;
  type Encoded = str;
  type Description = fn(&str) -> Result<(), E>;
  type Error = E;
  type Requirements = ();

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(self.0)
  }

  fn check(&self, value: &String) -> Result<(), E> {
    self.validate_str(value).map(|_| ())
  }

  fn read(&self, encoded: &str, _: &mut ()) -> Result<String, E> {
    Ok(encoded.to_owned())
  }

  fn write(&self, value: &String, _: &mut ()) -> Result<String, E> {
    Ok(value.clone())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::Codec;

  #[test]
  fn a_borrowed_name_obeys_the_same_rule_as_an_owned_name() {
    #[derive(Debug, PartialEq, Eq)]
    struct Empty;

    let name = Text(|value| match value {
      "" => Err(Empty),
      _ => Ok(()),
    });
    let input = String::from("Café");
    assert_eq!(name.validate_str(&input), Ok("Café"));
    assert_eq!(name.decode(&input).as_deref(), Ok("Café"));
    assert_eq!(name.validate_str(""), Err(Empty));
    assert_eq!(name.decode(""), Err(Empty));
    assert_eq!(name.encode(&String::new()), Err(Empty));
  }
}
