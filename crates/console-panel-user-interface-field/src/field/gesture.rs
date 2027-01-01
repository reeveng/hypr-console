//! Map pointer gestures to text selection.

use console_core_time::ElapsedTime;
use console_operating_system_waiting::clock::Instant;

use console_core_geometry::Point;
use console_core_never::Never;
use console_core_pointer::{Click, ClickMotion, ClickRecognizer, ClickThresholds};
use console_core_time::Duration;

const THRESHOLDS: ClickThresholds = ClickThresholds {
  slop: 4,
  repeat_within: Duration::from_millis(500),
  hold_after: Duration::from_millis(650),
};

pub struct Gesture {
  clicks: ClickRecognizer,
  origin: Option<Instant>,
}

impl Default for Gesture {
  fn default() -> Self {
    let Ok(clicks) = ClickRecognizer::new(THRESHOLDS);

    Self {
      clicks,
      origin: None,
    }
  }
}

#[derive(Clone, Copy)]
pub enum Selection {
  Place,
  Word,
  Extend,
}

impl Gesture {
  pub fn pressed(&mut self, at: Point<i32>, when: Instant) -> Result<Selection, Never> {
    let origin = *self.origin.get_or_insert(when);
    let Ok(click) = self
      .clicks
      .pressed((at.x, at.y), when.time_since_or_zero(origin));

    Ok(match click {
      Click::Single => Selection::Place,
      Click::Double => Selection::Word,
    })
  }

  pub fn moved(&mut self, at: Point<i32>) -> Result<Option<Selection>, Never> {
    let Ok(motion) = self.clicks.moved((at.x, at.y));

    Ok(match motion {
      ClickMotion::Still => None,
      ClickMotion::Dragged => Some(Selection::Extend),
    })
  }

  pub fn released(&mut self, when: Instant) -> Result<Option<Point<i32>>, Never> {
    let origin = match self.origin {
      Some(origin) => origin,
      None => return Ok(None),
    };
    let Ok(held) = self.clicks.released(when.time_since_or_zero(origin));

    Ok(held.map(Point::from))
  }

  pub fn cancel(&mut self) -> Result<(), Never> {
    self.origin = None;
    self.clicks.cancel()
  }
}
