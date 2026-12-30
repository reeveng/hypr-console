//! Preserve the subpixel part of wheel motion across input turns.

use console_core_never::Never;
use console_core_number_conversion::toward_zero_i32;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};

pub struct Wheel;

#[derive(Clone, Copy, Default)]
pub struct Position(Offset);

#[derive(Clone, Copy, Default)]
enum Offset {
  #[default]
  Ready,
  BetweenPixels {
    at: i32,
    fraction: LogicalPixels,
  },
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "wheel input distances are in logical pixels"
  )
)]
#[derive(Clone, Copy)]
pub struct LogicalPixels(pub f64);

impl Position {
  fn remainder(self, at: i32) -> Result<LogicalPixels, Never> {
    Ok(match self.0 {
      Offset::Ready => LogicalPixels(0.0),
      Offset::BetweenPixels {
        at: previous,
        fraction,
      } => match previous.cmp(&at) {
        core::cmp::Ordering::Equal => fraction,
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => LogicalPixels(0.0),
      },
    })
  }
}

pub struct Motion {
  pub at: i32,
  pub by: LogicalPixels,
  pub limit: i32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ScrollTo(pub i32);

impl EffectDependencies for ScrollTo {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

#[doc = "Owner = Scrollable view"]
#[doc = "Lifetime = 1 scroll position"]
#[doc = "Cost = 1 fractional offset per view"]
#[doc = "Failure = Ignore nonfinite wheel input."]
#[doc = "Recovery = Clamp to the visible range and restart the fraction after external movement."]
#[doc = "Late events = Only reuse the fraction when the view is still at its recorded offset."]
#[doc = "Authorize Initialize by view host -> none"]
#[doc = "Authorize Motion by pointer dispatcher -> ScrollTo"]
impl SingleEffectMachine for Wheel {
  type Input = ();
  type State = Position;
  type Request = Motion;
  type Effect = ScrollTo;

  fn initialize(
    (): &(),
    _previous: Option<Position>,
  ) -> Result<SingleTransition<Position, ScrollTo>, Never> {
    Ok(SingleTransition {
      state: Position::default(),
      effect: None,
    })
  }

  fn handle(
    state: Position,
    Motion {
      at,
      by: LogicalPixels(by),
      limit,
    }: Motion,
  ) -> Result<SingleTransition<Position, ScrollTo>, Never> {
    match by.classify() {
      ::core::num::FpCategory::Normal
      | ::core::num::FpCategory::Subnormal
      | ::core::num::FpCategory::Zero => {}
      ::core::num::FpCategory::Nan | ::core::num::FpCategory::Infinite => {
        return Ok(SingleTransition {
          state,
          effect: None,
        });
      }
    }

    let Ok(LogicalPixels(fraction)) = state.remainder(at);
    let next = (f64::from(at) + (fraction + by))
      .max(0.0)
      .min(f64::from(limit.max(0)));
    let Ok(y) = toward_zero_i32(next);

    Ok(SingleTransition {
      state: Position(Offset::BetweenPixels {
        at: y,
        fraction: LogicalPixels(next - f64::from(y)),
      }),
      effect: (y != at).then_some(ScrollTo(y)),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn small_movements_accumulate_and_reverse() {
    let Ok(first) = Wheel::handle(
      Position::default(),
      Motion {
        at: 5,
        by: LogicalPixels(0.75),
        limit: 10,
      },
    );
    assert_eq!(first.effect, None);

    let Ok(second) = Wheel::handle(
      first.state,
      Motion {
        at: 5,
        by: LogicalPixels(0.75),
        limit: 10,
      },
    );
    assert_eq!(second.effect, Some(ScrollTo(6)));

    let Ok(back) = Wheel::handle(
      second.state,
      Motion {
        at: 6,
        by: LogicalPixels(-0.75),
        limit: 10,
      },
    );
    assert_eq!(back.effect, Some(ScrollTo(5)));
  }

  #[test]
  fn the_end_does_not_keep_overscroll_to_pay_back() {
    let Ok(end) = Wheel::handle(
      Position::default(),
      Motion {
        at: 10,
        by: LogicalPixels(9.0),
        limit: 10,
      },
    );
    assert_eq!(end.effect, None);

    let Ok(back) = Wheel::handle(
      end.state,
      Motion {
        at: 10,
        by: LogicalPixels(-1.0),
        limit: 10,
      },
    );
    assert_eq!(back.effect, Some(ScrollTo(9)));
  }
}
