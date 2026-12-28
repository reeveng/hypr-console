use console_core_geometry::AffineTransform;
use console_core_geometry::Point;
use console_core_geometry::Size;
use core::f64;

use crate::{Error, Stream};
use console_core_never::Never;

#[cfg(not(feature = "std"))]
use kurbo::common::FloatFuncs;

#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "the public coefficient layout represents an arbitrary affine matrix and FromStr rejects malformed transform syntax"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the public affine matrix has unitless linear coefficients and user-space translations in e and f"
  )
)]
pub struct Transform {
  pub a: f64,
  pub b: f64,
  pub c: f64,
  pub d: f64,
  pub e: f64,
  pub f: f64,
}

impl Transform {
  #[inline]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "the public affine matrix has unitless linear coefficients and user-space translations in e and f"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "the established public constructor follows the argument order of the SVG grammar"
    )
  )]
  pub fn new(
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self { a, b, c, d, e, f })
  }
}

impl Default for Transform {
  #[inline]
  fn default() -> Self {
    let Ok(transform) = Self::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);

    transform
  }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TransformListToken {
  Matrix {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
  },
  Translate {
    tx: f64,
    ty: f64,
  },
  Scale {
    sx: f64,
    sy: f64,
  },
  Rotate {
    angle: f64,
  },
  SkewX {
    angle: f64,
  },
  SkewY {
    angle: f64,
  },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TransformListParser<'a> {
  stream: Stream<'a>,
  pending: Pending,
}

#[doc = "A centered rotation is three ordered transforms. Only a complete function can queue the rotation and inverse translation. End of input and syntax errors are terminal."]
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pending {
  Read,
  Rotate { angle: f64, center: Point<f64> },
  Restore(Point<f64>),
  Finished,
}

impl<'a> From<&'a str> for TransformListParser<'a> {
  fn from(text: &'a str) -> Self {
    Self {
      stream: Stream::from(text),
      pending: Pending::Read,
    }
  }
}

impl Iterator for TransformListParser<'_> {
  type Item = Result<TransformListToken, Error>;

  fn next(&mut self) -> Option<Self::Item> {
    match self.pending {
      Pending::Finished => None,
      Pending::Read => self.read_function().transpose(),
      Pending::Rotate { angle, center } => {
        self.pending = Pending::Restore(center);
        Some(Ok(TransformListToken::Rotate { angle }))
      }
      Pending::Restore(center) => {
        self.pending = Pending::Read;
        Some(Ok(TransformListToken::Translate {
          tx: -center.x,
          ty: -center.y,
        }))
      }
    }
  }
}

impl core::iter::FusedIterator for TransformListParser<'_> {}

impl TransformListParser<'_> {
  fn read_function(&mut self) -> Result<Option<TransformListToken>, Error> {
    self.pending = Pending::Finished;
    let Ok(()) = self.stream.skip_spaces();
    let Ok(end) = self.stream.at_end();

    match end {
      crate::End::Reached => return Ok(None),
      crate::End::Pending => {}
    }

    let (token, next) = self.stream.parse_transform()?;
    self.pending = next;
    Ok(Some(token))
  }
}

type Step = Result<(TransformListToken, Pending), Error>;

impl Stream<'_> {
  fn parse_transform(&mut self) -> Step {
    let Ok(start) = self.pos();
    let Ok(name) = self.consume_ascii_ident();
    let Ok(()) = self.skip_spaces();
    self.consume_byte(b'(')?;
    let step = self.arguments(name, start)?;
    let Ok(()) = self.skip_spaces();
    self.consume_byte(b')')?;
    let Ok(()) = self.skip_spaces();
    let Ok(()) = self.parse_list_separator();
    Ok(step)
  }

  fn arguments(&mut self, name: &str, start: u64) -> Step {
    match name {
      "matrix" => self.matrix(),
      "translate" => self.translation(),
      "scale" => self.scale(),
      "rotate" => self.rotation(),
      "skewX" => self
        .parse_list_number()
        .map(|angle| (TransformListToken::SkewX { angle }, Pending::Read)),
      "skewY" => self
        .parse_list_number()
        .map(|angle| (TransformListToken::SkewY { angle }, Pending::Read)),
      _ => {
        let Ok(position) = self.calc_char_pos_at(start);
        Err(Error::UnexpectedData(position))
      }
    }
  }

  fn matrix(&mut self) -> Step {
    let [a, b, c, d, e, f] = self.parse_numbers()?;
    Ok((
      TransformListToken::Matrix { a, b, c, d, e, f },
      Pending::Read,
    ))
  }

  fn translation(&mut self) -> Step {
    let (tx, vertical) = self.components()?;
    let ty = match vertical {
      Some(value) => value,
      None => 0.0,
    };
    Ok((TransformListToken::Translate { tx, ty }, Pending::Read))
  }

  fn scale(&mut self) -> Step {
    let (sx, vertical) = self.components()?;
    let sy = match vertical {
      Some(value) => value,
      None => sx,
    };
    Ok((TransformListToken::Scale { sx, sy }, Pending::Read))
  }

  fn components(&mut self) -> Result<(f64, Option<f64>), Error> {
    let first = self.parse_list_number()?;
    let Ok(()) = self.skip_spaces();
    let Ok(end) = self.is_curr_byte_eq(b')');

    match end {
      crate::IsCurrByteEqAnswer::Yes => Ok((first, None)),
      crate::IsCurrByteEqAnswer::No => {
        self.parse_list_number().map(|second| (first, Some(second)))
      }
    }
  }

  fn rotation(&mut self) -> Step {
    let angle = self.parse_list_number()?;
    let Ok(()) = self.skip_spaces();
    let Ok(end) = self.is_curr_byte_eq(b')');

    match end {
      crate::IsCurrByteEqAnswer::Yes => Ok((TransformListToken::Rotate { angle }, Pending::Read)),
      crate::IsCurrByteEqAnswer::No => {
        let [x, y] = self.parse_numbers()?;
        Ok((
          TransformListToken::Translate { tx: x, ty: y },
          Pending::Rotate {
            angle,
            center: Point { x, y },
          },
        ))
      }
    }
  }
}

impl TransformListToken {
  fn affine(self) -> Result<AffineTransform, Never> {
    match self {
      Self::Matrix { a, b, c, d, e, f } => AffineTransform::from_coefficients([a, b, c, d, e, f]),
      Self::Translate { tx, ty } => AffineTransform::translate(Point { x: tx, y: ty }),
      Self::Scale { sx, sy } => AffineTransform::scale(Size {
        width: sx,
        height: sy,
      }),
      Self::Rotate { angle } => {
        let radians = angle.to_radians();
        let cosine = radians.cos();
        let sine = radians.sin();

        AffineTransform::from_coefficients([cosine, sine, -sine, cosine, 0.0, 0.0])
      }
      Self::SkewX { angle } => {
        let skew = angle.to_radians().tan();

        AffineTransform::from_coefficients([1.0, 0.0, skew, 1.0, 0.0, 0.0])
      }
      Self::SkewY { angle } => {
        let skew = angle.to_radians().tan();

        AffineTransform::from_coefficients([1.0, skew, 0.0, 1.0, 0.0, 0.0])
      }
    }
  }
}

impl core::str::FromStr for Transform {
  type Err = Error;

  fn from_str(text: &str) -> Result<Self, Error> {
    let mut combined = AffineTransform::IDENTITY;

    for token in TransformListParser::from(text) {
      let checked_value = token?;
      let Ok(transform) = checked_value.affine();
      combined = combined * transform;
    }

    let Ok([a, b, c, d, e, f]) = combined.coefficients();

    Ok(Self { a, b, c, d, e, f })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::format;
  use alloc::string::ToString;
  use core::str::FromStr;

  #[test]
  fn a_bad_rotation_never_emits_a_partial_sequence() {
    for text in [
      "rotate(30 10 20",
      "rotate(30 10 20 40) scale(2)",
      "rotate(30 10)",
    ] {
      let mut parser = TransformListParser::from(text);
      assert!(matches!(parser.next(), Some(Err(_invalid_rotation))));
      assert_eq!(parser.next(), None);
      assert_eq!(parser.next(), None);
    }
  }

  #[test]
  fn the_center_is_restored_before_consuming_the_next_function() {
    use TransformListToken::{Rotate, Scale, Translate};
    let mut parser = TransformListParser::from("rotate(30 10 20),scale(2)");

    for token in [
      Translate { tx: 10.0, ty: 20.0 },
      Rotate { angle: 30.0 },
      Translate {
        tx: -10.0,
        ty: -20.0,
      },
      Scale { sx: 2.0, sy: 2.0 },
    ] {
      assert_eq!(parser.next(), Some(Ok(token)));
    }

    assert_eq!(parser.next(), None);
  }

  fn matrix(text: &str) -> Result<alloc::string::String, Error> {
    let ts = Transform::from_str(text)?;
    Ok(format!(
      "matrix({} {} {} {} {} {})",
      ts.a, ts.b, ts.c, ts.d, ts.e, ts.f
    ))
  }

  parse_case!(
    parse_1,
    matrix("matrix(1 0 0 1 10 20)"),
    Ok("matrix(1 0 0 1 10 20)".to_string())
  );

  parse_case!(
    parse_2,
    matrix("translate(10 20)"),
    Ok("matrix(1 0 0 1 10 20)".to_string())
  );

  parse_case!(
    parse_3,
    matrix("scale(2 3)"),
    Ok("matrix(2 0 0 3 0 0)".to_string())
  );

  parse_case!(parse_4,
        matrix("rotate(30)"),
        Ok("matrix(0.8660254037844387 0.49999999999999994 -0.49999999999999994 0.8660254037844387 0 0)".to_string())
    );

  parse_case!(parse_5,
        matrix("rotate(30 10 20)"),
        Ok("matrix(0.8660254037844387 0.49999999999999994 -0.49999999999999994 0.8660254037844387 11.339745962155611 -2.3205080756887746)".to_string())
    );

  parse_case!(
    parse_6,
    matrix("translate(10 15) translate(0 5)"),
    Ok("matrix(1 0 0 1 10 20)".to_string())
  );

  parse_case!(
    parse_7,
    matrix("translate(10) scale(2)"),
    Ok("matrix(2 0 0 2 10 0)".to_string())
  );

  parse_case!(
    parse_8,
    matrix("translate(25 215) scale(2) skewX(45)"),
    Ok("matrix(2 0 1.9999999999999998 2 25 215)".to_string())
  );

  parse_case!(
    parse_9,
    matrix("skewX(45)"),
    Ok("matrix(1 0 0.9999999999999999 1 0 0)".to_string())
  );

  parse_case!(
    parse_err_1,
    Transform::from_str("text").map_err(|fault| fault.to_string()),
    Err("unexpected end of stream".to_string())
  );

  #[test]
  fn parse_err_2() {
    let mut ts = TransformListParser::from("scale(2) text");
    assert!(ts.next().is_some());
    assert_eq!(
      ts.next()
        .map(|item| item.map_err(|fault| fault.to_string())),
      Some(Err("unexpected end of stream".to_string()))
    );
  }

  parse_case!(
    parse_err_3,
    Transform::from_str("???G").map_err(|fault| fault.to_string()),
    Err("expected '(' not '?' at position 1".to_string())
  );

  #[test]
  fn parse_err_4() {
    let mut ts = TransformListParser::from(" ");
    assert!(ts.next().is_none());
  }

  #[test]
  fn parse_err_5() {
    let mut ts = TransformListParser::from("\x01");
    assert_eq!(
      ts.next()
        .map(|item| item.map_err(|fault| fault.to_string())),
      Some(Err("expected '(' not '\u{1}' at position 1".to_string()))
    );
  }

  parse_case!(
    parse_err_6,
    Transform::from_str("rect()").map_err(|fault| fault.to_string()),
    Err("unexpected data at position 1".to_string())
  );

  parse_case!(
    parse_err_7,
    Transform::from_str("scale(2) rect()").map_err(|fault| fault.to_string()),
    Err("unexpected data at position 10".to_string())
  );
}
