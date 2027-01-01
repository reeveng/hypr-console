//! The timer only repaints. A device tick can also report a new value.
//! Both sample the estimate once, under the same lock as the bar update.

use super::{Ahead, Ended, Instant, Never, Progress, Watching, late, percent_of};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition, distinct::Distinct,
};
use console_core_time::{Duration, ElapsedTime};
use console_program_terminal_progress::{Bar, Change, Ending, Watched};

#[derive(Debug, Default)]
pub(super) enum Run {
  #[default]
  Waiting,
  Checking {
    ahead: Ahead,
    started: Instant,
    reported: Distinct<u16>,
  },
  Ended,
}

pub(super) enum Source {
  Timer,
  Device,
}

pub(super) enum Event {
  Begin {
    ahead: Ahead,
    label: String,
    now: Instant,
  },
  Tick(Source, Instant),
  End,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Output {
  Update {
    ending: Option<Ending>,
    report: Option<Progress>,
  },
  Wipe,
}

impl EffectDependencies for Output {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Update {
        ending: Some(_), ..
      }
      | Self::Wipe => &[Service::Console],
      Self::Update { ending: None, .. } => &[],
    })
  }
}

pub(super) struct Monitor;

#[doc = "Owner = the test monitor owns its current progress line"]
#[doc = "Lifetime = 1 turn per monitor event"]
#[doc = "Cost = 1 update or wipe per turn"]
#[doc = "Failure = leave the display unchanged when no update is due"]
#[doc = "Recovery = begin a fresh line with the next stage"]
#[doc = "Late events = sample only the active stage"]
#[doc = "Authorize Initialize by test driver -> none"]
#[doc = "Authorize Begin by stage runner -> Update"]
#[doc = "Authorize End by stage runner -> Wipe"]
#[doc = "Authorize Tick by progress timer -> Update"]
impl SingleEffectMachine for Monitor {
  type Input = (Watched, u32);
  type State = Watching;
  type Request = Event;
  type Effect = Output;

  fn initialize(
    input: &Self::Input,
    _: Option<Watching>,
  ) -> Result<SingleTransition<Watching, Output>, Never> {
    let Ok(initial) = Bar::initialize(input, None);
    Ok(SingleTransition {
      state: Watching {
        bar: initial.state,
        run: Run::Waiting,
      },
      effect: None,
    })
  }

  fn handle(
    mut state: Watching,
    event: Event,
  ) -> Result<SingleTransition<Watching, Output>, Never> {
    let Ok(effect) = state.advance(event);
    Ok(SingleTransition { state, effect })
  }
}

impl Watching {
  pub fn ended(&self) -> Result<Ended, Never> {
    Ok(match self.run {
      Run::Ended => Ended::Yes,
      Run::Waiting | Run::Checking { .. } => Ended::No,
    })
  }

  fn advance(&mut self, event: Event) -> Result<Option<Output>, Never> {
    match (&self.run, event) {
      (Run::Ended, _) => Ok(None),
      (_, Event::End) => {
        self.run = Run::Ended;
        Ok(Some(Output::Wipe))
      }
      (_, Event::Begin { ahead, label, now }) => self.begin(ahead, label, now),
      (_, Event::Tick(source, now)) => self.sample(source, now),
    }
  }

  fn begin(
    &mut self,
    ahead: Ahead,
    label: String,
    now: Instant,
  ) -> Result<Option<Output>, Never> {
    let Ok(far) = ahead.far();
    let Ok(along) = ahead.along(Duration::ZERO);
    let Ok(percent) = percent_of(along);
    self.run = Run::Checking {
      ahead,
      started: now,
      reported: Distinct::Current(far),
    };
    self.frame(Change::Start { label, percent }, None)
  }

  fn sample(&mut self, source: Source, now: Instant) -> Result<Option<Output>, Never> {
    let (ahead, started, reported) = match &mut self.run {
      Run::Checking {
        ahead,
        started,
        reported,
      } => (ahead, *started, reported),
      Run::Waiting | Run::Ended => return Ok(None),
    };
    let elapsed = now.time_since_or_zero(started);
    let Ok(far) = ahead.along(elapsed);
    let Ok(expecting) = ahead.expecting();
    let Ok(detail) = late(elapsed, expecting);
    let Ok(percent) = percent_of(far);
    let report = match source {
      Source::Timer => None,
      Source::Device => {
        let Ok(changed) = reported.changed(far);
        let Ok(label) = self.bar.label();
        changed.map(|&permille| Progress {
          permille,
          label: label.to_owned(),
        })
      }
    };
    self.frame(Change::Advance { percent, detail }, report)
  }

  fn frame(&mut self, change: Change, report: Option<Progress>) -> Result<Option<Output>, Never> {
    let Ok(ending) = Bar::apply_to(&mut self.bar, change);

    Ok(match (&ending, &report) {
      (None, None) => None,
      _ => Some(Output::Update { ending, report }),
    })
  }
}
