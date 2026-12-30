use crate::{Error, Stream};
use alloc::collections::VecDeque;
use console_core_geometry::Point;
use console_core_never::Never;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoordinateMode {
  Absolute,
  Relative,
}

impl From<bool> for CoordinateMode {
  fn from(flag: bool) -> Self {
    match flag {
      true => Self::Absolute,
      false => Self::Relative,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArcSize {
  Large,
  Small,
}

impl From<bool> for ArcSize {
  fn from(flag: bool) -> Self {
    match flag {
      true => Self::Large,
      false => Self::Small,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArcSweep {
  Positive,
  Negative,
}

impl From<bool> for ArcSweep {
  fn from(flag: bool) -> Self {
    match flag {
      true => Self::Positive,
      false => Self::Negative,
    }
  }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PathSegment {
  MoveTo {
    abs: CoordinateMode,
    x: f64,
    y: f64,
  },
  LineTo {
    abs: CoordinateMode,
    x: f64,
    y: f64,
  },
  HorizontalLineTo {
    abs: CoordinateMode,
    x: f64,
  },
  VerticalLineTo {
    abs: CoordinateMode,
    y: f64,
  },
  CurveTo {
    abs: CoordinateMode,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    x: f64,
    y: f64,
  },
  SmoothCurveTo {
    abs: CoordinateMode,
    x2: f64,
    y2: f64,
    x: f64,
    y: f64,
  },
  Quadratic {
    abs: CoordinateMode,
    x1: f64,
    y1: f64,
    x: f64,
    y: f64,
  },
  SmoothQuadratic {
    abs: CoordinateMode,
    x: f64,
    y: f64,
  },
  EllipticalArc {
    abs: CoordinateMode,
    rx: f64,
    ry: f64,
    x_axis_rotation: f64,
    large_arc: ArcSize,
    sweep: ArcSweep,
    x: f64,
    y: f64,
  },
  ClosePath {
    abs: CoordinateMode,
  },
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "one table keeps the SVG command letters and ordered numeric operands in sync for parsing, recognition and serialization"
  )
)]
macro_rules! path_commands {
  ($($letter:literal => $variant:ident { $($field:ident),* }),+ $(,)?) => {
    impl PathSegment {
      pub fn coordinate_mode(&self) -> Result<CoordinateMode, Never> {
        match *self {
          $(Self::$variant { abs, .. } |)+ Self::EllipticalArc { abs, .. } => Ok(abs),
        }
      }

      pub fn command(&self) -> Result<u8, Never> {
        let Ok(mode) = self.coordinate_mode();
        let letter = match *self {
          $(Self::$variant { .. } => $letter,)+
          Self::EllipticalArc { .. } => b'A',
        };
        Ok(match mode {
          CoordinateMode::Absolute => letter,
          CoordinateMode::Relative => letter.to_ascii_lowercase(),
        })
      }

      fn read(stream: &mut Stream<'_>, command: u8, start: u64) -> Result<Self, Error> {
        let Ok(abs) = command_mode(command);
        match command.to_ascii_uppercase() {
          $($letter => {
            $(let $field = stream.parse_list_number()?;)*
            Ok(Self::$variant { abs, $($field),* })
          },)+
          b'A' => read_arc(stream, abs),
          _ => {
            let Ok(position) = stream.calc_char_pos_at(start);
            Err(Error::UnexpectedData(position))
          }
        }
      }
    }

    fn is_cmd(c: u8) -> Result<crate::IsCmdAnswer, Never> {
      Ok(match c.to_ascii_uppercase() {
        $($letter |)+ b'A' => crate::IsCmdAnswer::Yes,
        _ => crate::IsCmdAnswer::No,
      })
    }
  };
}

path_commands! {
  b'M' => MoveTo { x, y },
  b'L' => LineTo { x, y },
  b'H' => HorizontalLineTo { x },
  b'V' => VerticalLineTo { y },
  b'C' => CurveTo { x1, y1, x2, y2, x, y },
  b'S' => SmoothCurveTo { x2, y2, x, y },
  b'Q' => Quadratic { x1, y1, x, y },
  b'T' => SmoothQuadratic { x, y },
  b'Z' => ClosePath {},
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PathParser<'a> {
  stream: Stream<'a>,
  prev_cmd: Option<u8>,
}

impl<'a> From<&'a str> for PathParser<'a> {
  #[inline]
  fn from(v: &'a str) -> Self {
    PathParser {
      stream: Stream::from(v),
      prev_cmd: None,
    }
  }
}

impl Iterator for PathParser<'_> {
  type Item = Result<PathSegment, Error>;

  #[inline]
  fn next(&mut self) -> Option<Self::Item> {
    let s = &mut self.stream;

    let Ok(()) = s.skip_spaces();

    let Ok(at_end) = s.at_end();

    match at_end {
      crate::End::Reached => {
        return None;
      }
      crate::End::Pending => {}
    }

    let res = next_impl(s, &mut self.prev_cmd);

    match res {
      Err(ref _invalid_path_ends_stream) => {
        let Ok(()) = s.jump_to_end();
      }
      ::core::result::Result::Ok(_) => {}
    }

    Some(res)
  }
}

fn next_impl(s: &mut Stream<'_>, prev_cmd: &mut Option<u8>) -> Result<PathSegment, Error> {
  let Ok(start) = s.pos();

  let first_char = next_impl_first_char(s, prev_cmd, start)?;

  let Ok(command_kind) = is_cmd(first_char);
  let (cmd, next_previous) = match command_kind {
    crate::IsCmdAnswer::Yes => {
      let Ok(()) = s.advance(1);

      (first_char, first_char)
    }
    crate::IsCmdAnswer::No => repeated_command(s, *prev_cmd, first_char, start)?,
  };

  let token = PathSegment::read(s, cmd, start)?;
  *prev_cmd = Some(next_previous);
  Ok(token)
}

fn repeated_command(
  stream: &Stream<'_>,
  previous: Option<u8>,
  first: u8,
  start: u64,
) -> Result<(u8, u8), Error> {
  let Ok(number_start) = is_number_start(first);

  match (number_start, previous) {
    (crate::IsNumberStartAnswer::Yes, Some(b'M')) => Ok((b'L', b'M')),
    (crate::IsNumberStartAnswer::Yes, Some(b'm')) => Ok((b'l', b'm')),
    (crate::IsNumberStartAnswer::Yes, Some(b'Z' | b'z') | None)
    | (crate::IsNumberStartAnswer::No, _) => {
      let Ok(position) = stream.calc_char_pos_at(start);
      Err(Error::UnexpectedData(position))
    }
    (crate::IsNumberStartAnswer::Yes, Some(command)) => Ok((command, command)),
  }
}

fn read_point(stream: &mut Stream<'_>) -> Result<Point<f64>, Error> {
  let x = stream.parse_list_number()?;
  let y = stream.parse_list_number()?;
  Ok(Point { x, y })
}

fn read_arc(stream: &mut Stream<'_>, abs: CoordinateMode) -> Result<PathSegment, Error> {
  let Point { x: rx, y: ry } = read_point(stream)?;
  let x_axis_rotation = stream.parse_list_number()?;
  let size = parse_flag(stream)?;
  let (large_arc, sweep) = next_impl_large_arc(stream, size)?;
  let Point { x, y } = read_point(stream)?;
  Ok(PathSegment::EllipticalArc {
    abs,
    rx,
    ry,
    x_axis_rotation,
    large_arc,
    sweep,
    x,
    y,
  })
}

fn next_impl_first_char(
  s: &mut Stream<'_>,
  prev_cmd: &mut Option<u8>,
  start: u64,
) -> Result<u8, Error> {
  let first_char = s.curr_byte()?;

  match (*prev_cmd, first_char) {
    (None, b'M' | b'm') | (Some(_), _) => {}
    (None, _) => {
      let Ok(position) = s.calc_char_pos_at(start);

      return Err(Error::UnexpectedData(position));
    }
  }

  Ok(first_char)
}

fn next_impl_large_arc(
  s: &mut Stream<'_>,
  checked_value: ArcFlag,
) -> Result<(ArcSize, ArcSweep), Error> {
  let large_arc = match checked_value {
    ArcFlag::One => ArcSize::Large,
    ArcFlag::Zero => ArcSize::Small,
  };
  let checked_value_2 = parse_flag(s)?;
  let sweep = match checked_value_2 {
    ArcFlag::One => ArcSweep::Positive,
    ArcFlag::Zero => ArcSweep::Negative,
  };
  Ok((large_arc, sweep))
}

#[inline]
fn command_mode(c: u8) -> Result<CoordinateMode, Never> {
  Ok(CoordinateMode::from(c.is_ascii_uppercase()))
}

#[inline]
fn is_number_start(
  c: u8,
) -> core::result::Result<crate::IsNumberStartAnswer, console_core_never::Never> {
  Ok(match c {
    b'0'..=b'9' | b'.' | b'-' | b'+' => crate::IsNumberStartAnswer::Yes,
    _ => crate::IsNumberStartAnswer::No,
  })
}

#[derive(Clone, Copy, Debug)]
enum ArcFlag {
  Zero,
  One,
}

fn parse_flag(s: &mut Stream<'_>) -> Result<ArcFlag, Error> {
  let Ok(()) = s.skip_spaces();

  let checked_value = s.curr_byte()?;
  let flag = match checked_value {
    b'0' => ArcFlag::Zero,
    b'1' => ArcFlag::One,
    _ => {
      let Ok(start) = s.pos();
      let Ok(position) = s.calc_char_pos_at(start);

      return Err(Error::UnexpectedData(position));
    }
  };

  let Ok(()) = s.advance(1);
  let Ok(()) = s.parse_list_separator();
  let Ok(()) = s.skip_spaces();

  Ok(flag)
}

#[rustfmt::skip]
#[cfg(test)]
mod tests {
    use super::*;

    parse_case!(null, PathParser; "", );
    parse_case!(not_a_path, PathParser; "q", );
    parse_case!(not_a_move_to, PathParser; "L 20 30", );
    parse_case!(stop_on_err_1, PathParser; "M 10 20 L 30 40 L 50",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 30.0, y: 40.0 }
    );

    parse_case!(move_to_1, PathParser; "M 10 20", PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 });
    parse_case!(move_to_2, PathParser; "m 10 20", PathSegment::MoveTo { abs: CoordinateMode::Relative, x: 10.0, y: 20.0 });
    parse_case!(move_to_3, PathParser; "M 10 20 30 40 50 60",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 30.0, y: 40.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 50.0, y: 60.0 }
    );
    parse_case!(move_to_4, PathParser; "M 10 20 30 40 50 60 M 70 80 90 100 110 120",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 30.0, y: 40.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 50.0, y: 60.0 },
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 70.0, y: 80.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 90.0, y: 100.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 110.0, y: 120.0 }
    );

    parse_case!(arc_to_1, PathParser; "M 10 20 A 5 5 30 1 1 20 20",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::EllipticalArc {
            abs: CoordinateMode::Absolute,
            rx: 5.0, ry: 5.0,
            x_axis_rotation: 30.0,
            large_arc: ArcSize::Large, sweep: ArcSweep::Positive,
            x: 20.0, y: 20.0
        }
    );

    parse_case!(arc_to_2, PathParser; "M 10 20 a 5 5 30 0 0 20 20",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::EllipticalArc {
            abs: CoordinateMode::Relative,
            rx: 5.0, ry: 5.0,
            x_axis_rotation: 30.0,
            large_arc: ArcSize::Small, sweep: ArcSweep::Negative,
            x: 20.0, y: 20.0
        }
    );

    parse_case!(arc_to_10, PathParser; "M10-20A5.5.3-4 010-.1",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: -20.0 },
        PathSegment::EllipticalArc {
            abs: CoordinateMode::Absolute,
            rx: 5.5, ry: 0.3,
            x_axis_rotation: -4.0,
            large_arc: ArcSize::Small, sweep: ArcSweep::Positive,
            x: 0.0, y: -0.1
        }
    );

    parse_case!(separator_1, PathParser; "M 10 20 L 5 15 C 10 20 30 40 50 60",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 5.0, y: 15.0 },
        PathSegment::CurveTo {
            abs: CoordinateMode::Absolute,
            x1: 10.0, y1: 20.0,
            x2: 30.0, y2: 40.0,
            x:  50.0, y:  60.0,
        }
    );

    parse_case!(separator_2, PathParser; "M 10, 20 L 5, 15 C 10, 20 30, 40 50, 60",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 5.0, y: 15.0 },
        PathSegment::CurveTo {
            abs: CoordinateMode::Absolute,
            x1: 10.0, y1: 20.0,
            x2: 30.0, y2: 40.0,
            x:  50.0, y:  60.0,
        }
    );

    parse_case!(separator_3, PathParser; "M 10,20 L 5,15 C 10,20 30,40 50,60",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 5.0, y: 15.0 },
        PathSegment::CurveTo {
            abs: CoordinateMode::Absolute,
            x1: 10.0, y1: 20.0,
            x2: 30.0, y2: 40.0,
            x:  50.0, y:  60.0,
        }
    );

    parse_case!(separator_4, PathParser; "M10, 20 L5, 15 C10, 20 30 40 50 60",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 5.0, y: 15.0 },
        PathSegment::CurveTo {
            abs: CoordinateMode::Absolute,
            x1: 10.0, y1: 20.0,
            x2: 30.0, y2: 40.0,
            x:  50.0, y:  60.0,
        }
    );

    parse_case!(separator_5, PathParser; "M10 20V30H40V50H60Z",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::VerticalLineTo { abs: CoordinateMode::Absolute, y: 30.0 },
        PathSegment::HorizontalLineTo { abs: CoordinateMode::Absolute, x: 40.0 },
        PathSegment::VerticalLineTo { abs: CoordinateMode::Absolute, y: 50.0 },
        PathSegment::HorizontalLineTo { abs: CoordinateMode::Absolute, x: 60.0 },
        PathSegment::ClosePath { abs: CoordinateMode::Absolute }
    );

    parse_case!(all_segments_1, PathParser; "M 10 20 L 30 40 H 50 V 60 C 70 80 90 100 110 120 S 130 140 150 160
        Q 170 180 190 200 T 210 220 A 50 50 30 1 1 230 240 Z",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 30.0, y: 40.0 },
        PathSegment::HorizontalLineTo { abs: CoordinateMode::Absolute, x: 50.0 },
        PathSegment::VerticalLineTo { abs: CoordinateMode::Absolute, y: 60.0 },
        PathSegment::CurveTo {
            abs: CoordinateMode::Absolute,
            x1:  70.0, y1:  80.0,
            x2:  90.0, y2: 100.0,
            x:  110.0, y:  120.0,
        },
        PathSegment::SmoothCurveTo {
            abs: CoordinateMode::Absolute,
            x2: 130.0, y2: 140.0,
            x:  150.0, y:  160.0,
        },
        PathSegment::Quadratic {
            abs: CoordinateMode::Absolute,
            x1: 170.0, y1: 180.0,
            x:  190.0, y:  200.0,
        },
        PathSegment::SmoothQuadratic { abs: CoordinateMode::Absolute, x: 210.0, y: 220.0 },
        PathSegment::EllipticalArc {
            abs: CoordinateMode::Absolute,
            rx: 50.0, ry: 50.0,
            x_axis_rotation: 30.0,
            large_arc: ArcSize::Large, sweep: ArcSweep::Positive,
            x: 230.0, y: 240.0
        },
        PathSegment::ClosePath { abs: CoordinateMode::Absolute }
    );

    parse_case!(all_segments_2, PathParser; "m 10 20 l 30 40 h 50 v 60 c 70 80 90 100 110 120 s 130 140 150 160
        q 170 180 190 200 t 210 220 a 50 50 30 1 1 230 240 z",
        PathSegment::MoveTo { abs: CoordinateMode::Relative, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Relative, x: 30.0, y: 40.0 },
        PathSegment::HorizontalLineTo { abs: CoordinateMode::Relative, x: 50.0 },
        PathSegment::VerticalLineTo { abs: CoordinateMode::Relative, y: 60.0 },
        PathSegment::CurveTo {
            abs: CoordinateMode::Relative,
            x1:  70.0, y1:  80.0,
            x2:  90.0, y2: 100.0,
            x:  110.0, y:  120.0,
        },
        PathSegment::SmoothCurveTo {
            abs: CoordinateMode::Relative,
            x2: 130.0, y2: 140.0,
            x:  150.0, y:  160.0,
        },
        PathSegment::Quadratic {
            abs: CoordinateMode::Relative,
            x1: 170.0, y1: 180.0,
            x:  190.0, y:  200.0,
        },
        PathSegment::SmoothQuadratic { abs: CoordinateMode::Relative, x: 210.0, y: 220.0 },
        PathSegment::EllipticalArc {
            abs: CoordinateMode::Relative,
            rx: 50.0, ry: 50.0,
            x_axis_rotation: 30.0,
            large_arc: ArcSize::Large, sweep: ArcSweep::Positive,
            x: 230.0, y: 240.0
        },
        PathSegment::ClosePath { abs: CoordinateMode::Relative }
    );

    parse_case!(close_path_1, PathParser; "M10 20 L 30 40 ZM 100 200 L 300 400",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 30.0, y: 40.0 },
        PathSegment::ClosePath { abs: CoordinateMode::Absolute },
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 100.0, y: 200.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 300.0, y: 400.0 }
    );

    parse_case!(close_path_2, PathParser; "M10 20 L 30 40 zM 100 200 L 300 400",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 30.0, y: 40.0 },
        PathSegment::ClosePath { abs: CoordinateMode::Relative },
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 100.0, y: 200.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 300.0, y: 400.0 }
    );

    parse_case!(close_path_3, PathParser; "M10 20 L 30 40 Z Z Z",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 10.0, y: 20.0 },
        PathSegment::LineTo { abs: CoordinateMode::Absolute, x: 30.0, y: 40.0 },
        PathSegment::ClosePath { abs: CoordinateMode::Absolute },
        PathSegment::ClosePath { abs: CoordinateMode::Absolute },
        PathSegment::ClosePath { abs: CoordinateMode::Absolute }
    );

    parse_case!(invalid_1, PathParser; "M\t.", );

    parse_case!(invalid_2, PathParser; "M 0 0 Z 2",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 0.0, y: 0.0 },
        PathSegment::ClosePath { abs: CoordinateMode::Absolute }
    );

    parse_case!(invalid_3, PathParser; "M 0 0 Z H 10",
        PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 0.0, y: 0.0 },
        PathSegment::ClosePath { abs: CoordinateMode::Absolute },
        PathSegment::HorizontalLineTo { abs: CoordinateMode::Absolute, x: 10.0 }
    );

    #[test]
    fn test_helper_functions() {
        assert_eq!(PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 0.0, y: 0.0 }.coordinate_mode(), Ok(CoordinateMode::Absolute));
        assert_eq!(PathSegment::MoveTo { abs: CoordinateMode::Relative, x: 0.0, y: 0.0 }.coordinate_mode(), Ok(CoordinateMode::Relative));
        assert_eq!(PathSegment::MoveTo { abs: CoordinateMode::Absolute, x: 0.0, y: 0.0 }.command(), Ok(b'M'));
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SimplePathSegment {
  MoveTo {
    x: f64,
    y: f64,
  },
  LineTo {
    x: f64,
    y: f64,
  },
  CurveTo {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    x: f64,
    y: f64,
  },
  Quadratic {
    x1: f64,
    y1: f64,
    x: f64,
    y: f64,
  },
  ClosePath,
}

#[derive(Clone, Copy, Debug)]
enum Previous {
  Closed,
  Open,
  Cubic(Point<f64>),
  Quadratic(Point<f64>),
}

#[derive(Clone, Debug)]
pub struct SimplifyingPathParser<'a> {
  parser: PathParser<'a>,
  previous_move: Point<f64>,
  previous_point: Point<f64>,
  previous: Previous,
  buffer: VecDeque<SimplePathSegment>,
}

impl<'a> From<&'a str> for SimplifyingPathParser<'a> {
  #[inline]
  fn from(v: &'a str) -> Self {
    SimplifyingPathParser {
      parser: PathParser::from(v),
      previous_move: Point::default(),
      previous_point: Point::default(),
      previous: Previous::Open,
      buffer: VecDeque::new(),
    }
  }
}

impl Iterator for SimplifyingPathParser<'_> {
  type Item = Result<SimplePathSegment, Error>;

  fn next(&mut self) -> Option<Self::Item> {
    match self.buffer.pop_front() {
      Some(segment) => Some(Ok(segment)),
      None => self.read_pending().transpose(),
    }
  }
}

impl CoordinateMode {
  fn resolve(self, origin: Point<f64>, point: Point<f64>) -> Result<Point<f64>, Never> {
    Ok(match self {
      Self::Absolute => point,
      Self::Relative => Point {
        x: point.x + origin.x,
        y: point.y + origin.y,
      },
    })
  }
}

impl SimplifyingPathParser<'_> {
  fn read_pending(&mut self) -> Result<Option<SimplePathSegment>, Error> {
    let Ok(remaining) = self.parser.stream.remaining();

    for _ in 0..remaining {
      let segment = match self.parser.next() {
        Some(next) => next,
        None => break,
      };

      match self.emit(segment).transpose() {
        None => {}
        Some(output) => return output.map(Some),
      }
    }

    Ok(None)
  }

  fn emit(
    &mut self,
    segment: Result<PathSegment, Error>,
  ) -> Result<Option<SimplePathSegment>, Error> {
    let input = segment?;
    let Ok(()) = self.append(input);
    Ok(self.buffer.pop_front())
  }

  fn append(&mut self, segment: PathSegment) -> Result<(), Never> {
    let Ok(()) = self.reopen(segment);

    match segment {
      PathSegment::MoveTo { abs, x, y } => {
        let Ok(point) = abs.resolve(self.previous_point, Point { x, y });
        self.previous = Previous::Open;
        self.buffer.push_back(SimplePathSegment::MoveTo {
          x: point.x,
          y: point.y,
        });
      }
      PathSegment::ClosePath { .. } => {
        let Ok(()) = self.close();
      }
      PathSegment::EllipticalArc {
        abs,
        rx,
        ry,
        x_axis_rotation,
        large_arc,
        sweep,
        x,
        y,
      } => {
        let Ok(end) = abs.resolve(self.previous_point, Point { x, y });
        let arc = kurbo::SvgArc {
          from: kurbo::Point::from(self.previous_point),
          to: kurbo::Point::from(end),
          radii: kurbo::Vec2::new(rx, ry),
          x_rotation: x_axis_rotation.to_radians(),
          large_arc: matches!(large_arc, ArcSize::Large),
          sweep: matches!(sweep, ArcSweep::Positive),
        };
        let Ok(()) = self.append_arc(&arc);
        self.previous = Previous::Open;
      }
      PathSegment::LineTo { .. }
      | PathSegment::HorizontalLineTo { .. }
      | PathSegment::VerticalLineTo { .. } => {
        let Ok(()) = self.line(segment);
      }
      PathSegment::CurveTo { .. }
      | PathSegment::SmoothCurveTo { .. }
      | PathSegment::Quadratic { .. }
      | PathSegment::SmoothQuadratic { .. } => {
        let Ok(()) = self.curve(segment);
      }
    }

    self.advance()
  }

  fn reopen(&mut self, segment: PathSegment) -> Result<(), Never> {
    match (self.previous, segment) {
      (Previous::Closed, PathSegment::MoveTo { .. } | PathSegment::ClosePath { .. }) => {}
      (Previous::Closed, _) => {
        self.buffer.push_back(SimplePathSegment::MoveTo {
          x: self.previous_move.x,
          y: self.previous_move.y,
        });
      }
      (Previous::Open | Previous::Cubic(_) | Previous::Quadratic(_), _) => {}
    }

    Ok(())
  }

  fn close(&mut self) -> Result<(), Never> {
    match self.previous {
      Previous::Closed => {}
      Previous::Open | Previous::Cubic(_) | Previous::Quadratic(_) => {
        self.buffer.push_back(SimplePathSegment::ClosePath);
      }
    }

    self.previous = Previous::Closed;
    Ok(())
  }

  fn line(&mut self, segment: PathSegment) -> Result<(), Never> {
    let origin = self.previous_point;
    let Point { x, y } = match segment {
      PathSegment::LineTo { abs, x, y } => {
        let Ok(end) = abs.resolve(origin, Point { x, y });
        end
      }
      PathSegment::HorizontalLineTo { abs, x } => {
        let Ok(end) = abs.resolve(origin, Point { x, y: 0.0 });
        Point {
          x: end.x,
          y: origin.y,
        }
      }
      PathSegment::VerticalLineTo { abs, y } => {
        let Ok(end) = abs.resolve(origin, Point { x: 0.0, y });
        Point {
          x: origin.x,
          y: end.y,
        }
      }
      PathSegment::MoveTo { .. }
      | PathSegment::CurveTo { .. }
      | PathSegment::SmoothCurveTo { .. }
      | PathSegment::Quadratic { .. }
      | PathSegment::SmoothQuadratic { .. }
      | PathSegment::EllipticalArc { .. }
      | PathSegment::ClosePath { .. } => return Ok(()),
    };
    self.buffer.push_back(SimplePathSegment::LineTo { x, y });
    self.previous = Previous::Open;
    Ok(())
  }

  fn curve(&mut self, segment: PathSegment) -> Result<(), Never> {
    let origin = self.previous_point;

    match segment {
      PathSegment::CurveTo {
        abs,
        x1,
        y1,
        x2,
        y2,
        x,
        y,
      } => {
        let Ok(first) = abs.resolve(origin, Point { x: x1, y: y1 });
        let Ok(second) = abs.resolve(origin, Point { x: x2, y: y2 });
        let Ok(end) = abs.resolve(origin, Point { x, y });
        self.cubic(first, second, end)
      }
      PathSegment::SmoothCurveTo { abs, x2, y2, x, y } => {
        let Ok(first) = self.smooth_control(segment);
        let Ok(second) = abs.resolve(origin, Point { x: x2, y: y2 });
        let Ok(end) = abs.resolve(origin, Point { x, y });
        self.cubic(first, second, end)
      }
      PathSegment::Quadratic { abs, x1, y1, x, y } => {
        let Ok(first) = abs.resolve(origin, Point { x: x1, y: y1 });
        let Ok(end) = abs.resolve(origin, Point { x, y });
        self.quadratic(first, end)
      }
      PathSegment::SmoothQuadratic { abs, x, y } => {
        let Ok(first) = self.smooth_control(segment);
        let Ok(end) = abs.resolve(origin, Point { x, y });
        self.quadratic(first, end)
      }
      PathSegment::MoveTo { .. }
      | PathSegment::LineTo { .. }
      | PathSegment::HorizontalLineTo { .. }
      | PathSegment::VerticalLineTo { .. }
      | PathSegment::EllipticalArc { .. }
      | PathSegment::ClosePath { .. } => Ok(()),
    }
  }

  fn smooth_control(&self, segment: PathSegment) -> Result<Point<f64>, Never> {
    match (segment, self.previous) {
      (PathSegment::SmoothCurveTo { .. }, Previous::Cubic(control))
      | (PathSegment::SmoothQuadratic { .. }, Previous::Quadratic(control)) => {
        control.reflected_across(self.previous_point)
      }
      _ => Ok(self.previous_point),
    }
  }

  fn cubic(
    &mut self,
    first: Point<f64>,
    second: Point<f64>,
    end: Point<f64>,
  ) -> Result<(), Never> {
    self.buffer.push_back(SimplePathSegment::CurveTo {
      x1: first.x,
      y1: first.y,
      x2: second.x,
      y2: second.y,
      x: end.x,
      y: end.y,
    });
    self.previous = Previous::Cubic(second);
    Ok(())
  }

  fn quadratic(&mut self, control: Point<f64>, end: Point<f64>) -> Result<(), Never> {
    self.buffer.push_back(SimplePathSegment::Quadratic {
      x1: control.x,
      y1: control.y,
      x: end.x,
      y: end.y,
    });
    self.previous = Previous::Quadratic(control);
    Ok(())
  }

  fn advance(&mut self) -> Result<(), Never> {
    match self.buffer.back().copied() {
      Some(SimplePathSegment::MoveTo { x, y }) => {
        self.previous_point = Point { x, y };
        self.previous_move = self.previous_point;
      }
      Some(
        SimplePathSegment::LineTo { x, y }
        | SimplePathSegment::CurveTo { x, y, .. }
        | SimplePathSegment::Quadratic { x, y, .. },
      ) => self.previous_point = Point { x, y },
      Some(SimplePathSegment::ClosePath) => self.previous_point = self.previous_move,
      None => {}
    }

    Ok(())
  }

  fn append_arc(&mut self, svg: &kurbo::SvgArc) -> Result<(), Never> {
    let arc = match kurbo::Arc::from_svg_arc(svg) {
      Some(arc) => arc,
      None => {
        self.buffer.push_back(SimplePathSegment::LineTo {
          x: svg.to.x,
          y: svg.to.y,
        });

        return Ok(());
      }
    };

    for segment in arc.append_iter(0.1) {
      match segment {
        kurbo::PathEl::CurveTo(first, second, end) => {
          self.buffer.push_back(SimplePathSegment::CurveTo {
            x1: first.x,
            y1: first.y,
            x2: second.x,
            y2: second.y,
            x: end.x,
            y: end.y,
          });
        }
        kurbo::PathEl::MoveTo(_)
        | kurbo::PathEl::LineTo(_)
        | kurbo::PathEl::QuadTo(..)
        | kurbo::PathEl::ClosePath => break,
      }
    }

    Ok(())
  }
}

#[rustfmt::skip]
#[cfg(test)]
mod simple_tests {
    use super::*;
    use console_core_never::Never;

    parse_case!(ignore_duplicated_close_paths, SimplifyingPathParser; "M 10 20 L 30 40 Z Z Z Z",
        SimplePathSegment::MoveTo { x: 10.0, y: 20.0 },
        SimplePathSegment::LineTo { x: 30.0, y: 40.0 },
        SimplePathSegment::ClosePath
    );

    #[test]
    fn many_duplicate_closes_preserve_the_implicit_move() {
        let mut text = alloc::string::String::from("M 10 20 Z");
        text.push_str(&" Z".repeat(10_000));
        text.push_str(" L 50 60");
        let segments: alloc::vec::Vec<_> = SimplifyingPathParser::from(text.as_str()).collect();

        assert_eq!(segments, [
            Ok(SimplePathSegment::MoveTo { x: 10.0, y: 20.0 }),
            Ok(SimplePathSegment::ClosePath),
            Ok(SimplePathSegment::MoveTo { x: 10.0, y: 20.0 }),
            Ok(SimplePathSegment::LineTo { x: 50.0, y: 60.0 }),
        ]);
    }

    parse_case!(close_resets_control_before_smooth_curve, SimplifyingPathParser; "M1 2 Q4 5 6 7 Z t3 4",
        SimplePathSegment::MoveTo { x: 1.0, y: 2.0 },
        SimplePathSegment::Quadratic { x1: 4.0, y1: 5.0, x: 6.0, y: 7.0 },
        SimplePathSegment::ClosePath,
        SimplePathSegment::MoveTo { x: 1.0, y: 2.0 },
        SimplePathSegment::Quadratic { x1: 1.0, y1: 2.0, x: 4.0, y: 6.0 }
    );

    parse_case!(relative_move_to, SimplifyingPathParser; "m 30 40 110 120 -20 -130",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::LineTo { x: 140.0, y: 160.0 },
        SimplePathSegment::LineTo { x: 120.0, y: 30.0 }
    );

    parse_case!(smooth_curve_to_after_move_to, SimplifyingPathParser; "M 30 40 S 171 45 180 155",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::CurveTo { x1: 30.0, y1: 40.0, x2: 171.0, y2: 45.0, x: 180.0, y: 155.0 }
    );

    parse_case!(smooth_curve_to_after_curve_to, SimplifyingPathParser; "M 30 40 C 16 137 171 45 100 90 S 171 45 180 155",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::CurveTo { x1: 16.0, y1: 137.0, x2: 171.0, y2: 45.0, x: 100.0, y: 90.0 },
        SimplePathSegment::CurveTo { x1: 29.0, y1: 135.0, x2: 171.0, y2: 45.0, x: 180.0, y: 155.0 }
    );

    parse_case!(relative_smooth_curve_to_after_arc_to, SimplifyingPathParser; "M 1 5 A 5 5 0 0 1 3 1 s 3 2 8 2",
        SimplePathSegment::MoveTo { x: 1.0, y: 5.0 },
        SimplePathSegment::CurveTo {
            x1: 1.0, y1: 3.4262134833347355,
            x2: 1.7409707866677877, y2: 1.9442719099991592,
            x: 2.9999999999999996, y: 1.0000000000000004
        },
        SimplePathSegment::CurveTo {
            x1: 2.9999999999999996, y1: 1.0000000000000004,
            x2: 6.0, y2: 3.0000000000000004,
            x: 11.0, y: 3.0000000000000004
        }
    );

    parse_case!(smooth_quadratic_after_move_to, SimplifyingPathParser; "M 30 40 T 180 155",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 40.0, x: 180.0, y: 155.0 }
    );

    parse_case!(smooth_quadratic_after_quadratic, SimplifyingPathParser; "M 30 40 Q 171 45 100 90 T 160 180",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::Quadratic { x1: 171.0, y1: 45.0, x: 100.0, y: 90.0 },
        SimplePathSegment::Quadratic { x1: 29.0, y1: 135.0, x: 160.0, y: 180.0 }
    );

    parse_case!(relative_smooth_quadratic_after_quadratic, SimplifyingPathParser; "M 30 40 Q 171 45 100 90 t 60 80",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::Quadratic { x1: 171.0, y1: 45.0, x: 100.0, y: 90.0 },
        SimplePathSegment::Quadratic { x1: 29.0, y1: 135.0, x: 160.0, y: 170.0 }
    );

    parse_case!(relative_smooth_quadratic_after_relative_quadratic, SimplifyingPathParser; "M 30 40 q 171 45 50 40 t 60 80",
        SimplePathSegment::MoveTo { x: 30.0, y: 40.0 },
        SimplePathSegment::Quadratic { x1: 201.0, y1: 85.0, x: 80.0, y: 80.0 },
        SimplePathSegment::Quadratic { x1: -41.0, y1: 75.0, x: 140.0, y: 160.0 }
    );

    parse_case!(smooth_quadratic_after_smooth_quadratic, SimplifyingPathParser; "M 30 30 T 40 140 T 170 30",
        SimplePathSegment::MoveTo { x: 30.0, y: 30.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 30.0, x: 40.0, y: 140.0 },
        SimplePathSegment::Quadratic { x1: 50.0, y1: 250.0, x: 170.0, y: 30.0 }
    );

    parse_case!(smooth_quadratic_after_relative_smooth_quadratic, SimplifyingPathParser; "M 30 30 T 40 140 t 100 -30",
        SimplePathSegment::MoveTo { x: 30.0, y: 30.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 30.0, x: 40.0, y: 140.0 },
        SimplePathSegment::Quadratic { x1: 50.0, y1: 250.0, x: 140.0, y: 110.0 }
    );

    parse_case!(smooth_quadratic_after_relative_quadratic, SimplifyingPathParser; "M 30 30 T 40 140 q 30 100 120 -30",
        SimplePathSegment::MoveTo { x: 30.0, y: 30.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 30.0, x: 40.0, y: 140.0 },
        SimplePathSegment::Quadratic { x1: 70.0, y1: 240.0, x: 160.0, y: 110.0 }
    );

    parse_case!(smooth_quadratic_after_relative_smooth_curve_to, SimplifyingPathParser; "M 30 30 T 40 170 s 90 -20 90 -90",
        SimplePathSegment::MoveTo { x: 30.0, y: 30.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 30.0, x: 40.0, y: 170.0 },
        SimplePathSegment::CurveTo { x1: 40.0, y1: 170.0, x2: 130.0, y2: 150.0, x: 130.0, y: 80.0 }
    );

    parse_case!(quadratic_after_smooth_quadratic, SimplifyingPathParser; "M 30 30 T 40 140 Q 80 180 170 30",
        SimplePathSegment::MoveTo { x: 30.0, y: 30.0 },
        SimplePathSegment::Quadratic { x1: 30.0, y1: 30.0, x: 40.0, y: 140.0 },
        SimplePathSegment::Quadratic { x1: 80.0, y1: 180.0, x: 170.0, y: 30.0 }
    );

    parse_case!(relative_smooth_quadratic_to_after_arc_to, SimplifyingPathParser; "M 1 5 A 5 5 0 0 1 3 1 t 8 2",
        SimplePathSegment::MoveTo { x: 1.0, y: 5.0 },
        SimplePathSegment::CurveTo {
            x1: 1.0, y1: 3.4262134833347355,
            x2: 1.7409707866677877, y2: 1.9442719099991592,
            x: 2.9999999999999996, y: 1.0000000000000004
        },
        SimplePathSegment::Quadratic {
            x1: 2.9999999999999996, y1: 1.0000000000000004,
            x: 11.0, y: 3.0000000000000004
        }
    );

    parse_case!(implicit_move_to_after_close_path, SimplifyingPathParser; "M 10 20 L 30 40 Z L 50 60",
        SimplePathSegment::MoveTo { x: 10.0, y: 20.0 },
        SimplePathSegment::LineTo { x: 30.0, y: 40.0 },
        SimplePathSegment::ClosePath,
        SimplePathSegment::MoveTo { x: 10.0, y: 20.0 },
        SimplePathSegment::LineTo { x: 50.0, y: 60.0 }
    );

    fn rounded(segment: Option<SimplePathSegment>) -> Result<Option<[f64; 6]>, Never> {
        Ok(match segment {
            Some(SimplePathSegment::CurveTo { x1, y1, x2, y2, x, y }) => {
                Some([x1.round(), y1.round(), x2.round(), y2.round(), x.round(), y.round()])
            }
            Some(SimplePathSegment::MoveTo { .. } | SimplePathSegment::LineTo { .. } | SimplePathSegment::Quadratic { .. } | SimplePathSegment::ClosePath) => None,
            None => None,
        })
    }

    #[test]
    fn arc_to() -> Result<(), Error> {
        let mut s = SimplifyingPathParser::from("M 30 40 A 40 30 20 1 1 150 100");
        assert_eq!(s.next(), Some(Ok(SimplePathSegment::MoveTo { x: 30.0, y: 40.0 })));
        let curve1 = s.next().transpose()?;
        let curve2 = s.next().transpose()?;

        assert!(!matches!(s.next(), Some(Ok(_))));

        assert_eq!(rounded(curve1), Ok(Some([45.0, 16.0, 84.0, 10.0, 117.0, 27.0])));
        assert_eq!(rounded(curve2), Ok(Some([150.0, 43.0, 165.0, 76.0, 150.0, 100.0])));

        Ok(())
    }
}
