//! The value a control lands on, remembered from where the gesture opened.
//!
//! A slider answers a press with the step it stands on. That answer used to be
//! thrown away: the panel subtracted the step it had been on and handed the
//! difference to whoever owns the level, so the press was the action. A second
//! press, a rocker and a repeat each invented the value again, and nothing
//! remembered the step the gesture opened on, so nothing could put it back.
//!
//! The arguments are the value. A gesture opens on the step it found, a press
//! moves the arguments, and what is asked for is the difference between the
//! arguments now and the arguments last asked for. Cancelling a gesture that
//! is still running asks for the step it opened on. Once the finger is up the
//! arguments stay, and a further press edits them, until some other action
//! takes the row. At either end the press is refused, and the sentence is the
//! reason.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use std::num::NonZeroU32;

pub const AS_FAR_AS_IT_GOES: &str = "as far as it goes";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
  least: u32,
  most: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
  Less,
  More,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arguments {
  pub at: u32,
  pub step: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
  For(Arguments),
  Refused(&'static str),
  Unmoved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Adjustment {
  Running { started: u32, at: u32 },
  Kept { at: u32 },
}

impl Range {
  pub fn through(most: NonZeroU32) -> Result<Range, Never> {
    Ok(Range {
      least: 0,
      most: most.get(),
    })
  }

  pub fn new(bounds: std::ops::RangeInclusive<u32>) -> Result<Range, Never> {
    let (least, most) = bounds.into_inner();

    Ok(match least.cmp(&most) {
      std::cmp::Ordering::Greater => Range {
        least: most,
        most: least,
      },
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => Range { least, most },
    })
  }

  fn hold(self, at: u32) -> Result<u32, Never> {
    Ok(at.clamp(self.least, self.most))
  }

  pub fn toward(self, at: u32, way: Way) -> Result<u32, Never> {
    let Ok(held) = self.hold(at);

    Ok(match way {
      Way::Less => held.within_limits_subtract(1).max(self.least),
      Way::More => held.within_limits_add(1).min(self.most),
    })
  }
}

impl Adjustment {
  pub fn running(at: u32) -> Result<Adjustment, Never> {
    Ok(Adjustment::Running { started: at, at })
  }

  pub fn kept(at: u32) -> Result<Adjustment, Never> {
    Ok(Adjustment::Kept { at })
  }

  pub fn at(self) -> Result<u32, Never> {
    Ok(match self {
      Adjustment::Running { at, .. } => at,
      Adjustment::Kept { at } => at,
    })
  }

  pub fn keep(self) -> Result<Adjustment, Never> {
    let Ok(at) = self.at();

    Adjustment::kept(at)
  }

  pub fn step(self, range: Range, way: Way) -> Result<(Adjustment, Asked), Never> {
    let Ok(from) = self.at();
    let Ok(toward) = range.toward(from, way);

    match Equality::from(toward == from) {
      Equality::Equal => Ok((self, Asked::Refused(AS_FAR_AS_IT_GOES))),
      Equality::Unequal => self.place(range, toward),
    }
  }

  pub fn place(self, range: Range, at: u32) -> Result<(Adjustment, Asked), Never> {
    let Ok(held) = range.hold(at);
    let Ok(from) = self.at();
    let change = Change { from, to: held };
    let next = match self {
      Adjustment::Running { started, .. } => Adjustment::Running { started, at: held },
      Adjustment::Kept { .. } => Adjustment::Kept { at: held },
    };
    let Ok(asked) = change.answer();

    Ok((next, asked))
  }

  pub fn restore(self) -> Result<Option<(Adjustment, Arguments)>, Never> {
    Ok(match self {
      Adjustment::Running { started, at } => {
        let Ok(step) = Change {
          from: at,
          to: started,
        }
        .step();

        Some((
          Adjustment::Kept { at: started },
          Arguments { at: started, step },
        ))
      }
      Adjustment::Kept { .. } => None,
    })
  }
}

struct Change {
  from: u32,
  to: u32,
}

impl Change {
  fn step(&self) -> Result<i32, Never> {
    let Ok(start) = console_core_number_conversion::fitted::<u32, i32>(self.from);
    let Ok(end) = console_core_number_conversion::fitted::<u32, i32>(self.to);

    Ok(end.within_limits_subtract(start))
  }

  fn answer(&self) -> Result<Asked, Never> {
    Ok(match Equality::from(self.from == self.to) {
      Equality::Equal => Asked::Unmoved,
      Equality::Unequal => {
        let Ok(step) = self.step();

        Asked::For(Arguments { at: self.to, step })
      }
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  fn ten() -> Result<Range, Never> {
    Range::through(NonZeroU32::MIN.within_limits_add(9))
  }

  #[test]
  fn a_step_asks_for_the_difference_and_the_end_refuses() {
    let Ok(range) = ten();
    let Ok(open) = Adjustment::kept(4);
    let Ok((moved, asked)) = open.step(range, Way::More);
    let Ok((again, refused)) = moved.step(range, Way::Less);
    let Ok(end) = Adjustment::kept(10);
    let Ok((stayed, why)) = end.step(range, Way::More);

    assert_eq!(asked, Asked::For(Arguments { at: 5, step: 1 }));
    assert_eq!(refused, Asked::For(Arguments { at: 4, step: -1 }));
    assert_eq!(again.at(), Ok(4));
    assert_eq!(why, Asked::Refused(AS_FAR_AS_IT_GOES));
    assert_eq!(stayed.at(), Ok(10));
  }

  #[test]
  fn cancelling_a_running_gesture_asks_for_the_step_it_opened_on() {
    let Ok(range) = ten();
    let Ok(open) = Adjustment::running(2);
    let Ok((moved, _)) = open.place(range, 5);
    let Ok((further, _)) = moved.place(range, 10);
    let Ok(restored) = further.restore();
    let Ok(kept) = further.keep();
    let Ok(left) = kept.restore();

    assert_eq!(
      restored,
      Some((Adjustment::Kept { at: 2 }, Arguments { at: 2, step: -8 }))
    );
    assert_eq!(left, None);
  }

  #[test]
  fn a_place_that_lands_where_it_stands_asks_for_nothing() {
    let Ok(range) = ten();
    let Ok(open) = Adjustment::running(4);
    let Ok((same, asked)) = open.place(range, 4);

    assert_eq!(asked, Asked::Unmoved);
    assert_eq!(same, open);
  }
}
