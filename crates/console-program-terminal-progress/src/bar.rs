//! A parent can advance the bar without writing to a terminal. Apply the
//! returned ending to the committed bar before handling the next request.

use super::{Bar, Ending, Progress, Watched};
use console_core_arithmetic::{Percent, WithinLimitsAdd};
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug)]
pub enum Change {
  Total(u32),
  Start { label: String, percent: u16 },
  Advance { percent: u16, detail: String },
  Complete { label: Option<String> },
}

impl EffectDependencies for Ending {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Again | Self::Stays => &[Service::Console],
    })
  }
}

impl Default for Bar {
  fn default() -> Self {
    Self {
      watched: Watched::Not,
      count: Progress { done: 0, many: 0 },
      into: Percent::ZERO,
      doing: String::new(),
      now: String::new(),
    }
  }
}

#[doc = "Owner = the terminal owns the current progress line"]
#[doc = "Lifetime = 1 turn per progress change"]
#[doc = "Cost = 1 redraw per change"]
#[doc = "Failure = retain progress when no screen is watching"]
#[doc = "Recovery = redraw on the next visible update"]
#[doc = "Late events = consume changes in order on the same line"]
#[doc = "Authorize Initialize by progress writer -> none"]
#[doc = "Authorize Advance by progress writer -> Again"]
#[doc = "Authorize Complete by progress writer -> Stays"]
#[doc = "Authorize Start by progress writer -> Again"]
#[doc = "Authorize Total by progress writer -> none"]
impl SingleEffectMachine for Bar {
  type Input = (Watched, u32);
  type State = Self;
  type Request = Change;
  type Effect = Ending;

  fn initialize(
    &(watched, many): &Self::Input,
    _: Option<Self>,
  ) -> Result<SingleTransition<Self, Ending>, Never> {
    Ok(SingleTransition {
      state: Self {
        watched,
        count: Progress { done: 0, many },
        ..Self::default()
      },
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Change) -> Result<SingleTransition<Self, Ending>, Never> {
    let Ok(effect) = state.change(request);
    Ok(SingleTransition { state, effect })
  }
}

impl Bar {
  fn change(&mut self, request: Change) -> Result<Option<Ending>, Never> {
    match request {
      Change::Total(many) => {
        self.count.many = many;
        Ok(None)
      }
      Change::Start { label, percent } => {
        let Ok(level) = Percent::clamped(percent);
        self.count.done = self.count.done.within_limits_add(1);
        self.into = level;
        self.doing = label;
        self.now.clear();
        self.redraw()
      }
      Change::Advance { percent, detail } => {
        let Ok(level) = Percent::clamped(percent);
        self.into = self.into.max(level);
        self.now = detail;
        self.redraw()
      }
      Change::Complete { label } => self.finish_line(label),
    }
  }

  fn finish_line(&mut self, label: Option<String>) -> Result<Option<Ending>, Never> {
    match label {
      Some(replacement) => self.doing = replacement,
      None => {}
    }

    self.into = Percent::FULL;
    self.now.clear();
    Ok(Some(Ending::Stays))
  }

  pub(super) fn redraw(&self) -> Result<Option<Ending>, Never> {
    Ok(match self.watched {
      Watched::Screen => Some(Ending::Again),
      Watched::Not => None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_pipe_receives_only_finished_lines_and_a_screen_receives_the_live_detail() {
    for (watched, live) in [(Watched::Screen, Some(Ending::Again)), (Watched::Not, None)] {
      let Ok(initial) = Bar::initialize(&(watched, 2), None);
      let mut bar = initial.state;
      assert_eq!(Bar::apply_to(&mut bar, Change::Total(4)), Ok(None));
      let start = Change::Start {
        label: "build".to_owned(),
        percent: 40,
      };
      assert_eq!(Bar::apply_to(&mut bar, start), Ok(live));
      let advance = Change::Advance {
        percent: 20,
        detail: "file".to_owned(),
      };
      assert_eq!(Bar::apply_to(&mut bar, advance), Ok(live));
      let Ok(line) = bar.line();
      assert!(line.starts_with("(1/4) build file"));
      assert!(line.ends_with(" 40%"));

      let complete = Change::Complete {
        label: Some("built".to_owned()),
      };
      assert_eq!(Bar::apply_to(&mut bar, complete), Ok(Some(Ending::Stays)));
      let Ok(done) = bar.line();
      assert!(done.starts_with("(1/4) built "));
      assert!(!done.contains("file"));
      assert!(done.ends_with("100%"));
    }
  }
}
