//! An update tag is remembered only after the desktop accepts its notice.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use super::UpdateError;

pub(super) enum Eligibility {
  Suppressed,
  Offer,
}

impl From<bool> for Eligibility {
  fn from(suppressed: bool) -> Self {
    match suppressed {
      true => Self::Suppressed,
      false => Self::Offer,
    }
  }
}

pub(super) enum Delivery {
  Posted,
  Deferred,
}

pub(super) enum State {
  Inspecting,
  Posting,
  Remembering,
  Finished(Result<(), UpdateError>),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
  Inspect,
  Post,
  Remember,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Inspect => &[Service::Process, Service::FileSystem],
      Self::Post => &[Service::Notifications],
      Self::Remember => &[Service::FileSystem],
    })
  }
}

pub(super) enum Report {
  Inspected(Result<Eligibility, UpdateError>),
  Posted(Result<Delivery, UpdateError>),
  Remembered(Result<(), UpdateError>),
}

pub(super) struct Notice;

#[doc = "Reject unknown services."]
#[doc = "Owner = the notice job owns the delivery record"]
#[doc = "Lifetime = 1 turn per delivery report"]
#[doc = "Cost = 1 post per inspection"]
#[doc = "Failure = leave a deferred or failed notice unrecorded"]
#[doc = "Recovery = inspect eligibility again on a later run"]
#[doc = "Late events = record only a successful post in the posting phase"]
#[doc = "Authorize Initialize by notice scheduler -> Inspect"]
#[doc = "Authorize Inspected by eligibility reader -> Post"]
#[doc = "Authorize Posted by notification driver -> Remember"]
#[doc = "Authorize Remembered by record writer -> none"]
impl SingleEffectMachine for Notice {
  type Input = ();
  type State = State;
  type Request = Report;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Inspecting,
      effect: Some(Effect::Inspect),
    })
  }

  fn handle(state: State, report: Report) -> Result<SingleTransition<State, Effect>, Never> {
    match (state, report) {
      (State::Inspecting, Report::Inspected(Ok(Eligibility::Offer))) => {
        let (next, effect) = { (State::Posting, Some(Effect::Post)) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Posting, Report::Posted(Ok(Delivery::Posted))) => {
        let (next, effect) = { (State::Remembering, Some(Effect::Remember)) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Inspecting, Report::Inspected(Ok(Eligibility::Suppressed)))
      | (State::Posting, Report::Posted(Ok(Delivery::Deferred))) => {
        let (next, effect) = { (State::Finished(Ok(())), None) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Inspecting, Report::Inspected(Err(fault)))
      | (State::Posting, Report::Posted(Err(fault))) => {
        let (next, effect) = (State::Finished(Err(fault)), None);
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued(split_rest.0, split_rest.1),
    }
  }
}

impl Notice {
  fn handle_continued(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    match (state, report) {
      (State::Remembering, Report::Remembered(result)) => {
        let (next, effect) = (State::Finished(result), None);
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued_2(split_rest.0, split_rest.1),
    }
  }

  fn handle_continued_2(
    state: State,
    report: Report,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    match (state, report) {
      (unchanged, _) => {
        let (next, effect) = (unchanged, None);
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_tag_is_written_only_after_a_posted_reply() {
    let Ok(inspecting) = Notice::initialize(&(), None);
    assert_eq!(inspecting.effect, Some(Effect::Inspect));
    let Ok(posting) = Notice::handle(inspecting.state, Report::Inspected(Ok(Eligibility::Offer)));
    assert_eq!(posting.effect, Some(Effect::Post));
    let Ok(remembering) = Notice::handle(posting.state, Report::Posted(Ok(Delivery::Posted)));
    assert_eq!(remembering.effect, Some(Effect::Remember));
    let Ok(finished) = Notice::handle(remembering.state, Report::Remembered(Ok(())));
    assert!(matches!(finished.state, State::Finished(Ok(()))));
    assert!(finished.effect.is_none());
  }
}
