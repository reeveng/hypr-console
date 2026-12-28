use core::str::FromStr;

use crate::{Color, Error, Stream};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaintFallback {
  None,

  CurrentColor,

  Color(Color),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Paint<'a> {
  None,

  Inherit,

  CurrentColor,

  Color(Color),

  FuncIRI(&'a str, Option<PaintFallback>),

  ContextFill,

  ContextStroke,
}

impl<'a> Paint<'a> {
  #[expect(
    clippy::should_implement_trait,
    reason = "the value parsed borrows from the text it was parsed from, which FromStr has no lifetime to say"
  )]
  pub fn from_str(text: &'a str) -> Result<Self, Error> {
    let value = text.trim();

    match value {
      "none" => Ok(Paint::None),
      "inherit" => Ok(Paint::Inherit),
      "currentColor" => Ok(Paint::CurrentColor),
      "context-fill" => Ok(Paint::ContextFill),
      "context-stroke" => Ok(Paint::ContextStroke),
      _ => {
        let mut stream = Stream::from(value);
        let Ok(prefix) = stream.starts_with(b"url(");

        match prefix {
          crate::PrefixMatch::Matches => reference(&mut stream),
          crate::PrefixMatch::Different => Color::from_str(value)
            .map(Paint::Color)
            .map_err(|_invalid_color| Error::InvalidValue),
        }
      }
    }
  }
}

fn reference<'a>(stream: &mut Stream<'a>) -> Result<Paint<'a>, Error> {
  let link = stream
    .parse_func_iri()
    .map_err(|_invalid_reference| Error::InvalidValue)?;
  let Ok(()) = stream.skip_spaces();
  let Ok(fallback) = stream.slice_tail();
  let alternative = reference_alternative(fallback)?;

  Ok(Paint::FuncIRI(link, alternative))
}

fn reference_alternative(fallback: &str) -> Result<Option<PaintFallback>, Error> {
  Ok(match fallback {
    "" => None,
    "none" => Some(PaintFallback::None),
    "currentColor" => Some(PaintFallback::CurrentColor),
    _ => {
      let color = Color::from_str(fallback)?;

      Some(PaintFallback::Color(color))
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::string::ToString;

  parse_case!(parse_1, Paint::from_str("none"), Ok(Paint::None));
  parse_case!(parse_2, Paint::from_str("  none   "), Ok(Paint::None));
  parse_case!(parse_3, Paint::from_str(" inherit "), Ok(Paint::Inherit));
  parse_case!(
    parse_4,
    Paint::from_str(" currentColor "),
    Ok(Paint::CurrentColor)
  );
  parse_case!(
    parse_5,
    Paint::from_str(" red "),
    Ok(Paint::Color(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    }))
  );
  parse_case!(
    parse_6,
    Paint::from_str(" url(#qwe) "),
    Ok(Paint::FuncIRI("qwe", None))
  );
  parse_case!(
    parse_7,
    Paint::from_str(" url(#qwe) none "),
    Ok(Paint::FuncIRI("qwe", Some(PaintFallback::None)))
  );
  parse_case!(
    parse_8,
    Paint::from_str(" url(#qwe) currentColor "),
    Ok(Paint::FuncIRI("qwe", Some(PaintFallback::CurrentColor)))
  );
  parse_case!(
    parse_9,
    Paint::from_str(" url(#qwe) red "),
    Ok(Paint::FuncIRI(
      "qwe",
      Some(PaintFallback::Color(Color {
        red: 255,
        green: 0,
        blue: 0,
        alpha: 255
      }))
    ))
  );

  parse_case!(
    parse_err_1,
    Paint::from_str("qwe").map_err(|fault| fault.to_string()),
    Err("invalid value".to_string())
  );
  parse_case!(
    parse_err_2,
    Paint::from_str("red icc-color(acmecmyk, 0.11, 0.48, 0.83, 0.00)")
      .map_err(|fault| fault.to_string()),
    Err("invalid value".to_string())
  );
}
