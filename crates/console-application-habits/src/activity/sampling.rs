use console_core_arithmetic::WithinLimitsDivide;
use super::{Activity, DAY, Instant, Sample, Span, between, report};
use console_core_state_machine::{EffectDependencies, Machine, Never, Queue, Service};

#[derive(Default)]
pub(super) struct Sampling {
  day: u64,
  previous: Option<Sample>,
  last_fault: Option<String>,
  pending: Option<(u64, u64)>,
}

pub(super) enum Request {
  Tick {
    wall: u64,
    interval: u64,
  },
  Observed {
    at: Instant,
    result: Result<(Option<Activity>, &'static str), String>,
  },
}

pub(super) enum Work {
  RefreshNames,
  Observe(u64),
  Warn(String),
  Retain(Span),
  Publish(report::Recorder),
  Wait(Instant),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::RefreshNames | Self::Retain(_) | Self::Publish(_) => &[Service::FileSystem],
      Self::Observe(_) => &[
        Service::Compositor,
        Service::Input,
        Service::Clock,
        Service::Events,
      ],
      Self::Warn(_) => &[Service::Console],
      Self::Wait(_) => &[Service::FileSystem, Service::Clock, Service::Events],
    })
  }
}

impl Machine for Sampling {
  type State = Self;
  type Input = u64;
  type Request = Request;
  type Effect = Work;

  fn initialize(wall: &u64, _: Option<Self>, _: &mut Queue<Work>) -> Result<Self, Never> {
    Ok(Self {
      day: wall.within_limits_divide(DAY),
      ..Self::default()
    })
  }

  fn handle(mut state: Self, request: Request, effects: &mut Queue<Work>) -> Result<Self, Never> {
    match (request, state.pending) {
      (Request::Tick { .. }, Some(_)) | (Request::Observed { .. }, None) => return Ok(state),
      (Request::Tick { wall, interval }, None) => {
        let day = wall.within_limits_divide(DAY);

        match day.cmp(&state.day) {
          std::cmp::Ordering::Equal => {}
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
            effects.offer(Work::RefreshNames)?;
            state.day = day;
          }
        }

        state.pending = Some((wall, interval));
        effects.offer(Work::Observe(wall))?;
      }
      (Request::Observed { at, result }, Some((wall, interval))) => {
        state.pending = None;
        let (activity, status) = match result {
          Ok(observation) => {
            state.last_fault = None;
            observation
          }
          Err(message) => {
            effects.offer_all(
              (state.last_fault.as_ref() != Some(&message)).then(|| Work::Warn(message.clone())),
            )?;
            state.last_fault = Some(message);
            (None, "Waiting for Hyprland")
          }
        };
        let current = Sample {
          wall,
          monotonic: at,
          activity,
        };
        let span = match state.previous.take() {
          Some(previous) => between(previous, &current, interval)?,
          None => None,
        };

        effects.offer_all(span.map(Work::Retain))?;
        effects.offer_all([
          Work::Publish(report::Recorder {
            updated: wall,
            interval,
            status: status.to_owned(),
          }),
          Work::Wait(at),
        ])?;
        state.previous = Some(current);
      }
    }

    Ok(state)
  }
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use super::*;

  #[test]
  fn rollover_refreshes_before_observing_and_repeated_failures_warn_once() {
    let Ok(start) = Sampling::initial_transition(&0, None);
    let mut state = start.state;
    let Ok(at) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());

    for (wall, warn) in [(DAY, true), (DAY.within_limits_add(1), false)] {
      let Ok(tick) = Sampling::transition(state, Request::Tick { wall, interval: 1 });
      assert_eq!(
        matches!(tick.effects.first(), Some(Work::RefreshNames)),
        warn
      );
      let Ok(reply) = Sampling::transition(
        tick.state,
        Request::Observed {
          at,
          result: Err(String::from("offline")),
        },
      );
      assert_eq!(matches!(reply.effects.first(), Some(Work::Warn(_))), warn);
      assert!(matches!(reply.effects.last(), Some(Work::Wait(_))));
      state = reply.state;
    }
  }
}
