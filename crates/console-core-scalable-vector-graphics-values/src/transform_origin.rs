use crate::directional_position::DirectionalPosition;
use crate::stream::Stream;
use crate::{Length, LengthUnit};
use console_core_computer_concepts::Equality;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Position {
  Length(Length),
  DirectionalPosition(DirectionalPosition),
}

impl Position {
  fn is_vertical(
    &self,
  ) -> core::result::Result<crate::IsVerticalAnswer, console_core_never::Never> {
    let decided = {
      match self {
        Self::Length(_) => true,
        Self::DirectionalPosition(dp) => {
          let Ok(is_vertical) = dp.is_vertical();

          matches!(is_vertical, crate::IsVerticalAnswer::Yes)
        }
      }
    };

    Ok(crate::IsVerticalAnswer::from(decided))
  }

  fn is_horizontal(
    &self,
  ) -> core::result::Result<crate::IsHorizontalAnswer, console_core_never::Never> {
    let decided = {
      match self {
        Self::Length(_) => true,
        Self::DirectionalPosition(dp) => {
          let Ok(is_horizontal) = dp.is_horizontal();

          matches!(is_horizontal, crate::IsHorizontalAnswer::Yes)
        }
      }
    };

    Ok(crate::IsHorizontalAnswer::from(decided))
  }
}

impl From<Position> for Length {
  fn from(value: Position) -> Self {
    match value {
      Position::Length(l) => l,
      Position::DirectionalPosition(dp) => <crate::length::Length as ::core::convert::From<
        crate::directional_position::DirectionalPosition,
      >>::from(dp),
    }
  }
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "the public axes are typed lengths and parsing can refuse malformed origin syntax"
  )
)]
pub struct TransformOrigin {
  pub x_offset: Length,

  pub y_offset: Length,

  pub z_offset: Length,
}

impl TransformOrigin {
  #[inline]
  pub fn new(
    x_offset: Length,
    y_offset: Length,
    z_offset: Length,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      x_offset,
      y_offset,
      z_offset,
    })
  }
}

#[derive(Clone, Copy, Debug)]
pub enum TransformOriginError {
  MissingParameters,

  InvalidParameters,

  ZIndexIsPercentage,
}

impl core::fmt::Display for TransformOriginError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match *self {
      Self::MissingParameters => {
        write!(f, "transform origin doesn't have enough parameters")
      }
      Self::InvalidParameters => {
        write!(f, "transform origin has invalid parameters")
      }
      Self::ZIndexIsPercentage => {
        write!(f, "z-index cannot be a percentage")
      }
    }
  }
}

impl core::error::Error for TransformOriginError {
  fn description(&self) -> &str {
    "a transform origin parsing error"
  }
}

impl core::str::FromStr for TransformOrigin {
  type Err = TransformOriginError;

  fn from_str(text: &str) -> Result<Self, TransformOriginError> {
    let mut stream = Stream::from(text);
    let Ok(initial) = stream.at_end();

    match initial {
      crate::End::Reached => return Err(TransformOriginError::MissingParameters),
      crate::End::Pending => {}
    }

    let first = parse_part(&mut stream)?;
    let Ok(next) = stream.at_end();

    match next {
      crate::End::Reached => single(first),
      crate::End::Pending => {
        let Ok(()) = stream.skip_spaces();
        let Ok(()) = stream.parse_list_separator();
        Self::from_pending(&mut stream, first)
      }
    }
  }
}

impl TransformOrigin {
  fn from_pending(
    stream: &mut Stream<'_>,
    first: Position,
  ) -> Result<Self, TransformOriginError> {
    let second = parse_part(stream)?;
    let Ok(tail) = stream.at_end();
    let depth = match tail {
      crate::End::Reached => None,
      crate::End::Pending => {
        let Ok(()) = stream.skip_spaces();
        let Ok(()) = stream.parse_list_separator();
        let length = stream
          .parse_length()
          .map_err(|_invalid_depth| TransformOriginError::InvalidParameters)?;

        Some(length)
      }
    };
    let Ok(()) = stream.skip_spaces();
    stream
      .require_end()
      .map_err(|_trailing_data| TransformOriginError::InvalidParameters)?;

    pair(first, second, depth)
  }
}

fn parse_part(stream: &mut Stream<'_>) -> Result<Position, TransformOriginError> {
  match stream.parse_directional_position() {
    Ok(direction) => Ok(Position::DirectionalPosition(direction)),
    Err(_no_direction_at_this_position) => stream
      .parse_length()
      .map(Position::Length)
      .map_err(|_not_a_position| TransformOriginError::InvalidParameters),
  }
}

fn single(only: Position) -> Result<TransformOrigin, TransformOriginError> {
  let Ok(horizontal) = only.is_horizontal();
  let middle = Length::from(DirectionalPosition::Center);
  let length = Length::from(only);
  let (x, y) = match horizontal {
    crate::IsHorizontalAnswer::Yes => (length, middle),
    crate::IsHorizontalAnswer::No => (middle, length),
  };
  let Ok(depth) = Length::new(0.0, LengthUnit::Px);
  let Ok(origin) = TransformOrigin::new(x, y, depth);

  Ok(origin)
}

fn pair(
  first: Position,
  second: Position,
  depth: Option<Length>,
) -> Result<TransformOrigin, TransformOriginError> {
  let z = pair_depth(depth)?;
  let Ok(horizontal) = first.is_horizontal();
  let Ok(vertical) = second.is_vertical();
  let (x, y) = match (first, second, horizontal, vertical) {
    (
      Position::Length(_) | Position::DirectionalPosition(DirectionalPosition::Center),
      Position::Length(_) | Position::DirectionalPosition(DirectionalPosition::Center),
      _,
      _,
    )
    | (_, _, crate::IsHorizontalAnswer::Yes, crate::IsVerticalAnswer::Yes) => (first, second),
    _ => {
      let Ok(first_vertical) = first.is_vertical();
      let Ok(second_horizontal) = second.is_horizontal();

      match (first_vertical, second_horizontal) {
        (crate::IsVerticalAnswer::Yes, crate::IsHorizontalAnswer::Yes) => (second, first),
        (crate::IsVerticalAnswer::No, _) | (_, crate::IsHorizontalAnswer::No) => {
          return Err(TransformOriginError::InvalidParameters);
        }
      }
    }
  };
  let Ok(origin) = TransformOrigin::new(Length::from(x), Length::from(y), z);

  Ok(origin)
}

fn pair_depth(depth: Option<Length>) -> Result<Length, TransformOriginError> {
  Ok(match depth {
    Some(depth_2) => match Equality::from(depth_2.unit == LengthUnit::Percent) {
      Equality::Equal => return Err(TransformOriginError::ZIndexIsPercentage),
      Equality::Unequal => depth_2,
    },
    None => {
      let Ok(default) = Length::new(0.0, LengthUnit::Px);

      default
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::string::ToString;
  use core::str::FromStr;

  #[test]
  fn malformed_first_components_return_a_typed_error() {
    for text in ["not-an-origin", " ", "#"] {
      assert!(matches!(
        TransformOrigin::from_str(text),
        Err(TransformOriginError::InvalidParameters)
      ));
    }
  }

  parse_case!(
    parse_1,
    TransformOrigin::from_str("center").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_2,
    TransformOrigin::from_str("left").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 0.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_3,
    TransformOrigin::from_str("right").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 100.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_4,
    TransformOrigin::from_str("top").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 0.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_5,
    TransformOrigin::from_str("bottom").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 100.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_6,
    TransformOrigin::from_str("30px").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 30.0,
        unit: LengthUnit::Px
      },
      y_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );

  parse_case!(
    parse_7,
    TransformOrigin::from_str("center left").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 0.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_8,
    TransformOrigin::from_str("left center").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 0.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_9,
    TransformOrigin::from_str("center bottom").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 100.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_10,
    TransformOrigin::from_str("bottom center").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 100.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_11,
    TransformOrigin::from_str("30%, center").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 30.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_12,
    TransformOrigin::from_str(" center, 30%").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 30.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );
  parse_case!(
    parse_13,
    TransformOrigin::from_str("left top").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 0.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 0.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 0.0,
        unit: LengthUnit::Px
      }
    })
  );

  parse_case!(
    parse_14,
    TransformOrigin::from_str("center right 3px").map_err(|fault| fault.to_string()),
    Ok(TransformOrigin {
      x_offset: Length {
        number: 100.0,
        unit: LengthUnit::Percent
      },
      y_offset: Length {
        number: 50.0,
        unit: LengthUnit::Percent
      },
      z_offset: Length {
        number: 3.0,
        unit: LengthUnit::Px
      }
    })
  );

  parse_case!(
    parse_err_1,
    TransformOrigin::from_str("").map_err(|fault| fault.to_string()),
    Err("transform origin doesn't have enough parameters".to_string())
  );
  parse_case!(
    parse_err_2,
    TransformOrigin::from_str("some").map_err(|fault| fault.to_string()),
    Err("transform origin has invalid parameters".to_string())
  );
  parse_case!(
    parse_err_3,
    TransformOrigin::from_str("center some").map_err(|fault| fault.to_string()),
    Err("transform origin has invalid parameters".to_string())
  );
  parse_case!(
    parse_err_4,
    TransformOrigin::from_str("left right").map_err(|fault| fault.to_string()),
    Err("transform origin has invalid parameters".to_string())
  );
  parse_case!(
    parse_err_5,
    TransformOrigin::from_str("left top 3%").map_err(|fault| fault.to_string()),
    Err("z-index cannot be a percentage".to_string())
  );
}
