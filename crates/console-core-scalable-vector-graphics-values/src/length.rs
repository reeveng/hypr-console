use crate::{Error, Stream};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LengthUnit {
  None,
  Em,
  Ex,
  Px,
  Inches,
  Cm,
  Mm,
  Pt,
  Pc,
  Percent,
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "parsing validates the unit spelling while typed Length stores the numeric value and a LengthUnit"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the public number is measured in the adjacent LengthUnit"
  )
)]
pub struct Length {
  pub number: f64,
  pub unit: LengthUnit,
}

impl Length {
  #[inline]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "the public number is measured in the adjacent LengthUnit"
    )
  )]
  pub fn new(
    number: f64,
    unit: LengthUnit,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self { number, unit })
  }

  #[inline]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "this constructor creates an SVG length in implicit user-space units"
    )
  )]
  pub fn new_number(number: f64) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      number,
      unit: LengthUnit::None,
    })
  }

  #[inline]
  pub fn zero() -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      number: 0.0,
      unit: LengthUnit::None,
    })
  }
}

impl Default for Length {
  #[inline]
  fn default() -> Self {
    let Ok(zero) = Self::zero();

    zero
  }
}

impl core::str::FromStr for Length {
  type Err = Error;

  #[inline]
  fn from_str(text: &str) -> Result<Self, Error> {
    let mut s = Stream::from(text);
    let l = s.parse_length()?;

    let Ok(at_end) = s.at_end();

    match at_end {
      crate::End::Pending => {
        let Ok(calc_char_pos) = s.calc_char_pos();
        return Err(Error::UnexpectedData(calc_char_pos));
      }
      crate::End::Reached => {}
    }

    let Ok(length) = Self::new(l.number, l.unit);

    Ok(length)
  }
}

impl Stream<'_> {
  pub fn parse_length(&mut self) -> Result<Length, Error> {
    let Ok(()) = self.skip_spaces();
    let value = self.parse_number()?;
    let Ok(unit) = self.take_prefix(&[
      (b"%", LengthUnit::Percent),
      (b"em", LengthUnit::Em),
      (b"ex", LengthUnit::Ex),
      (b"px", LengthUnit::Px),
      (b"in", LengthUnit::Inches),
      (b"cm", LengthUnit::Cm),
      (b"mm", LengthUnit::Mm),
      (b"pt", LengthUnit::Pt),
      (b"pc", LengthUnit::Pc),
    ]);
    let measure = match unit {
      Some(unit_2) => unit_2,
      None => LengthUnit::None,
    };
    let Ok(length) = Length::new(value, measure);

    Ok(length)
  }

  pub fn parse_list_length(&mut self) -> Result<Length, Error> {
    let Ok(at_end) = self.at_end();

    match at_end {
      crate::End::Reached => {
        return Err(Error::UnexpectedEndOfStream);
      }
      crate::End::Pending => {}
    }

    let l = self.parse_length()?;
    let Ok(()) = self.skip_spaces();
    let Ok(()) = self.parse_list_separator();
    Ok(l)
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LengthListParser<'a>(Stream<'a>);

impl<'a> From<&'a str> for LengthListParser<'a> {
  #[inline]
  fn from(v: &'a str) -> Self {
    LengthListParser(Stream::from(v))
  }
}

impl Iterator for LengthListParser<'_> {
  type Item = Result<Length, Error>;

  fn next(&mut self) -> Option<Self::Item> {
    let Ok(at_end) = self.0.at_end();

    match at_end {
      crate::End::Reached => None,
      crate::End::Pending => {
        let v = self.0.parse_list_length();

        match v {
          ::core::result::Result::Err(ref _invalid_length_ends_list) => {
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
  use super::*;
  use alloc::string::ToString;
  use core::str::FromStr;

  parse_case!(
    parse_1,
    Length::from_str("1"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::None
    })
  );
  parse_case!(
    parse_2,
    Length::from_str("1em"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::Em
    })
  );
  parse_case!(
    parse_3,
    Length::from_str("1ex"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::Ex
    })
  );
  parse_case!(
    parse_4,
    Length::from_str("1px"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::Px
    })
  );
  parse_case!(
    parse_5,
    Length::from_str("1in"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::Inches
    })
  );
  parse_case!(
    parse_6,
    Length::from_str("1cm"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::Cm
    })
  );
  parse_case!(
    parse_7,
    Length::from_str("1mm"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::Mm
    })
  );
  parse_case!(
    parse_8,
    Length::from_str("1pt"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::Pt
    })
  );
  parse_case!(
    parse_9,
    Length::from_str("1pc"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::Pc
    })
  );
  parse_case!(
    parse_10,
    Length::from_str("1%"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::Percent
    })
  );
  parse_case!(
    parse_11,
    Length::from_str("1e0"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::None
    })
  );
  parse_case!(
    parse_12,
    Length::from_str("1.0e0"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::None
    })
  );
  parse_case!(
    parse_13,
    Length::from_str("1.0e0em"),
    Ok(Length {
      number: 1.0,
      unit: LengthUnit::Em
    })
  );

  #[test]
  fn parse_14() {
    let mut s = Stream::from("1,");
    assert_eq!(
      s.parse_length(),
      Ok(Length {
        number: 1.0,
        unit: LengthUnit::None
      })
    );
  }

  #[test]
  fn parse_15() {
    let mut s = Stream::from("1 ,");
    assert_eq!(
      s.parse_length(),
      Ok(Length {
        number: 1.0,
        unit: LengthUnit::None
      })
    );
  }

  #[test]
  fn parse_16() {
    let mut s = Stream::from("1 1");
    assert_eq!(
      s.parse_length(),
      Ok(Length {
        number: 1.0,
        unit: LengthUnit::None
      })
    );
  }

  #[test]
  fn err_1() {
    let mut s = Stream::from("1q");
    assert_eq!(
      s.parse_length(),
      Ok(Length {
        number: 1.0,
        unit: LengthUnit::None
      })
    );
    assert_eq!(
      s.parse_length().map_err(|fault| fault.to_string()),
      Err("invalid number at position 2".to_string())
    );
  }

  #[test]
  fn err_2() {
    assert_eq!(
      Length::from_str("1mmx").map_err(|fault| fault.to_string()),
      Err("unexpected data at position 4".to_string())
    );
  }
}
