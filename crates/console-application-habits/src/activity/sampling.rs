use super::{Activity, DAY, Instant, Sample, Span, between, report};
use console_core_arithmetic::WithinLimitsDivide;
use console_core_state_machine::distinct::Distinct;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service,
};

#[derive(Default)]
pub(super) struct Sampling {
  day: u64,
  previous: Option<Sample>,
  last_fault: Distinct<String>,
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
  Wait(Instant),
  Warn(String),
  Retain(Span),
  Publish(report::Recorder),
}

pub(super) enum Operation {
  Capture(Capture),
  Report(Report),
}

pub(super) enum Capture {
  RefreshNames,
  Observe(u64),
  Wait(Instant),
}

pub(super) enum Report {
  Warn(String),
  Retain(Span),
  Publish(report::Recorder),
}

impl From<Work> for Operation {
  fn from(message: Work) -> Self {
    match message {
      Work::RefreshNames => Self::Capture(Capture::RefreshNames),
      Work::Observe(wall) => Self::Capture(Capture::Observe(wall)),
      Work::Wait(started) => Self::Capture(Capture::Wait(started)),
      Work::Warn(message) => Self::Report(Report::Warn(message)),
      Work::Retain(span) => Self::Report(Report::Retain(span)),
      Work::Publish(recorder) => Self::Report(Report::Publish(recorder)),
    }
  }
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

#[doc = "Owner = Habits recorder"]
#[doc = "Lifetime = 1 recording session"]
#[doc = "Cost = 1 observation in flight per recorder"]
#[doc = "Failure = An observation error can report a changed warning."]
#[doc = "Recovery = Publish the recorder state and wait for another sample."]
#[doc = "Late events = Ignore ticks while observing and replies with no pending sample."]
#[doc = "Authorize Initialize by recorder -> none"]
#[doc = "Authorize Tick by sampling clock -> RefreshNames, Observe"]
#[doc = "Authorize Observed by activity observer -> Retain, Publish, Wait, Warn"]
impl MultiEffectMachine for Sampling {
  type State = Self;
  type Input = u64;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    wall: &u64,
    _: Option<Self>,
    _: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    Ok(Self {
      day: wall.within_limits_divide(DAY),
      ..Self::default()
    })
  }

  fn handle(
    mut state: Self,
    request: Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    match (request, state.pending) {
      (Request::Tick { .. }, Some(_)) | (Request::Observed { .. }, None) => return Ok(state),
      (Request::Tick { wall, interval }, None) => {
        let day = wall.within_limits_divide(DAY);

        let Ok(()) = Self::handle_tick(&mut state, effects, day);

        state.pending = Some((wall, interval));
        let Ok(()) = effects.offer(Work::Observe(wall));
      }
      (Request::Observed { at, result }, Some((wall, interval))) => {
        state.pending = None;
        let Ok((activity, status)) = state.observation(result, effects);
        let current = Sample {
          wall,
          monotonic: at,
          activity,
        };
        let span = match state.previous.take() {
          Some(previous) => {
            let Ok(measured) = between(previous, &current, interval);
            measured
          }
          None => None,
        };

        let Ok(()) = effects.offer_all(span.map(Work::Retain));
        let Ok(()) = effects.offer_all([
          Work::Publish(report::Recorder {
            updated: wall,
            interval,
            status: status.to_owned(),
          }),
          Work::Wait(at),
        ]);
        state.previous = Some(current);
      }
    }

    Ok(state)
  }
}

impl Sampling {
  fn observation(
    &mut self,
    result: Result<(Option<Activity>, &'static str), String>,
    effects: &mut impl EffectCollector<Work>,
  ) -> Result<(Option<Activity>, &'static str), Never> {
    match result {
      Ok(observation) => {
        let Ok(()) = self.last_fault.invalidate();
        Ok(observation)
      }
      Err(message) => {
        let Ok(changed) = self.last_fault.changed(message);
        let Ok(()) = effects.offer_all(changed.cloned().map(Work::Warn));
        Ok((None, "Waiting for Hyprland"))
      }
    }
  }

  fn handle_tick(
    state: &mut Self,
    effects: &mut impl EffectCollector<Work>,
    day: u64,
  ) -> Result<(), Never> {
    match day.cmp(&state.day) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        effects.offer(Work::RefreshNames)?;
        state.day = day;
      }
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  #[test]
  fn rollover_refreshes_before_observing_and_repeated_failures_warn_once() {
    let Ok(start) = Sampling::initial_transition(&0, None);
    let mut state = start.state;
    let Ok(at) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());

    for (offset, result, warn) in [
      (0, Err(String::from("offline")), true),
      (1, Err(String::from("offline")), false),
      (2, Ok((None, "connected")), false),
      (3, Err(String::from("offline")), true),
    ] {
      let wall = DAY.within_limits_add(offset);
      let Ok(tick) = Sampling::transition(state, Request::Tick { wall, interval: 1 });
      assert_eq!(
        matches!(tick.effects.first(), Some(Work::RefreshNames)),
        wall == DAY
      );
      let Ok(reply) = Sampling::transition(tick.state, Request::Observed { at, result });
      assert_eq!(matches!(reply.effects.first(), Some(Work::Warn(_))), warn);
      assert!(matches!(reply.effects.last(), Some(Work::Wait(_))));
      state = reply.state;
    }
  }
}
