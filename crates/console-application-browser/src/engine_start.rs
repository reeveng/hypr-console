//! Start one renderer at a time, using the available alternatives when an
//! automatically selected worker cannot start.

use console_core_schema::{Effect, Identity, Schema};
use std::io;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use crate::renderer::Renderer;

pub(crate) const PREFERENCE: [Renderer; 3] =
  [Renderer::Servo, Renderer::WebKit, Renderer::Chromium];

fn fallback(first: Renderer, available: &[Renderer]) -> Result<Option<Renderer>, Never> {
  let schema = Identity::<Renderer>::SCHEMA;
  let Ok(position) = schema
    .position_by_key(&PREFERENCE, &first, |item| item)
    .run(&mut ());
  let remaining = position.and_then(|number| {
    let Ok(index) = console_core_number_conversion::index(number);
    let remaining = PREFERENCE.get(index..)?;
    let (_, after) = remaining.split_first()?;
    Some(after)
  });

  Ok(remaining.into_iter().flatten().find_map(|candidate| {
    let Ok(found) = schema
      .first_by_key(available, candidate, |item| item)
      .run(&mut ());
    found.copied()
  }))
}

pub(crate) struct Launch {
  pub(crate) first: Renderer,
  pub(crate) retry_with: Vec<Renderer>,
}

pub(crate) struct Start {
  pub(crate) renderer: Renderer,
  pub(crate) previous_failure: Option<(Renderer, io::Error)>,
}

impl EffectDependencies for Start {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Process])
  }
}

pub(crate) enum State {
  Starting(Launch),
  Opened(Renderer),
  Failed(io::Error),
}

type Turn = SingleTransition<State, Start>;

pub(crate) struct EngineStart;

impl EngineStart {
  pub(crate) fn open<Context>(
    launch: &Launch,
    context: &mut Context,
    perform: impl Fn(&mut Context, Start) -> io::Result<()>,
  ) -> io::Result<Renderer> {
    let Ok(first) = Self::initialize(launch, None);

    match Self::run_effects(first, 3, context, perform) {
      Ok(State::Opened(renderer)) => Ok(renderer),
      Ok(State::Failed(fault)) => Err(fault),
      Ok(State::Starting(_)) | Err(_) => {
        Err(io::Error::other("browser engine selection did not settle"))
      }
    }
  }
}

#[doc = "Owner = Browser renderer host"]
#[doc = "Lifetime = 1 engine launch sequence"]
#[doc = "Cost = 1 start request at a time"]
#[doc = "Failure = A failed launch without a fallback records its error."]
#[doc = "Recovery = Try the configured fallback once."]
#[doc = "Late events = Settled launches ignore additional replies."]
#[doc = "Authorize Initialize by browser -> Start"]
#[doc = "Authorize Ok by renderer -> none"]
#[doc = "Authorize Err by renderer -> Start"]
impl SingleEffectMachine for EngineStart {
  type Input = Launch;
  type State = State;
  type Request = io::Result<()>;
  type Effect = Start;

  fn initialize(input: &Launch, _previous: Option<State>) -> Result<Turn, Never> {
    starting(input.first, input.retry_with.clone(), None)
  }

  fn handle(state: State, reply: io::Result<()>) -> Result<Turn, Never> {
    match (state, reply) {
      (State::Starting(launch), Ok(())) => Ok(Turn {
        state: State::Opened(launch.first),
        effect: None,
      }),
      (State::Starting(Launch { first, retry_with }), Err(fault)) => {
        let Ok(next) = fallback(first, &retry_with);

        match next {
          Some(renderer) => starting(renderer, retry_with, Some((first, fault))),
          None => Ok(Turn {
            state: State::Failed(fault),
            effect: None,
          }),
        }
      }
      (settled @ (State::Opened(_) | State::Failed(_)), _) => Ok(Turn {
        state: settled,
        effect: None,
      }),
    }
  }
}

fn starting(
  renderer: Renderer,
  retry_with: Vec<Renderer>,
  previous_failure: Option<(Renderer, io::Error)>,
) -> Result<Turn, Never> {
  Ok(Turn {
    state: State::Starting(Launch {
      first: renderer,
      retry_with,
    }),
    effect: Some(Start {
      renderer,
      previous_failure,
    }),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn failed_automatic_choices_start_the_next_available_engine() {
    let input = Launch {
      first: Renderer::Servo,
      retry_with: PREFERENCE.to_vec(),
    };
    let Ok(first) = EngineStart::initialize(&input, None);
    let started = EngineStart::run_effects(first, 3, &mut Vec::new(), |attempts, effect| {
      attempts.push(effect.renderer);

      match effect.renderer {
        Renderer::Servo | Renderer::WebKit => Err(io::Error::other("worker failed")),
        Renderer::Chromium => {
          assert_eq!(
            attempts,
            &[Renderer::Servo, Renderer::WebKit, Renderer::Chromium]
          );
          Ok(())
        }
      }
    });

    assert!(matches!(started, Ok(State::Opened(Renderer::Chromium))));
  }

  #[test]
  fn an_explicit_choice_reports_its_start_error() {
    let input = Launch {
      first: Renderer::WebKit,
      retry_with: Vec::new(),
    };
    let Ok(start) = EngineStart::initialize(&input, None);
    let started = EngineStart::run_effects(start, 1, &mut (), |(), effect| {
      assert_eq!(effect.renderer, Renderer::WebKit);
      Err(io::Error::from(io::ErrorKind::NotFound))
    });

    assert!(matches!(started, Ok(State::Failed(_))));
  }
}
