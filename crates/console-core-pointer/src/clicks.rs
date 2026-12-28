//! Recognize a pair of presses, a drag, or a held click at integer pixel
//! positions. The caller supplies the timestamps and thresholds.

use console_core_time::DurationArithmetic;
use core::cmp::Ordering;

use console_core_state_machine::Never;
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

enum Phase {
  Released { previous: Option<Press> },
  Pressed(Press),
  Dragging,
}

pub struct ClickRecognizer {
  thresholds: ClickThresholds,
  phase: Phase,
}

impl ClickRecognizer {
  pub const fn new(thresholds: ClickThresholds) -> Result<Self, Never> {
    Ok(Self {
      thresholds,
      phase: Phase::Released { previous: None },
    })
  }

  pub fn pressed(&mut self, at: (i32, i32), when: Duration) -> Result<Click, Never> {
    let press = Press { at, when };
    let Ok(repeated) = self.pressed_repeated(at, when);
    self.phase = match repeated {
      Click::Single => Phase::Pressed(press),
      Click::Double => Phase::Dragging,
    };

    Ok(repeated)
  }

  fn pressed_repeated(&mut self, at: (i32, i32), when: Duration) -> Result<Click, Never> {
    Ok(match self.phase {
      Phase::Released {
        previous: Some(previous),
      }
      | Phase::Pressed(previous) => {
        let nearby = previous
          .at
          .0
          .abs_diff(at.0)
          .max(previous.at.1.abs_diff(at.1));
        let since = when.within_limits_subtract(previous.when);

        match (
          nearby.cmp(&self.thresholds.slop),
          since.cmp(&self.thresholds.repeat_within),
        ) {
          (Ordering::Less | Ordering::Equal, Ordering::Less | Ordering::Equal) => Click::Double,
          (Ordering::Greater, _) | (_, Ordering::Greater) => Click::Single,
        }
      }
      Phase::Released { previous: None } | Phase::Dragging => Click::Single,
    })
  }

  pub fn moved(&mut self, at: (i32, i32)) -> Result<ClickMotion, Never> {
    Ok(match self.phase {
      Phase::Released { .. } => ClickMotion::Still,
      Phase::Dragging => ClickMotion::Dragged,
      Phase::Pressed(press) => {
        let moved = press.at.0.abs_diff(at.0).max(press.at.1.abs_diff(at.1));

        match moved.cmp(&self.thresholds.slop) {
          Ordering::Greater => {
            self.phase = Phase::Dragging;
            ClickMotion::Dragged
          }
          Ordering::Less | Ordering::Equal => ClickMotion::Still,
        }
      }
    })
  }

  pub fn released(&mut self, when: Duration) -> Result<Option<(i32, i32)>, Never> {
    Ok(match self.phase {
      Phase::Pressed(press) => {
        let elapsed = when.within_limits_subtract(press.when);

        match elapsed.cmp(&self.thresholds.hold_after) {
          Ordering::Less => {
            self.phase = Phase::Released {
              previous: Some(press),
            };
            None
          }
          Ordering::Equal | Ordering::Greater => {
            self.phase = Phase::Released { previous: None };
            Some(press.at)
          }
        }
      }
      Phase::Dragging => {
        self.phase = Phase::Released { previous: None };
        None
      }
      Phase::Released { .. } => None,
    })
  }

  pub fn cancel(&mut self) -> Result<(), Never> {
    self.phase = Phase::Released { previous: None };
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
