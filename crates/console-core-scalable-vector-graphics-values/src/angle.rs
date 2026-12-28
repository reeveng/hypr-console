use crate::{Error, Stream};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AngleUnit {
  Degrees,
  Gradians,
  Radians,
  Turns,
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "Angle stores a value and its unit, and parsing can refuse text while programmatic values use the same public representation"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the public number is measured in the adjacent AngleUnit"
  )
)]
pub struct Angle {
  pub number: f64,
  pub unit: AngleUnit,
}

impl Angle {
  #[inline]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "the public number is measured in the adjacent AngleUnit"
    )
  )]
  pub fn new(
    number: f64,
    unit: AngleUnit,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self { number, unit })
  }

  #[inline]
  pub fn to_degrees(&self) -> core::result::Result<f64, console_core_never::Never> {
    Ok(match self.unit {
      AngleUnit::Degrees => self.number,
      AngleUnit::Gradians => self.number * 180.0 / 200.0,
      AngleUnit::Radians => self.number.to_degrees(),
      AngleUnit::Turns => self.number * 360.0,
    })
  }
}

impl core::str::FromStr for Angle {
  type Err = Error;

  #[inline]
  fn from_str(text: &str) -> Result<Self, Error> {
    let mut s = Stream::from(text);
    let l = s.parse_angle()?;

    let Ok(at_end) = s.at_end();

    match at_end {
      crate::End::Pending => {
        let Ok(calc_char_pos) = s.calc_char_pos();
        return Err(Error::UnexpectedData(calc_char_pos));
      }
      crate::End::Reached => {}
    }

    let Ok(angle) = Self::new(l.number, l.unit);

    Ok(angle)
  }
}

impl Stream<'_> {
  pub(crate) fn take_angle_unit(
    &mut self,
  ) -> Result<Option<AngleUnit>, console_core_never::Never> {
    self.take_prefix(&[
      (b"deg", AngleUnit::Degrees),
      (b"grad", AngleUnit::Gradians),
      (b"rad", AngleUnit::Radians),
      (b"turn", AngleUnit::Turns),
    ])
  }

  pub fn parse_angle(&mut self) -> Result<Angle, Error> {
    let Ok(()) = self.skip_spaces();
    let value = self.parse_number()?;
    let Ok(unit) = self.take_angle_unit();
    let measure = match unit {
      Some(unit_2) => unit_2,
      None => AngleUnit::Degrees,
    };
    let Ok(angle) = Angle::new(value, measure);

    Ok(angle)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::string::ToString;
  use core::str::FromStr;

  parse_case!(
    parse_1,
    Angle::from_str("1"),
    Ok(Angle {
      number: 1.0,
      unit: AngleUnit::Degrees
    })
  );
  parse_case!(
    parse_2,
    Angle::from_str("1deg"),
    Ok(Angle {
      number: 1.0,
      unit: AngleUnit::Degrees
    })
  );
  parse_case!(
    parse_3,
    Angle::from_str("1grad"),
    Ok(Angle {
      number: 1.0,
      unit: AngleUnit::Gradians
    })
  );
  parse_case!(
    parse_4,
    Angle::from_str("1rad"),
    Ok(Angle {
      number: 1.0,
      unit: AngleUnit::Radians
    })
  );
  parse_case!(
    parse_5,
    Angle::from_str("1turn"),
    Ok(Angle {
      number: 1.0,
      unit: AngleUnit::Turns
    })
  );

  #[test]
  fn err_1() {
    let mut s = Stream::from("1q");
    assert_eq!(
      s.parse_angle(),
      Ok(Angle {
        number: 1.0,
        unit: AngleUnit::Degrees
      })
    );
    assert_eq!(
      s.parse_angle().map_err(|fault| fault.to_string()),
      Err("invalid number at position 2".to_string())
    );
  }

  #[test]
  fn err_2() {
    assert_eq!(
      Angle::from_str("1degq").map_err(|fault| fault.to_string()),
      Err("unexpected data at position 5".to_string())
    );
  }
}
