//! Combine independent timing policies without allocating a schedule graph.

use crate::{Decision, Driver, Duration, DurationArithmetic, Elapsed, Never, Schedule};

pub trait Cursor: Send + 'static {
  fn advance(&mut self, elapsed: Elapsed) -> Result<Decision, Never>;
}

pub trait Policy: Copy + Send + Sync + 'static {
  type State: Cursor;

  fn begin(self) -> Result<Self::State, Never>;

  fn times(self, maximum: u32) -> Result<Limited<Self>, Never> {
    Ok(Limited(self, maximum))
  }

  #[doc = "Advance both rules on each turn and take the earlier remaining gap."]
  fn union<P: Policy>(self, other: P) -> Result<Combined<Self, P>, Never> {
    Ok(Combined(self, other, Mode::Parallel(Requirement::Either)))
  }

  #[doc = "Require both rules and wait for the later gap."]
  fn intersect<P: Policy>(self, other: P) -> Result<Combined<Self, P>, Never> {
    Ok(Combined(self, other, Mode::Parallel(Requirement::Both)))
  }

  #[doc = "Start the second rule with its own time origin when the first ends."]
  fn and_then<P: Policy>(self, other: P) -> Result<Combined<Self, P>, Never> {
    Ok(Combined(self, other, Mode::First))
  }

  fn intervals(self) -> Result<Delays<Self::State>, Never> {
    let Ok(state) = self.begin();
    Ok(Delays {
      state,
      total: Duration::ZERO,
    })
  }
}

pub struct Delays<S> {
  state: S,
  total: Duration,
}

impl<S: Cursor> Iterator for Delays<S> {
  type Item = Duration;

  fn next(&mut self) -> Option<Duration> {
    let Ok(next) = self.state.advance(Elapsed {
      total: self.total,
      this_try: Duration::ZERO,
    });

    match next {
      Decision::Finished => None,
      Decision::Continue(gap) => {
        self.total = self.total.within_limits_add(gap);
        Some(gap)
      }
    }
  }
}

impl Policy for Schedule {
  type State = Driver;

  fn begin(self) -> Result<Driver, Never> {
    self.driver()
  }
}

impl Cursor for Driver {
  fn advance(&mut self, elapsed: Elapsed) -> Result<Decision, Never> {
    self.next(elapsed)
  }
}

#[derive(Clone, Copy)]
pub struct Recurrences(pub(crate) u32);

impl Policy for Recurrences {
  type State = Self;

  fn begin(self) -> Result<Self, Never> {
    Ok(self)
  }
}

impl Cursor for Recurrences {
  fn advance(&mut self, _elapsed: Elapsed) -> Result<Decision, Never> {
    match self.0.checked_sub(1) {
      Some(left) => {
        self.0 = left;
        Ok(Decision::Continue(Duration::ZERO))
      }
      None => Ok(Decision::Finished),
    }
  }
}

#[derive(Clone, Copy)]
pub struct Limited<T>(T, u32);

impl<P: Policy> Policy for Limited<P> {
  type State = Limited<P::State>;

  fn begin(self) -> Result<Self::State, Never> {
    let Ok(state) = self.0.begin();
    Ok(Limited(state, self.1))
  }
}

impl<S: Cursor> Cursor for Limited<S> {
  fn advance(&mut self, elapsed: Elapsed) -> Result<Decision, Never> {
    match self.1.checked_sub(1) {
      Some(left) => {
        self.1 = left;
        self.0.advance(elapsed)
      }
      None => Ok(Decision::Finished),
    }
  }
}

#[derive(Clone, Copy)]
enum Mode {
  Parallel(Requirement),
  First,
  Second(Duration),
}

#[derive(Clone, Copy)]
enum Requirement {
  Either,
  Both,
}

impl Requirement {
  fn combine(self, decisions: (Decision, Decision)) -> Result<Decision, Never> {
    use Decision::{Continue, Finished};
    Ok(match (self, decisions) {
      (Self::Either, (Continue(x), Continue(y))) => Continue(x.min(y)),
      (Self::Either, (Finished, next) | (next, Finished)) => next,
      (Self::Both, (Continue(x), Continue(y))) => Continue(x.max(y)),
      (Self::Both, (Finished, _) | (_, Finished)) => Finished,
    })
  }
}

#[derive(Clone, Copy)]
pub struct Combined<L, R>(L, R, Mode);

impl<L: Policy, R: Policy> Policy for Combined<L, R> {
  type State = Combined<L::State, R::State>;

  fn begin(self) -> Result<Self::State, Never> {
    let Ok(left) = self.0.begin();
    let Ok(right) = self.1.begin();
    Ok(Combined(left, right, self.2))
  }
}

impl<L: Cursor, R: Cursor> Cursor for Combined<L, R> {
  fn advance(&mut self, elapsed: Elapsed) -> Result<Decision, Never> {
    match self.2 {
      Mode::Second(start) => self.1.advance(Elapsed {
        total: elapsed.total.within_limits_subtract(start),
        ..elapsed
      }),
      Mode::First => {
        let Ok(first) = self.0.advance(elapsed);

        match first {
          Decision::Continue(_) => Ok(first),
          Decision::Finished => {
            self.2 = Mode::Second(elapsed.total);
            self.1.advance(Elapsed {
              total: Duration::ZERO,
              this_try: Duration::ZERO,
            })
          }
        }
      }
      Mode::Parallel(requirement) => {
        let Ok(a) = self.0.advance(elapsed);
        let Ok(b) = self.1.advance(elapsed);
        requirement.combine((a, b))
      }
    }
  }
}
