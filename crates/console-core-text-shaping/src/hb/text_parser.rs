use super::{Tag, common::TagExt};
use crate::explicit_answers::{CursorEnd, PatternMatch};
use console_core_never::Never;

pub struct TextParser<'a> {
  remaining: &'a str,
}

impl<'a> TextParser<'a> {
  #[must_use]
  pub fn new(text: &'a str) -> Result<Self, Never> {
    Ok(Self { remaining: text })
  }

  #[must_use]
  pub fn at_end(&self) -> Result<CursorEnd, Never> {
    Ok(CursorEnd::from(self.remaining.is_empty()))
  }

  #[must_use]
  pub fn curr_byte(&self) -> Result<Option<u8>, Never> {
    Ok(self.remaining.as_bytes().first().copied())
  }

  pub fn advance(&mut self, count: u32) -> Result<(), Never> {
    let Ok(bytes) = console_core_number_conversion::index(count);

    match self.remaining.get(bytes..) {
      Some(rest) => self.remaining = rest,
      None => {}
    }

    Ok(())
  }

  pub fn consume_byte(&mut self, expected: u8) -> Result<Option<()>, Never> {
    let Ok(current) = self.curr_byte();

    match PatternMatch::from(current == Some(expected)) {
      PatternMatch::Matched => {
        let Ok(()) = self.advance(1);
        Ok(Some(()))
      }
      PatternMatch::Mismatched => Ok(None),
    }
  }

  pub fn skip_spaces(&mut self) -> Result<(), Never> {
    self.remaining = self
      .remaining
      .trim_start_matches(|c: char| c.is_ascii_whitespace());
    Ok(())
  }

  pub fn consume_quote(&mut self) -> Result<Option<u8>, Never> {
    let Ok(current) = self.curr_byte();

    match current {
      Some(quote @ (b'\'' | b'"')) => {
        let Ok(()) = self.advance(1);
        Ok(Some(quote))
      }
      Some(_) | None => Ok(None),
    }
  }

  fn consume_while(&mut self, accept: impl Fn(char) -> bool) -> Result<&'a str, Never> {
    let original = self.remaining;
    self.remaining = original.trim_start_matches(accept);

    Ok(match original.strip_suffix(self.remaining) {
      Some(token) => token,
      None => "",
    })
  }

  pub fn consume_tag(&mut self) -> Result<Option<Tag>, Never> {
    let Ok(tag) = self.consume_while(|c| matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | '_'));

    Ok(match tag.len() {
      0..=4 => Some(Tag::from_bytes_lossy(tag.as_bytes())),
      _ => None,
    })
  }

  fn signed_digits(&mut self) -> Result<&'a str, Never> {
    let original = self.remaining;
    let Ok(current) = self.curr_byte();

    match current {
      Some(b'+' | b'-') => {
        let Ok(()) = self.advance(1);
      }
      Some(_) | None => {}
    }

    self.remaining = self
      .remaining
      .trim_start_matches(|c: char| c.is_ascii_digit());
    Ok(original)
  }

  pub fn consume_i32(&mut self) -> Result<Option<i32>, Never> {
    let Ok(original) = self.signed_digits();

    Ok(match original.strip_suffix(self.remaining) {
      Some(token) => match token.parse() {
        Ok(integer) => Some(integer),
        Err(_invalid_integer) => None,
      },
      None => None,
    })
  }

  pub fn consume_f32(&mut self) -> Result<Option<f32>, Never> {
    let Ok(original) = self.signed_digits();

    match self.remaining.strip_prefix('.') {
      Some(fraction) => {
        self.remaining = fraction.trim_start_matches(|c: char| c.is_ascii_digit())
      }
      None => {}
    }

    self.consume_f32_with_original(original)
  }

  fn consume_f32_with_original(&mut self, original: &str) -> Result<Option<f32>, Never> {
    Ok(match original.strip_suffix(self.remaining) {
      Some(token) => match token.parse() {
        Ok(decimal) => Some(decimal),
        Err(_invalid_decimal) => None,
      },
      None => None,
    })
  }

  pub fn consume_switch(&mut self) -> Result<Option<i32>, Never> {
    let Ok(()) = self.skip_spaces();
    let Ok(word) = self.consume_while(|c| c.is_ascii_alphabetic());

    Ok(match word.as_bytes() {
      [b'o' | b'O', b'n' | b'N'] => Some(1),
      [b'o' | b'O', b'f' | b'F', b'f' | b'F'] => Some(0),
      _ => None,
    })
  }
}
