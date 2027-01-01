//! Both compositors measure distance travelled and net displacement in logical
//! pixels. A single pending frame drives the spring even after motion stops.

#![forbid(unsafe_code)]

use console_core_geometry::Point;
use console_core_motion::{Position, Sample, Spring, Velocity};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, DurationArithmetic};

const FRAME: Duration = Duration::from_millis(8);
const HOLD: Duration = Duration::from_millis(125);
const GROWTH_RESPONSE: Duration = Duration::from_millis(27);
const RETURN_RESPONSE: Duration = Duration::from_millis(34);
const DECAY: Duration = Duration::from_millis(35);
const MAXIMUM: Scale = Scale(2.5);
pub const NORMAL: Scale = Scale(1.0);
const MIN_DISTANCE: LogicalPixels = LogicalPixels(50.0);
const MAX_DISPLACEMENT_FRACTION: f64 = 0.6;
const REST_POSITION: Position = Position(0.003);
const REST_VELOCITY: Velocity = Velocity(0.10);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale(pub f64);

impl Scale {
  fn at(Position(position): Position) -> Result<Self, Never> {
    Ok(Self(position.clamp(NORMAL.0, MAXIMUM.0)))
  }
}

#[derive(Clone, Copy)]
pub struct LogicalPixels(pub f64);

enum Gesture {
  Ordinary,
  Shake,
}

#[derive(Clone, Copy)]
pub struct Motion {
  horizontal: LogicalPixels,
  vertical: LogicalPixels,
  distance: LogicalPixels,
}

impl Motion {
  const STILL: Self = Self {
    horizontal: LogicalPixels(0.0),
    vertical: LogicalPixels(0.0),
    distance: LogicalPixels(0.0),
  };

  #[doc = "Keep reversals even when multiple events arrive in one dispatch."]
  pub fn record(&mut self, from: Point<i32>, to: Point<i32>) -> Result<(), Never> {
    let x = f64::from(to.x) - f64::from(from.x);
    let y = f64::from(to.y) - f64::from(from.y);
    self.horizontal.0 += x;
    self.vertical.0 += y;
    self.distance.0 += x.hypot(y);
    Ok(())
  }

  #[doc = "Hyprland reports a displacement and the total path length since the last packet."]
  pub fn measured(delta: Point<f64>, distance: LogicalPixels) -> Result<Option<Self>, Never> {
    Ok(match (delta.x, delta.y, distance.0) {
      (_, _, ..=0.0) => None,
      (f64::MIN..=f64::MAX, f64::MIN..=f64::MAX, ..=f64::MAX) => Some(Self {
        horizontal: LogicalPixels(delta.x),
        vertical: LogicalPixels(delta.y),
        distance,
      }),
      _ => None,
    })
  }

  fn gesture(self) -> Result<Gesture, Never> {
    const THRESHOLD: f64 = MIN_DISTANCE.0;
    let displacement = self.horizontal.0.hypot(self.vertical.0);
    let limit = self.distance.0 * MAX_DISPLACEMENT_FRACTION;

    Ok(match (self.distance.0, displacement - limit) {
      (THRESHOLD.., ..=0.0) => Gesture::Shake,
      _ => Gesture::Ordinary,
    })
  }
}

impl Default for Motion {
  fn default() -> Self {
    Self::STILL
  }
}

#[derive(Clone, Copy)]
enum Phase {
  Still,
  Moving(Animation),
}

#[derive(Clone, Copy)]
struct Animation {
  growth: Spring,
  started: Duration,
  quiet: Duration,
}

impl Animation {
  fn grow(initial: Sample, now: Duration) -> Result<Self, Never> {
    Ok(Self {
      growth: Spring {
        initial,
        target: Position(MAXIMUM.0),
        response: GROWTH_RESPONSE,
      },
      started: now,
      quiet: now.within_limits_add(HOLD),
    })
  }

  fn continued(self, now: Duration) -> Result<Self, Never> {
    match now.within_limits_subtract(self.quiet) {
      Duration::ZERO => Ok(Self {
        quiet: now.within_limits_add(HOLD),
        ..self
      }),
      _elapsed => {
        let Ok(current) = self.sample(now);

        Self::grow(current, now)
      }
    }
  }

  fn sample(self, now: Duration) -> Result<Sample, Never> {
    let until_quiet = now.min(self.quiet).within_limits_subtract(self.started);
    let Ok(expanding) = self.growth.sample(until_quiet);

    match now.within_limits_subtract(self.quiet) {
      Duration::ZERO => Ok(expanding),
      since_quiet => {
        let returning = Spring {
          initial: expanding,
          target: Position(NORMAL.0),
          response: RETURN_RESPONSE,
        };

        returning.sample(since_quiet)
      }
    }
  }
}

#[derive(Clone, Copy)]
struct State {
  phase: Phase,
  recent: Motion,
  last_motion: Duration,
}

impl State {
  fn moved(&mut self, now: Duration, motion: Motion) -> Result<Option<Effect>, Never> {
    let age = now
      .within_limits_subtract(self.last_motion)
      .div_duration_f64(DECAY);
    let remaining = (-age).exp();
    self.recent = Motion {
      horizontal: LogicalPixels(self.recent.horizontal.0 * remaining + motion.horizontal.0),
      vertical: LogicalPixels(self.recent.vertical.0 * remaining + motion.vertical.0),
      distance: LogicalPixels(self.recent.distance.0 * remaining + motion.distance.0),
    };
    self.last_motion = now;
    let Ok(gesture) = self.recent.gesture();

    Ok(match (self.phase, gesture) {
      (Phase::Still | Phase::Moving(_), Gesture::Ordinary) => None,
      (Phase::Still, Gesture::Shake) => {
        let initial = Sample {
          position: Position(NORMAL.0),
          velocity: Velocity(0.0),
        };
        let Ok(animation) = Animation::grow(initial, now);
        self.phase = Phase::Moving(animation);

        Some(Effect::ScheduleFrame(now.within_limits_add(FRAME)))
      }
      (Phase::Moving(animation), Gesture::Shake) => {
        let Ok(continued) = animation.continued(now);
        self.phase = Phase::Moving(continued);

        None
      }
    })
  }

  fn frame(&mut self, now: Duration) -> Result<Option<Effect>, Never> {
    match self.phase {
      Phase::Still => Ok(None),
      Phase::Moving(animation) => {
        let Ok((phase, effect)) = moving_frame(animation, now);
        self.phase = phase;

        Ok(Some(effect))
      }
    }
  }
}

fn moving_frame(animation: Animation, now: Duration) -> Result<(Phase, Effect), Never> {
  let Ok(sample) = animation.sample(now);
  const POSITION_TOLERANCE: f64 = REST_POSITION.0;
  const VELOCITY_TOLERANCE: f64 = REST_VELOCITY.0;
  let hold = animation.quiet.within_limits_subtract(now);
  let offset = (sample.position.0 - NORMAL.0).abs();

  Ok(match (hold, offset, sample.velocity.0.abs()) {
    (Duration::ZERO, ..=POSITION_TOLERANCE, ..=VELOCITY_TOLERANCE) => (
      Phase::Still,
      Effect::Draw {
        scale: NORMAL,
        next: None,
      },
    ),
    _ => {
      let Ok(scale) = Scale::at(sample.position);

      (
        Phase::Moving(animation),
        Effect::Draw {
          scale,
          next: Some(now.within_limits_add(FRAME)),
        },
      )
    }
  })
}

enum Request {
  Moved(Duration, Motion),
  Frame(Duration),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Effect {
  ScheduleFrame(Duration),
  Draw {
    scale: Scale,
    next: Option<Duration>,
  },
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::ScheduleFrame(_) => &[Service::Clock],
      Self::Draw { next: Some(_), .. } => &[Service::Clock, Service::Compositor],
      Self::Draw { next: None, .. } => &[Service::Compositor],
    })
  }
}

struct Cursor;

#[doc = "Owner = cursor animation owner"]
#[doc = "Lifetime = 1 motion update or frame turn"]
#[doc = "Cost = 1 redraw or scheduled frame"]
#[doc = "Failure = Quiesce when the motion settles"]
#[doc = "Recovery = New motion can schedule another frame"]
#[doc = "Late events = Check the current motion before drawing"]
#[doc = "Authorize Initialize by cursor host -> none"]
#[doc = "Authorize Frame by animation clock -> Draw"]
#[doc = "Authorize Moved by pointer input -> ScheduleFrame"]
impl SingleEffectMachine for Cursor {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<State>) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State {
        phase: Phase::Still,
        recent: Motion::STILL,
        last_motion: Duration::ZERO,
      },
      effect: None,
    })
  }

  fn handle(
    mut state: State,
    request: Request,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    let Ok(effect) = match request {
      Request::Moved(now, motion) => state.moved(now, motion),
      Request::Frame(now) => state.frame(now),
    };
    Ok(SingleTransition { state, effect })
  }
}

#[doc = "Each host supplies its monotonic clock and wakes at the earliest deadline."]
#[derive(Default)]
pub struct CursorEffect {
  state: State,
  frame: Option<Duration>,
}

impl Default for State {
  fn default() -> Self {
    let Ok(initial) = Cursor::initialize(&(), None);
    initial.state
  }
}

impl CursorEffect {
  pub fn remaining(&self, now: Duration) -> Result<Option<Duration>, Never> {
    Ok(self.frame.map(|due| due.within_limits_subtract(now)))
  }

  pub fn advance(&mut self, now: Duration, motion: Motion) -> Result<Option<Scale>, Never> {
    let Ok(moved) = match motion.distance {
      LogicalPixels(0.0) => Ok(None),
      _ => Cursor::apply_to(&mut self.state, Request::Moved(now, motion)),
    };
    let Ok(remaining) = self.remaining(now);
    let Ok(effect) = match remaining {
      Some(Duration::ZERO) => Cursor::apply_to(&mut self.state, Request::Frame(now)),
      Some(_) | None => Ok(moved),
    };

    self.schedule(effect)
  }

  fn schedule(&mut self, effect: Option<Effect>) -> Result<Option<Scale>, Never> {
    Ok(match effect {
      Some(Effect::ScheduleFrame(at)) => {
        self.frame = Some(at);
        None
      }
      Some(Effect::Draw { scale, next }) => {
        self.frame = next;
        Some(scale)
      }
      None => None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsMultiply;

  #[test]
  fn invalid_motion_cannot_start_an_animation() {
    for (x, y, distance) in [
      (f64::NAN, 0.0, 100.0),
      (0.0, f64::INFINITY, 100.0),
      (0.0, 0.0, f64::NEG_INFINITY),
      (0.0, 0.0, f64::INFINITY),
      (0.0, 0.0, f64::NAN),
      (0.0, 0.0, 0.0),
      (0.0, 0.0, -1.0),
    ] {
      let Ok(motion) = Motion::measured(Point { x, y }, LogicalPixels(distance));
      assert!(matches!(motion, None));
    }
  }

  #[test]
  fn continuous_motion_does_not_postpone_a_due_frame() -> Result<(), &'static str> {
    let mut cursor = CursorEffect::default();
    let Ok(packet) = Motion::measured(Point::default(), LogicalPixels(80.0));
    let shake = packet.ok_or("valid round trip was rejected")?;
    assert_eq!(cursor.advance(Duration::ZERO, shake), Ok(None));
    assert_eq!(cursor.advance(Duration::from_millis(6), shake), Ok(None));
    let Ok(draw) = cursor.advance(FRAME, shake);
    assert!(matches!(draw, Some(Scale(1.01..=2.5))));
    assert_eq!(cursor.remaining(FRAME), Ok(Some(FRAME)));
    Ok(())
  }

  fn observe(
    state: State,
    ms: u64,
    horizontal: LogicalPixels,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    let motion = Motion {
      horizontal,
      vertical: LogicalPixels(0.0),
      distance: LogicalPixels(horizontal.0.abs()),
    };

    Cursor::handle(state, Request::Moved(Duration::from_millis(ms), motion))
  }

  #[test]
  fn ordinary_motion_stays_at_normal_size() {
    let Ok(initial) = Cursor::initialize(&(), None);
    let normal = (0_u64..50).fold(initial.state, |state, sample| {
      let Ok(moved) = observe(state, sample.within_limits_multiply(10), LogicalPixels(4.0));
      assert_eq!(moved.effect, None);

      moved.state
    });
    let Ok(idle) = Cursor::handle(normal, Request::Frame(Duration::from_millis(500)));
    assert_eq!(idle.effect, None);
  }

  #[test]
  fn a_fast_sweep_stays_at_normal_size() {
    let Ok(initial) = Cursor::initialize(&(), None);
    let Ok(first) = observe(initial.state, 1, LogicalPixels(100.0));
    let Ok(next) = observe(first.state, 10, LogicalPixels(100.0));
    assert_eq!(first.effect, None);
    assert_eq!(next.effect, None);
    assert!(matches!(next.state.phase, Phase::Still));
  }

  #[test]
  fn rapid_motion_requests_frames_and_stops_when_the_spring_settles() {
    let Ok(initial) = Cursor::initialize(&(), None);
    let Ok(first) = observe(initial.state, 1, LogicalPixels(36.0));
    let Ok(fast) = observe(first.state, 10, LogicalPixels(-36.0));
    assert_eq!(
      fast.effect,
      Some(Effect::ScheduleFrame(Duration::from_millis(18)))
    );

    const NEXT: Duration = Duration::from_millis(26);
    let Ok(frame) = Cursor::handle(fast.state, Request::Frame(Duration::from_millis(18)));
    assert!(matches!(
      frame.effect,
      Some(Effect::Draw {
        scale: Scale(1.0..1.07),
        next: Some(NEXT)
      })
    ));
    let Ok(late) = Cursor::handle(frame.state, Request::Frame(Duration::from_millis(150)));
    assert!(matches!(
      late.effect,
      Some(Effect::Draw {
        scale: Scale(2.2..=2.5),
        next: Some(_)
      })
    ));

    let Ok(settled) = Cursor::handle(late.state, Request::Frame(Duration::from_millis(450)));
    assert_eq!(
      settled.effect,
      Some(Effect::Draw {
        scale: NORMAL,
        next: None
      })
    );
    assert!(matches!(settled.state.phase, Phase::Still));
  }

  #[test]
  fn moving_quickly_during_the_return_keeps_the_scale_and_velocity() -> Result<(), &'static str> {
    let Ok(initial) = Cursor::initialize(&(), None);
    let Ok(leading) = observe(initial.state, 10, LogicalPixels(60.0));
    let Ok(first) = observe(leading.state, 20, LogicalPixels(-60.0));
    let Ok(changing) = observe(first.state, 190, LogicalPixels(60.0));
    let Ok(repeated) = observe(changing.state, 200, LogicalPixels(-60.0));
    let (previous, redirected) = match (first.state.phase, repeated.state.phase) {
      (Phase::Moving(previous), Phase::Moving(redirected)) => (previous, redirected),
      (Phase::Still, Phase::Still | Phase::Moving(_)) | (Phase::Moving(_), Phase::Still) => {
        return Err("the cursor was at rest");
      }
    };
    let instant = Duration::from_millis(200);
    let Ok(returning) = previous.sample(instant);
    assert!(matches!(returning.velocity, Velocity(..0.0)));
    assert_eq!(redirected.sample(instant), Ok(returning));
    assert_eq!(repeated.effect, None);

    Ok(())
  }
}
