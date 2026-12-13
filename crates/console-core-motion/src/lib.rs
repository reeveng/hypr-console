//! Deterministic motion sampled at elapsed times supplied by the caller.
//! A critically damped spring uses the closed-form solution to Hooke's law
//! with damping. Sampling a later point needs no intermediate frames. A caller
//! can retarget by sampling the current position and velocity together.
//! The response is the reciprocal of the natural angular frequency. A zero
//! response settles immediately.

#![forbid(unsafe_code)]

use console_core_time::Duration;

use console_core_never::Never;

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "position has the caller's units"
  )
)]
pub struct Position(pub f64);

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "velocity is in position units per second"
  )
)]
pub struct Velocity(pub f64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
  pub position: Position,
  pub velocity: Velocity,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
  pub initial: Sample,
  pub target: Position,
  pub response: Duration,
}

impl Spring {
  pub fn sample(&self, elapsed: Duration) -> Result<Sample, Never> {
    match (self.response, elapsed) {
      (Duration::ZERO, _) => {
        return Ok(Sample {
          position: self.target,
          velocity: Velocity(0.0),
        });
      }
      (_, Duration::ZERO) => return Ok(self.initial),
      (_, _) => {}
    }

    let seconds = self.response.as_secs_f64();
    let age = elapsed.div_duration_f64(self.response);
    let displacement = self.initial.position.0 - self.target.0;
    let coefficient = self.initial.velocity.0 * seconds + displacement;
    let attenuation = (-age).exp();

    Ok(Sample {
      position: Position(self.target.0 + (displacement + coefficient * age) * attenuation),
      velocity: Velocity((self.initial.velocity.0 - coefficient * age / seconds) * attenuation),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn elapsed_time_sampling_preserves_velocity_on_retargeting() {
    let falling = Spring {
      initial: Sample {
        position: Position(2.5),
        velocity: Velocity(0.0),
      },
      target: Position(1.0),
      response: Duration::from_millis(34),
    };
    let Ok(turn) = falling.sample(Duration::from_millis(60));
    let rising = Spring {
      initial: turn,
      target: Position(2.5),
      ..falling
    };
    assert_eq!(rising.sample(Duration::ZERO), Ok(turn));

    let Ok(immediately_after) = rising.sample(Duration::from_micros(10));
    let derivative = (immediately_after.position.0 - turn.position.0) / 0.000_010;
    assert!((derivative - turn.velocity.0).abs() < 0.01);
    let Ok(settled) = rising.sample(Duration::from_secs(2));
    assert!((settled.position.0 - rising.target.0).abs() < 0.000_001);
    assert!(settled.velocity.0.abs() < 0.000_001);
  }
}
