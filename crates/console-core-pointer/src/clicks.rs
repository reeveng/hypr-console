//! Recognize a pair of presses, a drag, or a held click at integer pixel
//! positions. The caller supplies the timestamps and thresholds.
//! Dragging begins immediately on a double click or after moving past the slop.

use console_core_time::DurationArithmetic;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClickThresholds {
  pub slop: u32,
  pub repeat_within: Duration,
  pub hold_after: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
  Single,
  Double,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickMotion {
  Still,
  Dragged,
}

#[derive(Clone, Copy)]
struct Press {
  at: (i32, i32),
  when: Duration,
}

#[derive(Clone, Copy)]
enum Phase {
  Idle,
  Released(Press),
  Pressed(Press),
  Dragging,
}

enum Request {
  Down(Press, ClickThresholds),
  Move((i32, i32), u32),
  Up(Duration, Duration),
  Cancel,
}

struct Held((i32, i32));

impl EffectDependencies for Held {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

type Turn = SingleTransition<Phase, Held>;

#[doc = "Owner = Click tracker"]
#[doc = "Lifetime = 1 click sequence ending on cancellation or replacement"]
#[doc = "Cost = 1 held position at most per event"]
#[doc = "Failure = A drag suppresses the hold action."]
#[doc = "Recovery = Down starts the next press and cancel clears click history."]
#[doc = "Late events = An up without a pending press emits nothing."]
#[doc = "Authorize Initialize by click tracker -> none"]
#[doc = "Authorize Down by pointer source -> none"]
#[doc = "Authorize Move by pointer source -> none"]
#[doc = "Authorize Cancel by pointer source -> none"]
#[doc = "Authorize Up by pointer source -> Held"]
impl SingleEffectMachine for Phase {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Held;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn, Never> {
    Self::Idle.silent()
  }

  fn handle(state: Self, request: Request) -> Result<Turn, Never> {
    match request {
      Request::Down(press, thresholds) => state.down(press, thresholds),
      Request::Move(at, slop) => state.moved(at, slop),
      Request::Up(when, hold_after) => state.up(when, hold_after),
      Request::Cancel => Self::Idle.silent(),
    }
  }
}

impl Press {
  fn distance(self, at: (i32, i32)) -> Result<u32, Never> {
    Ok(self.at.0.abs_diff(at.0).max(self.at.1.abs_diff(at.1)))
  }
}

impl Phase {
  fn silent(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: None,
    })
  }

  fn down(self, press: Press, thresholds: ClickThresholds) -> Result<Turn, Never> {
    let previous = match self {
      Self::Released(previous) | Self::Pressed(previous) => previous,
      Self::Idle | Self::Dragging => return Self::Pressed(press).silent(),
    };
    let Ok(distance) = previous.distance(press.at);
    let elapsed = press.when.within_limits_subtract(previous.when);

    let within = thresholds
      .slop
      .checked_sub(distance)
      .zip(thresholds.repeat_within.checked_sub(elapsed));

    match within {
      Some(_) => Self::Dragging.silent(),
      None => Self::Pressed(press).silent(),
    }
  }

  fn moved(self, at: (i32, i32), slop: u32) -> Result<Turn, Never> {
    match self {
      Self::Pressed(press) => {
        let Ok(distance) = press.distance(at);

        match slop.checked_sub(distance) {
          None => Self::Dragging.silent(),
          Some(_) => self.silent(),
        }
      }
      Self::Idle | Self::Released(_) | Self::Dragging => self.silent(),
    }
  }

  fn up(self, when: Duration, hold_after: Duration) -> Result<Turn, Never> {
    match self {
      Self::Pressed(press) => match when
        .within_limits_subtract(press.when)
        .checked_sub(hold_after)
      {
        None => Self::Released(press).silent(),
        Some(_) => Ok(Turn {
          state: Self::Idle,
          effect: Some(Held(press.at)),
        }),
      },
      Self::Dragging => Self::Idle.silent(),
      Self::Idle | Self::Released(_) => self.silent(),
    }
  }
}

pub struct ClickRecognizer {
  thresholds: ClickThresholds,
  phase: Phase,
}

impl ClickRecognizer {
  pub const fn new(thresholds: ClickThresholds) -> Result<Self, Never> {
    Ok(Self {
      thresholds,
      phase: Phase::Idle,
    })
  }

  pub fn pressed(&mut self, at: (i32, i32), when: Duration) -> Result<Click, Never> {
    let Ok(_) = self
      .phase
      .observe(Request::Down(Press { at, when }, self.thresholds));
    Ok(match self.phase {
      Phase::Dragging => Click::Double,
      Phase::Pressed(_) | Phase::Idle | Phase::Released(_) => Click::Single,
    })
  }

  pub fn moved(&mut self, at: (i32, i32)) -> Result<ClickMotion, Never> {
    let Ok(_) = self.phase.observe(Request::Move(at, self.thresholds.slop));
    Ok(match self.phase {
      Phase::Dragging => ClickMotion::Dragged,
      Phase::Idle | Phase::Released(_) | Phase::Pressed(_) => ClickMotion::Still,
    })
  }

  pub fn released(&mut self, when: Duration) -> Result<Option<(i32, i32)>, Never> {
    let Ok(held) = self
      .phase
      .observe(Request::Up(when, self.thresholds.hold_after));
    Ok(held.map(|Held(at)| at))
  }

  pub fn cancel(&mut self) -> Result<(), Never> {
    let Ok(_) = self.phase.observe(Request::Cancel);
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const AT: (i32, i32) = (100, 100);
  const THRESHOLDS: ClickThresholds = ClickThresholds {
    slop: 4,
    repeat_within: Duration::from_millis(500),
    hold_after: Duration::from_millis(650),
  };

  #[test]
  fn dragging_past_the_boundary_or_cancelling_clears_the_pair() {
    let Ok(mut clicks) = ClickRecognizer::new(THRESHOLDS);
    assert_eq!(clicks.pressed(AT, Duration::ZERO), Ok(Click::Single));
    assert_eq!(clicks.moved((105, 100)), Ok(ClickMotion::Dragged));
    assert_eq!(clicks.moved(AT), Ok(ClickMotion::Dragged));
    assert_eq!(clicks.released(Duration::ZERO), Ok(None));
    assert_eq!(clicks.pressed(AT, Duration::ZERO), Ok(Click::Single));
    assert_eq!(clicks.released(Duration::ZERO), Ok(None));
    assert_eq!(clicks.cancel(), Ok(()));
    assert_eq!(clicks.pressed(AT, Duration::ZERO), Ok(Click::Single));
  }

  #[test]
  fn duplicate_lifts_preserve_a_click_but_a_late_press_starts_over() {
    let Ok(mut clicks) = ClickRecognizer::new(THRESHOLDS);
    assert_eq!(clicks.pressed(AT, Duration::ZERO), Ok(Click::Single));
    assert_eq!(clicks.released(Duration::ZERO), Ok(None));
    assert_eq!(clicks.released(Duration::ZERO), Ok(None));
    assert_eq!(
      clicks.pressed(AT, THRESHOLDS.repeat_within),
      Ok(Click::Double)
    );
    assert_eq!(
      clicks.pressed(AT, THRESHOLDS.repeat_within),
      Ok(Click::Single)
    );
    assert_eq!(
      clicks.pressed(AT, Duration::from_millis(1001)),
      Ok(Click::Single)
    );
  }

  #[test]
  fn a_nearby_second_press_counts_as_double_then_drag() {
    let Ok(mut clicks) = ClickRecognizer::new(THRESHOLDS);

    assert_eq!(clicks.pressed(AT, Duration::ZERO), Ok(Click::Single));
    assert_eq!(clicks.released(Duration::from_millis(30)), Ok(None));
    assert_eq!(
      clicks.pressed((104, 104), THRESHOLDS.repeat_within),
      Ok(Click::Double)
    );
    assert_eq!(clicks.moved(AT), Ok(ClickMotion::Dragged));
    assert_eq!(clicks.released(Duration::from_secs(2)), Ok(None));
  }

  #[test]
  fn a_stationary_hold_is_returned_on_release_unless_cancelled() {
    let Ok(mut clicks) = ClickRecognizer::new(THRESHOLDS);

    assert_eq!(clicks.pressed(AT, Duration::ZERO), Ok(Click::Single));
    assert_eq!(clicks.moved((103, 96)), Ok(ClickMotion::Still));
    assert_eq!(clicks.released(THRESHOLDS.hold_after), Ok(Some(AT)));
    assert_eq!(
      clicks.pressed(AT, Duration::from_secs(1)),
      Ok(Click::Single)
    );
    assert_eq!(clicks.cancel(), Ok(()));
    assert_eq!(clicks.released(Duration::from_secs(2)), Ok(None));
  }
}
