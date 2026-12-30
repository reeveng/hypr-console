//! Publish an explicit copy before accepting it into session history.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use std::cmp::Ordering;

use crate::ipc::{MAX_PNG_REQUEST, Reply};
use crate::selection::{Contents, Format};
use console_clipboard_client::Capture;

pub(crate) enum Request {
  Copy(Contents),
  Published(Reply),
}

pub(crate) enum State {
  Ready(Capture),
  Publishing(Option<Contents>),
  Finished(Reply),
}

pub(crate) enum Effect {
  Publish(Contents),
  Remember(Contents),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Publish(_) => &[Service::Clipboard],
      Self::Remember(_) => &[],
    })
  }
}

pub(crate) struct Copying;

#[doc = "Owner = clipboard publication"]
#[doc = "Lifetime = 1 copy through publication"]
#[doc = "Cost = 1 bounded payload and history entry"]
#[doc = "Failure = Reject unavailable or oversized content"]
#[doc = "Recovery = Retry as a new copy"]
#[doc = "Late events = Only a publishing copy can add to history"]
#[doc = "Authorize Initialize by clipboard driver -> none"]
#[doc = "Authorize Copy by clipboard client -> Publish"]
#[doc = "Authorize Published by selection owner -> Remember"]
impl SingleEffectMachine for Copying {
  type Input = Capture;
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    capture: &Capture,
    _: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Ready(*capture),
      effect: None,
    })
  }

  fn handle(state: State, request: Request) -> Result<SingleTransition<State, Effect>, Never> {
    match (state, request) {
      (State::Ready(capture), Request::Copy(contents)) => Self::begin(capture, contents),
      (State::Publishing(remembered), Request::Published(reply)) => {
        let effect = match &reply {
          Reply::Finished => remembered.map(Effect::Remember),
          Reply::Text(_) | Reply::List { .. } | Reply::Unavailable => None,
        };

        Ok(SingleTransition {
          state: State::Finished(reply),
          effect,
        })
      }
      (unchanged, _) => Ok(SingleTransition {
        state: unchanged,
        effect: None,
      }),
    }
  }
}

impl Copying {
  fn publish_limit(contents: &Contents, history_limit: u32) -> Result<u32, Never> {
    Ok(match contents.format {
      Format::Text => history_limit,
      Format::Image(_) => MAX_PNG_REQUEST,
    })
  }

  fn begin(
    capture: Capture,
    contents: Contents,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    let Ok(length) = contents.length();
    let Ok(history_limit) = contents.format.limit();
    let Ok(limit) = Self::publish_limit(&contents, history_limit);

    match (length, length.cmp(&limit)) {
      (0, _) | (_, Ordering::Greater) => {
        return Ok(SingleTransition {
          state: State::Finished(Reply::Unavailable),
          effect: None,
        });
      }
      (1.., Ordering::Less | Ordering::Equal) => {}
    }

    let remembered = match (capture, length <= history_limit) {
      (Capture::Recording, true) => Some(contents.clone()),
      (Capture::Recording, false) | (Capture::Paused, _) => None,
    };

    Ok(SingleTransition {
      state: State::Publishing(remembered),
      effect: Some(Effect::Publish(contents)),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_bytes::Bytes;

  #[test]
  fn an_empty_copy_never_requests_publication() {
    let Ok(initial) = Copying::initialize(&Capture::Recording, None);
    let empty = Contents {
      format: Format::Text,
      bytes: Bytes::from(Vec::new()),
    };
    let Ok(turn) = Copying::handle(initial.state, Request::Copy(empty));
    assert!(matches!(turn.state, State::Finished(Reply::Unavailable)));
    assert!(turn.effect.is_none());
  }

  #[test]
  fn only_a_successful_publication_during_recording_enters_history() {
    for (capture, reply, remembers) in [
      (Capture::Recording, Reply::Finished, true),
      (Capture::Recording, Reply::Unavailable, false),
      (Capture::Paused, Reply::Finished, false),
    ] {
      let Ok(initial) = Copying::initialize(&capture, None);
      let Ok(copying) = Copying::handle(
        initial.state,
        Request::Copy(Contents {
          format: Format::Text,
          bytes: Bytes::from(b"sample".to_vec()),
        }),
      );
      assert!(matches!(copying.effect, Some(Effect::Publish(_))));
      let services = copying.effect.as_ref().map(EffectDependencies::services);
      assert_eq!(services, Some(Ok([Service::Clipboard].as_slice())));
      let Ok(finished) = Copying::handle(copying.state, Request::Published(reply));
      assert_eq!(
        matches!(finished.effect, Some(Effect::Remember(_))),
        remembers,
      );
      let Ok(late) = Copying::handle(finished.state, Request::Published(Reply::Finished));
      assert!(late.effect.is_none());
    }
  }
}
