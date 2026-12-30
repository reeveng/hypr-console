//! Correlates the three DevTools replies needed for one reader request.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use serde_json::Value;

#[derive(Clone, Copy)]
enum Stage {
  MainFrame,
  IsolatedWorld,
  Text,
}

struct Pending {
  id: u64,
  stage: Stage,
  command_id: Option<u64>,
}

#[derive(Default)]
pub(super) struct State(Option<Pending>);

impl State {
  #[must_use]
  pub(super) fn awaiting(&self) -> Result<Option<u64>, Never> {
    Ok(self.0.as_ref().and_then(|pending| pending.command_id))
  }
}

pub(super) enum Request {
  Start(u64),
  Sent(u64),
  Reply { command_id: u64, result: Option<Value> },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
  FindMainFrame,
  CreateWorld(Value),
  ReadText(Value),
  Publish { id: u64, text: String },
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::FindMainFrame | Self::CreateWorld(_) | Self::ReadText(_) => &[Service::Process],
      Self::Publish { .. } => &[Service::Events],
    })
  }
}

pub(super) struct Reading;

#[doc = "Owner = reader request for the active page"]
#[doc = "Lifetime = 3 DevTools stages per request"]
#[doc = "Cost = 1 command or publication per turn"]
#[doc = "Failure = Publish empty text when a stage has no value"]
#[doc = "Recovery = Start replaces the outstanding request"]
#[doc = "Late events = Only the pending command id advances the stage"]
#[doc = "Authorize Initialize by renderer -> none"]
#[doc = "Authorize Reply by matching command -> CreateWorld, ReadText, Publish"]
#[doc = "Authorize Sent by DevTools writer -> none"]
#[doc = "Authorize Start by page owner -> FindMainFrame"]
impl SingleEffectMachine for Reading {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<State>) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::default(),
      effect: None,
    })
  }

  fn handle(
    mut state: State,
    request: Request,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    match request {
      Request::Start(id) => sending(id, Stage::MainFrame, Effect::FindMainFrame),
      Request::Sent(command_id) => {
        let _updated = state
          .0
          .as_mut()
          .map(|pending| pending.command_id.get_or_insert(command_id));

        Ok(SingleTransition {
          state,
          effect: None,
        })
      }
      Request::Reply { command_id, result } => {
        let Ok(awaiting) = state.awaiting();

        match (state.0, awaiting == Some(command_id)) {
          (Some(pending), true) => replied(pending, result.as_ref()),
          (pending, false) | (pending @ None, true) => Ok(SingleTransition {
            state: State(pending),
            effect: None,
          }),
        }
      }
    }
  }
}

fn replied(
  pending: Pending,
  result: Option<&Value>,
) -> Result<SingleTransition<State, Effect>, Never> {
  let id = pending.id;

  match pending.stage {
    Stage::MainFrame => {
      let main_frame = result.and_then(|value| value.pointer("/frameTree/frame/id"));
      main_frame.map_or_else(
        || published(id, String::new()),
        |frame| sending(id, Stage::IsolatedWorld, Effect::CreateWorld(frame.clone())),
      )
    }
    Stage::IsolatedWorld => {
      let isolated_context = result.and_then(|value| value.get("executionContextId"));
      isolated_context.map_or_else(
        || published(id, String::new()),
        |context| sending(id, Stage::Text, Effect::ReadText(context.clone())),
      )
    }
    Stage::Text => {
      let text = result
        .and_then(|value| value.pointer("/result/value"))
        .and_then(Value::as_str)
        .map_or_else(String::new, str::to_owned);
      published(id, text)
    }
  }
}

fn sending(
  id: u64,
  stage: Stage,
  effect: Effect,
) -> Result<SingleTransition<State, Effect>, Never> {
  Ok(SingleTransition {
    state: State(Some(Pending {
      id,
      stage,
      command_id: None,
    })),
    effect: Some(effect),
  })
}

fn published(id: u64, text: String) -> Result<SingleTransition<State, Effect>, Never> {
  Ok(SingleTransition {
    state: State::default(),
    effect: Some(Effect::Publish { id, text }),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn a_late_reply_cannot_advance_a_new_reader_request() {
    let Ok(first) = Reading::handle(State::default(), Request::Start(1));
    let Ok(sent) = Reading::handle(first.state, Request::Sent(10));
    let Ok(second) = Reading::handle(sent.state, Request::Start(2));
    let Ok(sent_2) = Reading::handle(second.state, Request::Sent(11));
    let Ok(late) = Reading::handle(
      sent_2.state,
      Request::Reply {
        command_id: 10,
        result: None,
      },
    );

    assert_eq!(late.effect, None);
    assert_eq!(late.state.awaiting(), Ok(Some(11)));
    let Ok(failed) = Reading::handle(
      late.state,
      Request::Reply {
        command_id: 11,
        result: None,
      },
    );
    assert_eq!(
      failed.effect,
      Some(Effect::Publish {
        id: 2,
        text: String::new()
      })
    );
    assert_eq!(failed.state.awaiting(), Ok(None));
  }

  #[test]
  fn the_reader_publishes_text_after_all_three_replies() {
    let Ok(started) = Reading::handle(State::default(), Request::Start(7));
    assert_eq!(started.effect, Some(Effect::FindMainFrame));
    let mut state = started.state;

    for (command_id, result, effect) in [
      (
        10,
        json!({ "frameTree": { "frame": { "id": "page" } }}),
        Effect::CreateWorld(json!("page")),
      ),
      (
        11,
        json!({ "executionContextId": 42 }),
        Effect::ReadText(json!(42)),
      ),
      (
        12,
        json!({ "result": { "value": "article" }}),
        Effect::Publish {
          id: 7,
          text: <::std::string::String as ::core::convert::From<&::core::primitive::str>>::from(
            "article",
          ),
        },
      ),
    ] {
      let Ok(sent) = Reading::handle(state, Request::Sent(command_id));
      let Ok(next) = Reading::handle(
        sent.state,
        Request::Reply {
          command_id,
          result: Some(result),
        },
      );
      assert_eq!(next.effect, Some(effect));
      state = next.state;
    }

    assert_eq!(state.awaiting(), Ok(None));
  }
}
