//! An active stage keeps its original baseline. Partial observations can
//! raise the displayed total, while completion always uses the baseline.

use super::{StageFraction, WHOLE, weight_of};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use console_core_number_conversion::toward_zero_u16;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, SingleEffectMachine,
};
use console_program_terminal_progress::{Bar, Change, Ending, Watched};

#[derive(Debug)]
enum Run {
  Between {
    done: u16,
  },
  Active {
    start: u16,
    reached: u16,
    weight: u16,
  },
}

#[derive(Debug)]
pub(super) struct Apply {
  pub(super) bar: Bar,
  run: Run,
}

impl Default for Apply {
  fn default() -> Self {
    Self {
      bar: Bar::default(),
      run: Run::Between { done: 0 },
    }
  }
}

pub(super) enum Event {
  Begin(&'static str),
  Report(StageFraction, String),
  Complete,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Output {
  Present(Ending),
  Notify(u16),
}

impl EffectDependencies for Output {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Present(_) => &[Service::Console],
      Self::Notify(_) => &[Service::Notifications],
    })
  }
}

#[doc = "Owner = the apply progress display owns the active stage"]
#[doc = "Lifetime = 1 turn per progress event"]
#[doc = "Cost = 1 frame and one notification per turn"]
#[doc = "Failure = ignore progress without an active stage"]
#[doc = "Recovery = start another stage from the accumulated progress"]
#[doc = "Late events = ignore repeated completion between stages"]
#[doc = "Authorize Initialize by manifest driver -> Present"]
#[doc = "Authorize Begin by stage runner -> Present"]
#[doc = "Authorize Complete by stage runner -> Present, Notify"]
#[doc = "Authorize Report by stage runner -> Present, Notify"]
impl MultiEffectMachine for Apply {
  type Input = (Watched, u32);
  type State = Self;
  type Request = Event;
  type Effect = Output;

  fn initialize(
    input: &Self::Input,
    _: Option<Self>,
    effects: &mut impl EffectCollector<Output>,
  ) -> Result<Self, Never> {
    let Ok(initial) = Bar::initialize(input, None);
    let Ok(()) = effects.offer_all(initial.effect.map(Output::Present));
    Ok(Self {
      bar: initial.state,
      ..Self::default()
    })
  }

  fn handle(
    mut state: Self,
    event: Event,
    effects: &mut impl EffectCollector<Output>,
  ) -> Result<Self, Never> {
    let Ok(()) = match event {
      Event::Begin(label) => state.begin(label, effects),
      Event::Report(fraction, detail) => state.report(fraction, detail, effects),
      Event::Complete => state.finish_stage(effects),
    };

    Ok(state)
  }
}

impl Apply {
  #[cfg(test)]
  pub(super) fn far(&self) -> Result<u16, Never> {
    Ok(match self.run {
      Run::Between { done } => done,
      Run::Active { reached, .. } => reached,
    })
  }

  fn begin(
    &mut self,
    label: &'static str,
    effects: &mut impl EffectCollector<Output>,
  ) -> Result<(), Never> {
    let start = match self.run {
      Run::Between { done } => done,
      Run::Active { .. } => return Ok(()),
    };
    let Ok(weight) = weight_of(label);
    self.run = Run::Active {
      start,
      reached: start,
      weight,
    };
    self.frame(
      Change::Start {
        label: label.to_owned(),
        percent: 0,
      },
      effects,
    )
  }

  fn report(
    &mut self,
    fraction: StageFraction,
    detail: String,
    effects: &mut impl EffectCollector<Output>,
  ) -> Result<(), Never> {
    let (start, reached, weight) = match &mut self.run {
      Run::Between { .. } => return Ok(()),
      Run::Active {
        start,
        reached,
        weight,
      } => (*start, reached, *weight),
    };
    let part = fraction.0.clamp(0.0, 1.0);
    let Ok(percent) = console_program_terminal_progress::percent(part);
    let Ok(inside) = toward_zero_u16(f64::from(weight) * part);
    let next = start.within_limits_add(inside).min(WHOLE);
    let notify = (next > *reached).then_some(Output::Notify(next));
    *reached = next.max(*reached);
    let Ok(()) = self.frame(Change::Advance { percent, detail }, effects);
    effects.offer_all(notify)
  }

  fn finish_stage(&mut self, effects: &mut impl EffectCollector<Output>) -> Result<(), Never> {
    let done = match self.run {
      Run::Between { .. } => return Ok(()),
      Run::Active { start, weight, .. } => start.within_limits_add(weight).min(WHOLE),
    };
    self.run = Run::Between { done };
    let Ok(()) = self.frame(Change::Complete { label: None }, effects);
    effects.offer(Output::Notify(done))
  }

  fn frame(
    &mut self,
    change: Change,
    effects: &mut impl EffectCollector<Output>,
  ) -> Result<(), Never> {
    let Ok(ending) = Bar::apply_to(&mut self.bar, change);
    effects.offer_all(ending.map(Output::Present))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::going::{PACKAGES, READING};
  use console_core_state_machine::{EffectDependencies, Service};

  fn step(state: Apply, event: Event, expected: &[Output]) -> Result<Apply, Never> {
    let Ok(turn) = Apply::transition(state, event);
    assert_eq!(turn.effects, expected);
    Ok(turn.state)
  }

  #[test]
  fn a_stage_owns_its_weight_until_one_completion() {
    let Ok(initial) = Apply::initial_transition(&(Watched::Screen, 2), None);
    assert!(initial.effects.is_empty());
    let report = || Event::Report(StageFraction(0.5), "fetching".to_owned());
    let live = [Output::Present(Ending::Again)];
    let Ok(idle) = step(initial.state, report(), &[]);
    let Ok(started) = step(idle, Event::Begin(PACKAGES), &live);
    let Ok(active) = step(started, Event::Begin(READING), &[]);
    let Ok(advanced) = step(
      active,
      report(),
      &[Output::Present(Ending::Again), Output::Notify(30)],
    );
    let Ok(repeated) = step(advanced, report(), &live);
    let earlier = Event::Report(StageFraction(0.25), "retry".to_owned());
    let Ok(retried) = step(repeated, earlier, &live);
    let Ok(line) = retried.bar.line();
    assert!(line.starts_with("(1/2) installing retry"));
    assert!(line.ends_with(" 50%"));
    let Ok(completed) = step(
      retried,
      Event::Complete,
      &[Output::Present(Ending::Stays), Output::Notify(60)],
    );
    let Ok(duplicate) = step(completed, Event::Complete, &[]);
    let Ok(done) = step(duplicate, report(), &[]);
    assert_eq!(done.far(), Ok(60));
    assert_eq!(done.bar.caption(), Ok(PACKAGES.to_owned()));
  }

  #[test]
  fn a_pipe_skips_live_redraws_but_still_reports_progress() {
    let Ok(initial) = Apply::initial_transition(&(Watched::Not, 2), None);
    let Ok(started) = step(initial.state, Event::Begin(PACKAGES), &[]);
    let report = || Event::Report(StageFraction(0.5), "fetching".to_owned());
    let Ok(advanced) = step(started, report(), &[Output::Notify(30)]);
    let Ok(repeated) = step(advanced, report(), &[]);
    let Ok(_done) = step(
      repeated,
      Event::Complete,
      &[Output::Present(Ending::Stays), Output::Notify(60)],
    );
  }

  #[test]
  fn each_output_declares_only_the_service_it_uses() {
    let Ok(present) = Output::Present(Ending::Again).services();
    let Ok(notify) = Output::Notify(30).services();
    assert_eq!(present, [Service::Console]);
    assert_eq!(notify, [Service::Notifications]);
  }
}
