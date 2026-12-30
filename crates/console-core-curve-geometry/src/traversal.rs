//! Each command advances a contour and emits at most one segment.
//! Closing returns to the start, emitting a line only for an open gap.
//! If the initial move is omitted, the first endpoint also starts the contour.
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub enum Cursor<P> {
  #[default]
  Empty,
  Contour {
    start: P,
    last: P,
  },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command<P> {
  MoveTo(P),
  LineTo(P),
  QuadTo(P, P),
  CurveTo(P, P, P),
  ClosePath,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment<P> {
  Line([P; 2]),
  Quad([P; 3]),
  Cubic([P; 4]),
}

impl<P> EffectDependencies for Segment<P> {
  fn services(&self) -> Result<&'static [Service], Never> {
    match self {
      Self::Line(_) | Self::Quad(_) | Self::Cubic(_) => Ok(&[]),
    }
  }
}

type Step<P> = SingleTransition<Cursor<P>, Segment<P>>;

#[doc = "Owner = The path iterator owns the current contour endpoints."]
#[doc = "Lifetime = 1 contour until the next move or end of iteration"]
#[doc = "Cost = 1 segment with at most four points per command"]
#[doc = "Failure = An empty or already closed contour needs no closing edge."]
#[doc = "Recovery = Restore endpoints without replaying the previous segment."]
#[doc = "Late events = Path commands are consumed in order and have no replies."]
#[doc = "Authorize Initialize by path iterator -> none"]
#[doc = "Authorize MoveTo by path iterator -> none"]
#[doc = "Authorize LineTo by path iterator -> Line"]
#[doc = "Authorize QuadTo by path iterator -> Quad"]
#[doc = "Authorize CurveTo by path iterator -> Cubic"]
#[doc = "Authorize ClosePath by path iterator -> Line"]
impl<P: Copy + PartialEq> SingleEffectMachine for Cursor<P> {
  type Input = ();
  type State = Self;
  type Request = Command<P>;
  type Effect = Segment<P>;

  fn initialize(_: &(), previous: Option<Self>) -> Result<Step<P>, Never> {
    let state = match previous {
      Some(cursor) => cursor,
      None => Self::Empty,
    };

    Ok(Step {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, request: Command<P>) -> Result<Step<P>, Never> {
    match request {
      Command::MoveTo(start) => Ok(Step {
        state: Self::Contour { start, last: start },
        effect: None,
      }),
      Command::ClosePath => state.close(),
      Command::LineTo(end) => state.draw(end, |p| Segment::Line([p, end])),
      Command::QuadTo(a, end) => state.draw(end, |p| Segment::Quad([p, a, end])),
      Command::CurveTo(a, b, end) => state.draw(end, |p| Segment::Cubic([p, a, b, end])),
    }
  }
}

impl<P: Copy + PartialEq> Cursor<P> {
  fn draw(self, end: P, segment: impl FnOnce(P) -> Segment<P>) -> Result<Step<P>, Never> {
    let (start, from) = match self {
      Self::Empty => (end, end),
      Self::Contour { start, last } => (start, last),
    };

    Ok(Step {
      state: Self::Contour { start, last: end },
      effect: Some(segment(from)),
    })
  }

  fn close(self) -> Result<Step<P>, Never> {
    match self {
      Self::Empty => Ok(Step {
        state: self,
        effect: None,
      }),
      Self::Contour { start, last } => Ok(Step {
        state: Self::Contour { start, last: start },
        effect: (last != start).then_some(Segment::Line([last, start])),
      }),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_close_is_silent_until_there_is_a_gap() {
    let mut cursor = Cursor::Empty;
    assert_eq!(cursor.observe(Command::ClosePath), Ok(None));
    assert_eq!(cursor.observe(Command::MoveTo(1)), Ok(None));
    assert_eq!(
      cursor.observe(Command::LineTo(2)),
      Ok(Some(Segment::Line([1, 2])))
    );
    assert_eq!(
      cursor.observe(Command::ClosePath),
      Ok(Some(Segment::Line([2, 1])))
    );
    assert_eq!(cursor.observe(Command::ClosePath), Ok(None));
    assert_eq!(cursor, Cursor::Contour { start: 1, last: 1 });
  }

  #[test]
  fn moves_replace_the_contour_and_controls_do_not_change_the_origin() {
    let mut cursor = Cursor::Empty;
    assert_eq!(cursor.observe(Command::MoveTo(1)), Ok(None));
    assert_eq!(cursor.observe(Command::MoveTo(2)), Ok(None));
    assert_eq!(
      cursor.observe(Command::QuadTo(3, 4)),
      Ok(Some(Segment::Quad([2, 3, 4])))
    );
    assert_eq!(
      cursor.observe(Command::CurveTo(5, 6, 7)),
      Ok(Some(Segment::Cubic([4, 5, 6, 7])))
    );
    assert_eq!(
      cursor.observe(Command::ClosePath),
      Ok(Some(Segment::Line([7, 2])))
    );
  }
}
