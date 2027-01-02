//! Per-device motion. Keep fractional pixels until the next report, but send
//! both the full precision delta and the raw counts to relative-pointer clients.

use console_compositor_core::input::RelativeMotion;
use console_core_arithmetic::checked_in;
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_number_conversion::{fitted, toward_zero_i32};
use console_core_time::{Duration, ElapsedTime};
use console_device_preferences::input::{Acceleration, Pointer};

#[derive(Default)]
pub(super) struct Motion {
  previous: Option<Sample>,
  remainder: Point<f64>,
}

struct Sample {
  time: Duration,
  velocity: CountsPerMillisecond,
  preferences: Pointer,
}

struct CountsPerMillisecond(f64);

impl Motion {
  #[doc = "Smooth only the speed estimate. No report waits for another sample."]
  fn velocity(
    &mut self,
    delta: Point<f64>,
    now: Duration,
    preferences: Pointer,
  ) -> Result<CountsPerMillisecond, Never> {
    let (interval, last) = match self.previous.take() {
      Some(sample) if sample.preferences == preferences => {
        let span = now.time_since_or_zero(sample.time);

        match checked_in(span, ..Duration::from_millis(80)) {
          Ok(recent) => (
            (recent.as_secs_f64() * 1000.0).max(0.5),
            Some(sample.velocity),
          ),
          Err(_pause) => (8.0, None),
        }
      }
      Some(_) | None => {
        self.remainder = Point::default();
        (8.0, None)
      }
    };
    let speed = delta.x.hypot(delta.y) / interval;
    let velocity = match last {
      Some(CountsPerMillisecond(before)) => before + (speed - before) * (interval / 8.0).min(1.0),
      None => speed,
    };
    self.previous = Some(Sample {
      time: now,
      velocity: CountsPerMillisecond(velocity),
      preferences,
    });
    Ok(CountsPerMillisecond(velocity))
  }

  #[doc = "Slow adjustments stay near one pixel per count at maximum sensitivity. Sweeps approach the upper gain continuously."]
  pub(super) fn translate(
    &mut self,
    raw: Point<i32>,
    units: Point<f64>,
    now: Duration,
    preferences: Pointer,
  ) -> Result<(Point<i32>, RelativeMotion), Never> {
    let unaccelerated = Point {
      x: f64::from(raw.x),
      y: f64::from(raw.y),
    };
    let normalized = Point {
      x: unaccelerated.x * units.x,
      y: unaccelerated.y * units.y,
    };
    let Ok(sensitivity) = preferences.speed.sensitivity();
    let Ok(CountsPerMillisecond(velocity)) = self.velocity(normalized, now, preferences);
    let gain = match preferences.acceleration {
      Acceleration::Flat => sensitivity.exp2(),
      Acceleration::Default | Acceleration::Adaptive => {
        let low = 0.65 + 0.35 * sensitivity;
        let high = 2.5 + 1.5 * sensitivity;
        let ramp = velocity * velocity;
        low + (high - low) * ramp / (1.0 + ramp)
      }
    };
    let delta = Point {
      x: normalized.x * gain,
      y: normalized.y * gain,
    };
    let Ok(movement) = self.pixels(delta);
    let Ok(microseconds) = fitted(now.as_micros());
    Ok((
      movement,
      RelativeMotion {
        microseconds,
        delta,
        unaccelerated,
      },
    ))
  }

  fn pixels(&mut self, delta: Point<f64>) -> Result<Point<i32>, Never> {
    let limit = |value: f64| value.clamp(f64::from(i32::MIN), f64::from(i32::MAX));
    let horizontal = limit(delta.x + self.remainder.x);
    let vertical = limit(delta.y + self.remainder.y);
    let Ok(x) = toward_zero_i32(horizontal);
    let Ok(y) = toward_zero_i32(vertical);
    self.remainder = Point {
      x: horizontal - f64::from(x),
      y: vertical - f64::from(y),
    };
    Ok(Point { x, y })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_device_preferences::input::{InvalidSpeed, Speed};

  const UNIT: Point<f64> = Point { x: 1.0, y: 1.0 };

  #[test]
  fn flat_motion_keeps_fractions_raw_counts_and_live_speed_changes() -> Result<(), InvalidSpeed> {
    let mut motion = Motion::default();
    let speed = Speed::new(-100)?;
    let mut preferences = Pointer {
      speed,
      acceleration: Acceleration::Flat,
    };
    let raw = Point { x: -1, y: 1 };

    for (ms, expected) in [(0, Point::default()), (1, raw), (2, Point::default())] {
      let Ok((pixels, relative)) =
        motion.translate(raw, UNIT, Duration::from_millis(ms), preferences);
      assert_eq!(pixels, expected);
      assert_eq!(relative.delta, Point { x: -0.5, y: 0.5 });
      assert_eq!(relative.unaccelerated, Point { x: -1.0, y: 1.0 });
    }

    let faster = Speed::new(100)?;
    preferences.speed = faster;
    let Ok((pixels, relative)) = motion.translate(
      Point { x: 1, y: -1 },
      UNIT,
      Duration::from_millis(3),
      preferences,
    );
    assert_eq!(pixels, Point { x: 2, y: -2 });
    assert_eq!(relative.microseconds, 3000);
    Ok(())
  }

  #[test]
  fn adaptive_motion_uses_velocity_and_recovers_precision_after_a_pause()
  -> Result<(), InvalidSpeed> {
    let speed = Speed::new(100)?;
    let preferences = Pointer {
      speed,
      acceleration: Acceleration::Adaptive,
    };
    let mut motion = Motion::default();
    let mut sample = |millis, distance| {
      let Ok((_, relative)) = motion.translate(
        Point { x: distance, y: 0 },
        UNIT,
        Duration::from_millis(millis),
        preferences,
      );
      relative.delta.x
    };
    let fine = sample(0, 1);
    let sweep = sample(8, 8);
    let slow = sample(40, 8);
    assert!(matches!(checked_in(fine, 1.0..1.1), Ok(_)));
    assert!(sweep > slow);
    assert_eq!(sample(200, 1), fine);
    Ok(())
  }

  #[test]
  fn equal_physical_motion_has_equal_gain_across_touchpad_resolutions() {
    let sample = |counts, units| {
      let mut motion = Motion::default();
      let Ok((_, relative)) = motion.translate(
        Point { x: counts, y: 0 },
        units,
        Duration::ZERO,
        Pointer::default(),
      );
      relative.delta
    };
    assert_eq!(sample(8, UNIT), sample(32, Point { x: 0.25, y: 1.0 }));
  }

  #[test]
  fn an_extreme_report_does_not_leave_overflow_for_the_next_move() -> Result<(), InvalidSpeed> {
    let mut motion = Motion::default();
    let speed = Speed::new(100)?;
    let preferences = Pointer {
      speed,
      acceleration: Acceleration::Flat,
    };
    let raw = Point {
      x: i32::MAX,
      y: i32::MIN,
    };
    let Ok((extreme, _)) = motion.translate(raw, UNIT, Duration::ZERO, preferences);
    assert_eq!(extreme, raw);
    let Ok((next, _)) =
      motion.translate(Point { x: -1, y: 1 }, UNIT, Duration::ZERO, preferences);
    assert_eq!(next, Point { x: -2, y: 2 });
    Ok(())
  }
}
