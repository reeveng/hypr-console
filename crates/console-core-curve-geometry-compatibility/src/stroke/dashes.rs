//! Keep the first dash until we know whether the last one joins it.
//! Stable order emits it immediately instead. Neither mode reads past
//! a subpath boundary while there is buffered output to replay.
use super::{ParamCurve, ParamCurveArclen, PathEl, PathSeg, Point};
use crate::bezpath::traversal::Cursor;
#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;
use alloc::collections::VecDeque;
use console_core_curve_geometry::traversal::Command;
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use core::cmp::Ordering::{Equal, Greater, Less};

const DASH_ACCURACY: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Order {
  Stable,
  JoinEnds,
}

impl From<bool> for Order {
  fn from(stable: bool) -> Self {
    match stable {
      true => Self::Stable,
      false => Self::JoinEnds,
    }
  }
}

#[derive(Clone, Copy)]
enum Ink {
  Draw,
  Gap,
}

#[derive(Clone, Copy)]
struct Phase<'a> {
  pattern: &'a [f64],
  tail: &'a [f64],
  ink: Ink,
  remaining: Length<f64>,
}

#[derive(Clone, Copy)]
pub(super) struct Length<T>(pub(super) T);

impl<'a> Phase<'a> {
  fn start(pattern: &'a [f64], offset: Length<f64>) -> Result<Option<Self>, Never> {
    let (first, tail) = match pattern.split_first() {
      Some(pair) => pair,
      None => return Ok(None),
    };
    let Ok(period) = Self::period(pattern);

    match (period.classify(), offset.0.is_finite()) {
      (core::num::FpCategory::Normal | core::num::FpCategory::Subnormal, true) => {}
      _ => return Ok(None),
    }

    let phase = Self {
      pattern,
      tail,
      ink: Ink::Draw,
      remaining: Length(first - offset.0.rem_euclid(period)),
    };
    phase.align()
  }

  fn period(pattern: &[f64]) -> Result<f64, Never> {
    Ok(match pattern.chunks_exact(2).remainder() {
      [] => pattern.iter().sum::<f64>(),
      _ => 2.0 * pattern.iter().sum::<f64>(),
    })
  }

  fn align(mut self) -> Result<Option<Self>, Never> {
    for _ in self.pattern.iter().chain(self.pattern) {
      match self.remaining.0.partial_cmp(&0.0) {
        Some(Less) => {
          let Ok(()) = self.advance();
        }
        Some(Equal | Greater) => return Ok(Some(self)),
        None => return Ok(None),
      }
    }

    Ok(None)
  }

  fn advance(&mut self) -> Result<(), Never> {
    let next = self
      .tail
      .split_first()
      .or_else(|| self.pattern.split_first());

    match next {
      Some((length, tail)) => {
        self.tail = tail;
        self.remaining.0 += length;
        self.ink = match self.ink {
          Ink::Draw => Ink::Gap,
          Ink::Gap => Ink::Draw,
        };
      }
      None => {}
    }

    Ok(())
  }
}

#[derive(Clone, Copy)]
enum Boundary {
  Continue,
  Close,
}

struct Portion {
  curve: PathSeg,
  parameter: Parameter<f64>,
  remaining: Length<f64>,
  boundary: Boundary,
}

use console_core_curve_geometry::bezier::Parameter;

enum Output {
  Start,
  First,
  Following,
  Replay,
}

struct Dashes<'a> {
  cursor: Cursor,
  initial: Phase<'a>,
  phase: Phase<'a>,
  order: Order,
  output: Output,
  portion: Option<Portion>,
  first: VecDeque<PathEl>,
}

impl Dashes<'_> {
  fn flush(&mut self, boundary: Boundary) -> Result<(), Never> {
    match (boundary, &self.output, self.phase.ink, self.order) {
      (Boundary::Close, Output::First, _, _) => self.first.push_back(PathEl::ClosePath),
      (Boundary::Close, Output::Following, Ink::Draw, Order::JoinEnds) => {
        let _ = self.first.pop_front();
      }
      (Boundary::Continue, _, _, _)
      | (Boundary::Close, Output::Start | Output::Replay, _, _)
      | (Boundary::Close, Output::Following, Ink::Gap, _)
      | (Boundary::Close, Output::Following, Ink::Draw, Order::Stable) => {}
    }

    self.phase = self.initial;
    self.output = Output::Replay;
    Ok(())
  }

  fn input(&mut self, element: PathEl) -> Result<(), Never> {
    let Ok(segment) = self.cursor.observe(Command::from(element));
    let boundary = match element {
      PathEl::MoveTo(_) => return self.flush(Boundary::Continue),
      PathEl::ClosePath => Boundary::Close,
      PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..) => Boundary::Continue,
    };

    match segment.map(PathSeg::from) {
      Some(curve) => {
        self.portion = Some(Portion {
          curve,
          parameter: Parameter(0.0),
          remaining: Length(curve.arclen(DASH_ACCURACY)),
          boundary,
        })
      }
      None => return self.flush(boundary),
    }

    Ok(())
  }

  fn route(&mut self, element: PathEl) -> Result<Option<PathEl>, Never> {
    match (&self.output, self.order) {
      (Output::First, Order::JoinEnds) => {
        self.first.push_back(element);
        Ok(None)
      }
      (Output::First, Order::Stable)
      | (Output::Following | Output::Start | Output::Replay, _) => Ok(Some(element)),
    }
  }

  fn begin(&mut self) -> Result<Option<PathEl>, Never> {
    match (&self.output, &self.portion, self.phase.ink) {
      (Output::Start, Some(part), Ink::Draw) => {
        self.output = Output::First;
        self.route(PathEl::MoveTo(part.curve.start()))
      }
      (Output::Start, Some(_), Ink::Gap) => {
        self.output = Output::Following;
        Ok(None)
      }
      (Output::Start, None, _) | (Output::First | Output::Following | Output::Replay, _, _) => {
        Ok(None)
      }
    }
  }

  fn split(&mut self, mut part: Portion) -> Result<Option<PathEl>, Never> {
    let tail = part.curve.subsegment(part.parameter.0..1.0);
    let t = tail.inv_arclen(self.phase.remaining.0, DASH_ACCURACY);
    let element = match self.phase.ink {
      Ink::Draw => tail.subsegment(0.0..t).as_path_el(),
      Ink::Gap => PathEl::MoveTo(tail.eval(t)),
    };
    part.parameter.0 += t * (1.0 - part.parameter.0);
    part.remaining.0 -= self.phase.remaining.0;
    self.portion = Some(part);
    self.phase.remaining = Length(0.0);
    let Ok(()) = self.phase.advance();
    let result = self.route(element);
    self.output = Output::Following;
    result
  }

  fn finish(&mut self, part: Portion) -> Result<Option<PathEl>, Never> {
    let result = match self.phase.ink {
      Ink::Draw => self.route(part.curve.subsegment(part.parameter.0..1.0).as_path_el()),
      Ink::Gap => Ok(None),
    };
    self.phase.remaining.0 -= part.remaining.0;

    match part.boundary {
      Boundary::Close => {
        let Ok(()) = self.flush(Boundary::Close);
      }
      Boundary::Continue => {}
    }

    result
  }

  fn step(&mut self) -> Result<Option<PathEl>, Never> {
    let part = match self.portion.take() {
      Some(part) => part,
      None => return Ok(None),
    };

    match self.phase.remaining.0.partial_cmp(&part.remaining.0) {
      Some(Less) => self.split(part),
      Some(Equal | Greater) | None => self.finish(part),
    }
  }

  fn replay(&mut self) -> Result<Option<PathEl>, Never> {
    match self.output {
      Output::Replay => match self.first.pop_front() {
        Some(element) => Ok(Some(element)),
        None => {
          self.output = Output::Start;
          Ok(None)
        }
      },
      Output::Start | Output::First | Output::Following => Ok(None),
    }
  }

  fn pending(&mut self) -> Result<Option<PathEl>, Never> {
    for action in [Self::begin, Self::step, Self::step, Self::replay] {
      let Ok(output) = action(self);

      match output {
        Some(element) => return Ok(Some(element)),
        None => {}
      }
    }

    Ok(None)
  }
}

struct DashIterator<'a, T> {
  input: T,
  dashes: Option<Dashes<'a>>,
}

impl<T: Iterator<Item = PathEl>> Iterator for DashIterator<'_, T> {
  type Item = PathEl;

  fn next(&mut self) -> Option<PathEl> {
    let dashes = match &mut self.dashes {
      None => return self.input.next(),
      Some(active) => active,
    };
    let Ok(pending) = dashes.pending();

    match pending {
      Some(output) => return Some(output),
      None => {}
    }

    let Ok(output) = dashes.consume(&mut self.input);
    output
  }
}

impl Dashes<'_> {
  fn consume(&mut self, input: impl Iterator<Item = PathEl>) -> Result<Option<PathEl>, Never> {
    for element in input {
      let Ok(()) = self.input(element);
      let Ok(next) = self.pending();

      match next {
        Some(output) => return Ok(Some(output)),
        None => {}
      }
    }

    Ok(self.first.pop_front())
  }
}

pub(super) fn dash_iter<'a, T: Iterator<Item = PathEl> + 'a>(
  input: T,
  offset: Length<f64>,
  pattern: &'a [f64],
  order: Order,
) -> Result<impl Iterator<Item = PathEl> + 'a, Never> {
  let phase = match pattern.iter().find(|length| **length < 0.0) {
    Some(_negative) => None,
    None => {
      let Ok(start) = Phase::start(pattern, offset);
      start
    }
  };
  Ok(DashIterator {
    input: input.fuse(),
    dashes: phase.map(|initial| Dashes {
      cursor: Cursor::Contour {
        start: Point::ORIGIN,
        last: Point::ORIGIN,
      },
      initial,
      phase: initial,
      order,
      output: Output::Start,
      portion: None,
      first: VecDeque::new(),
    }),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]

  fn invalid_patterns_pass_through_without_replaying() {
    let path = [
      PathEl::MoveTo(Point::ORIGIN),
      PathEl::LineTo(Point::new(1.0, 2.0)),
    ];

    for pattern in [
      [].as_slice(),
      &[0.0, 0.0],
      &[-1.0, 2.0],
      &[f64::INFINITY],
      &[f64::NAN],
    ] {
      let Ok(output) = dash_iter(path.into_iter(), Length(0.0), pattern, Order::JoinEnds);
      assert!(output.eq(path));
    }
  }
}
