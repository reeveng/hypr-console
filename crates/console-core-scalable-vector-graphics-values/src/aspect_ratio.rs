use console_core_never::Never;

use crate::{Error, PrefixMatch, Stream};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
  None,
  XMinYMin,
  XMidYMin,
  XMaxYMin,
  XMinYMid,
  XMidYMid,
  XMaxYMid,
  XMinYMax,
  XMidYMax,
  XMaxYMax,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Defer {
  Specified,
  Omitted,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AspectFit {
  Meet,
  Slice,
}

impl From<bool> for AspectFit {
  fn from(slice: bool) -> Self {
    match slice {
      true => Self::Slice,
      false => Self::Meet,
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "default and named alignments are valid typed values, and FromStr refuses malformed SVG text"
  )
)]
pub struct AspectRatio {
  pub defer: Defer,

  pub align: Align,

  pub slice: bool,
}

impl AspectRatio {
  pub fn fit(self) -> Result<AspectFit, Never> {
    Ok(AspectFit::from(self.slice))
  }
}

impl core::str::FromStr for AspectRatio {
  type Err = Error;

  fn from_str(text: &str) -> Result<Self, Error> {
    let mut stream = Stream::from(text);
    let Ok(()) = stream.skip_spaces();
    let defer = Defer::parse(&mut stream)?;
    let align = Align::parse(&mut stream)?;
    let Ok(()) = stream.skip_spaces();
    let fit = AspectFit::parse(&mut stream)?;

    Ok(Self {
      defer,
      align,
      slice: fit == AspectFit::Slice,
    })
  }
}

impl Defer {
  fn parse(stream: &mut Stream<'_>) -> Result<Self, Error> {
    let Ok(prefix) = stream.starts_with(b"defer");

    match prefix {
      PrefixMatch::Different => Ok(Self::Omitted),
      PrefixMatch::Matches => {
        let Ok(()) = stream.advance(5);
        stream.consume_byte(b' ')?;
        let Ok(()) = stream.skip_spaces();
        Ok(Self::Specified)
      }
    }
  }
}

impl Align {
  fn parse(stream: &mut Stream<'_>) -> Result<Self, Error> {
    const ALIGNMENTS: [(&str, Align); 10] = [
      ("none", Align::None),
      ("xMinYMin", Align::XMinYMin),
      ("xMidYMin", Align::XMidYMin),
      ("xMaxYMin", Align::XMaxYMin),
      ("xMinYMid", Align::XMinYMid),
      ("xMidYMid", Align::XMidYMid),
      ("xMaxYMid", Align::XMaxYMid),
      ("xMinYMax", Align::XMinYMax),
      ("xMidYMax", Align::XMidYMax),
      ("xMaxYMax", Align::XMaxYMax),
    ];
    let Ok(start) = stream.pos();
    let Ok(name) = stream.consume_ascii_ident();
    ALIGNMENTS
      .into_iter()
      .find(|(key, _)| *key == name)
      .map(|(_, align)| align)
      .ok_or_else(|| {
        let Ok(position) = stream.calc_char_pos_at(start);
        Error::UnexpectedData(position)
      })
  }
}

impl AspectFit {
  fn parse(stream: &mut Stream<'_>) -> Result<Self, Error> {
    let Ok(start) = stream.pos();
    let Ok(name) = stream.consume_ascii_ident();

    match name {
      "meet" | "" => Ok(Self::Meet),
      "slice" => Ok(Self::Slice),
      _ => {
        let Ok(position) = stream.calc_char_pos_at(start);
        Err(Error::UnexpectedData(position))
      }
    }
  }
}

impl Default for AspectRatio {
  #[inline]
  fn default() -> Self {
    Self {
      defer: Defer::Omitted,
      align: Align::XMidYMid,
      slice: false,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use core::str::FromStr;

  parse_case!(
    parse_1,
    AspectRatio::from_str("none"),
    Ok(AspectRatio {
      defer: Defer::Omitted,
      align: Align::None,
      slice: false,
    })
  );

  parse_case!(
    parse_2,
    AspectRatio::from_str("defer none"),
    Ok(AspectRatio {
      defer: Defer::Specified,
      align: Align::None,
      slice: false,
    })
  );

  parse_case!(
    parse_3,
    AspectRatio::from_str("xMinYMid"),
    Ok(AspectRatio {
      defer: Defer::Omitted,
      align: Align::XMinYMid,
      slice: false,
    })
  );

  parse_case!(
    parse_4,
    AspectRatio::from_str("xMinYMid slice"),
    Ok(AspectRatio {
      defer: Defer::Omitted,
      align: Align::XMinYMid,
      slice: true,
    })
  );

  parse_case!(
    parse_5,
    AspectRatio::from_str("xMinYMid meet"),
    Ok(AspectRatio {
      defer: Defer::Omitted,
      align: Align::XMinYMid,
      slice: false,
    })
  );
}
