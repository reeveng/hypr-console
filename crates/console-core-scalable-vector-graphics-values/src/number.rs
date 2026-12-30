use crate::{Error, Stream};

#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "the public wrapper stores an SVG scalar while FromStr validates the lexical token"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the wrapped value is the unitless SVG number grammar production"
  )
)]
pub struct Number(pub f64);

impl core::str::FromStr for Number {
  type Err = Error;

  fn from_str(text: &str) -> Result<Self, Self::Err> {
    let mut s = Stream::from(text);
    let n = s.parse_number()?;
    let Ok(()) = s.skip_spaces();
    let Ok(at_end) = s.at_end();

    match at_end {
      crate::End::Pending => {
        let Ok(calc_char_pos) = s.calc_char_pos();
        return Err(Error::UnexpectedData(calc_char_pos));
      }
      crate::End::Reached => {}
    }

    Ok(Self(n))
  }
}

impl Stream<'_> {
  pub fn parse_number(&mut self) -> Result<f64, Error> {
    let Ok(()) = self.skip_spaces();

    let Ok(start) = self.pos();

    let Ok(at_end) = self.at_end();

    match at_end {
      crate::End::Reached => {
        let Ok(calc_char_pos_at) = self.calc_char_pos_at(start);
        return Err(Error::InvalidNumber(calc_char_pos_at));
      }
      crate::End::Pending => {}
    }

    self.parse_number_impl().map_err(|_| {
      let Ok(calc_char_pos_at) = self.calc_char_pos_at(start);

      Error::InvalidNumber(calc_char_pos_at)
    })
  }

  fn parse_number_impl(&mut self) -> Result<f64, Error> {
    let Ok(start) = self.pos();
    self.parse_mantissa()?;
    self.parse_exponent()?;
    let Ok(token) = self.slice_back(start);
    console_core_finite_numbers::parse_f64(token).map_err(|_| Error::InvalidNumber(0))
  }

  fn after_sign(&mut self) -> Result<u8, Error> {
    let first = self.curr_byte()?;

    match first {
      b'+' | b'-' => {
        let Ok(()) = self.advance(1);
        self.curr_byte()
      }
      byte => Ok(byte),
    }
  }

  fn parse_mantissa(&mut self) -> Result<(), Error> {
    let first = self.after_sign()?;

    match first {
      b'0'..=b'9' | b'.' => {}
      _ => return Err(Error::InvalidNumber(0)),
    }

    let Ok(()) = self.skip_digits();
    let Ok(dot) = self.is_curr_byte_eq(b'.');

    match dot {
      crate::IsCurrByteEqAnswer::Yes => {
        let Ok(()) = self.advance(1);
        let Ok(()) = self.skip_digits();
      }
      crate::IsCurrByteEqAnswer::No => {}
    }

    Ok(())
  }

  #[doc = "Leave em and ex units for the length parser. An exponent requires digits after its optional sign."]
  fn parse_exponent(&mut self) -> Result<(), Error> {
    let Ok(tail) = self.slice_tail();

    match tail.as_bytes() {
      [b'e' | b'E', b'm' | b'x', ..] => return Ok(()),
      [b'e' | b'E'] => return Err(Error::UnexpectedEndOfStream),
      [b'e' | b'E', ..] => {}
      _ => return Ok(()),
    }

    self.exponent_digits()
  }

  fn exponent_digits(&mut self) -> Result<(), Error> {
    let Ok(()) = self.advance(1);
    let first = self.after_sign()?;
    first
      .is_ascii_digit()
      .then_some(())
      .ok_or(Error::InvalidNumber(0))?;
    let Ok(()) = self.skip_digits();
    Ok(())
  }

  pub(crate) fn parse_numbers<const N: usize>(&mut self) -> Result<[f64; N], Error> {
    let mut numbers = [0.0; N];

    for slot in &mut numbers {
      let number = self.parse_list_number()?;
      *slot = number;
    }

    Ok(numbers)
  }

  pub fn parse_list_number(&mut self) -> Result<f64, Error> {
    let Ok(at_end) = self.at_end();

    match at_end {
      crate::End::Reached => {
        return Err(Error::UnexpectedEndOfStream);
      }
      crate::End::Pending => {}
    }

    let n = self.parse_number()?;
    let Ok(()) = self.skip_spaces();
    let Ok(()) = self.parse_list_separator();
    Ok(n)
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NumberListParser<'a>(Stream<'a>);

impl<'a> From<&'a str> for NumberListParser<'a> {
  #[inline]
  fn from(v: &'a str) -> Self {
    NumberListParser(Stream::from(v))
  }
}

impl Iterator for NumberListParser<'_> {
  type Item = Result<f64, Error>;

  fn next(&mut self) -> Option<Self::Item> {
    let Ok(at_end) = self.0.at_end();

    match at_end {
      crate::End::Reached => None,
      crate::End::Pending => {
        let v = self.0.parse_list_number();

        match v {
          Err(ref _invalid_number_ends_list) => {
            let Ok(()) = self.0.jump_to_end();
          }
          ::core::result::Result::Ok(_) => {}
        }

        Some(v)
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use crate::Stream;
  use alloc::string::ToString;

  parse_case!(parse_1, Stream::from("0").parse_number(), Ok(0.0));
  parse_case!(parse_2, Stream::from("1").parse_number(), Ok(1.0));
  parse_case!(parse_3, Stream::from("-1").parse_number(), Ok(-1.0));
  parse_case!(parse_4, Stream::from(" -1 ").parse_number(), Ok(-1.0));
  parse_case!(parse_5, Stream::from("  1  ").parse_number(), Ok(1.0));
  parse_case!(parse_6, Stream::from(".4").parse_number(), Ok(0.4));
  parse_case!(parse_7, Stream::from("-.4").parse_number(), Ok(-0.4));
  parse_case!(parse_8, Stream::from("-.4text").parse_number(), Ok(-0.4));
  parse_case!(parse_9, Stream::from("-.01 text").parse_number(), Ok(-0.01));
  parse_case!(parse_10, Stream::from("-.01 4").parse_number(), Ok(-0.01));
  parse_case!(
    parse_11,
    Stream::from(".0000000000008").parse_number(),
    Ok(0.0000000000008)
  );
  parse_case!(
    parse_12,
    Stream::from("1000000000000").parse_number(),
    Ok(1000000000000.0)
  );
  parse_case!(
    parse_13,
    Stream::from("123456.123456").parse_number(),
    Ok(123456.123456)
  );
  parse_case!(parse_14, Stream::from("+10").parse_number(), Ok(10.0));
  parse_case!(parse_15, Stream::from("1e2").parse_number(), Ok(100.0));
  parse_case!(parse_16, Stream::from("1e+2").parse_number(), Ok(100.0));
  parse_case!(parse_17, Stream::from("1E2").parse_number(), Ok(100.0));
  parse_case!(parse_18, Stream::from("1e-2").parse_number(), Ok(0.01));
  parse_case!(parse_19, Stream::from("1ex").parse_number(), Ok(1.0));
  parse_case!(parse_20, Stream::from("1em").parse_number(), Ok(1.0));
  parse_case!(
    parse_21,
    Stream::from("12345678901234567890").parse_number(),
    Ok(12345678901234567000.0)
  );
  parse_case!(parse_22, Stream::from("0.").parse_number(), Ok(0.0));
  parse_case!(parse_23, Stream::from("1.3e-2").parse_number(), Ok(0.013));

  #[test]
  fn overflow_reports_the_first_non_space_character() {
    assert_eq!(
      Stream::from("  1e400").parse_number(),
      Err(crate::Error::InvalidNumber(3))
    );
  }

  parse_case!(
    parse_err_1,
    Stream::from("q")
      .parse_number()
      .map_err(|fault| fault.to_string()),
    Err("invalid number at position 1".to_string())
  );
  parse_case!(
    parse_err_2,
    Stream::from("")
      .parse_number()
      .map_err(|fault| fault.to_string()),
    Err("invalid number at position 1".to_string())
  );
  parse_case!(
    parse_err_3,
    Stream::from("-")
      .parse_number()
      .map_err(|fault| fault.to_string()),
    Err("invalid number at position 1".to_string())
  );
  parse_case!(
    parse_err_4,
    Stream::from("+")
      .parse_number()
      .map_err(|fault| fault.to_string()),
    Err("invalid number at position 1".to_string())
  );
  parse_case!(
    parse_err_5,
    Stream::from("-q")
      .parse_number()
      .map_err(|fault| fault.to_string()),
    Err("invalid number at position 1".to_string())
  );
  parse_case!(
    parse_err_6,
    Stream::from(".")
      .parse_number()
      .map_err(|fault| fault.to_string()),
    Err("invalid number at position 1".to_string())
  );
  parse_case!(
    parse_err_7,
    Stream::from("99999999e99999999")
      .parse_number()
      .map_err(|fault| fault.to_string()),
    Err("invalid number at position 1".to_string())
  );
  parse_case!(
    parse_err_8,
    Stream::from("-99999999e99999999")
      .parse_number()
      .map_err(|fault| fault.to_string()),
    Err("invalid number at position 1".to_string())
  );
}
