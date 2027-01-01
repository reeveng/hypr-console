//! A prompt stays open for a correction. The correction is input, and the
//! driver is asked to show it. A choice, a cancellation, or the end of input
//! settles the prompt. A later answer does not reopen it. Restoring a prompt
//! does not show the correction again.

use core::marker::PhantomData;

use console_core_state_machine_contract::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer<C, N> {
  Chosen(C),
  Cancelled,
  Ended,
  Corrected(N),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State<C, N> {
  Asking,
  Revising(N),
  Chosen(C),
  Cancelled,
  Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action<N> {
  Show(N),
}

pub struct Prompt<C, N>(PhantomData<(C, N)>);

type Turn<C, N> = SingleTransition<State<C, N>, Action<N>>;

impl<N> EffectDependencies for Action<N> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Action::Show(_) => &[Service::Terminal],
    })
  }
}

#[doc = "Reject unknown services."]
#[doc = "Owner = The prompt driver owns the current choice or correction."]
#[doc = "Lifetime = 1 prompt until choice, cancellation or input end"]
#[doc = "Cost = 1 correction at most per answer"]
#[doc = "Failure = Cancellation and end of input settle without a choice."]
#[doc = "Recovery = Restore the prompt state without repeating the last display."]
#[doc = "Late events = Settled prompts ignore further answers."]
#[doc = "Authorize Initialize by prompt driver -> none"]
#[doc = "Authorize Chosen by input reader -> none"]
#[doc = "Authorize Cancelled by input reader -> none"]
#[doc = "Authorize Ended by input reader -> none"]
#[doc = "Authorize Corrected by input validator -> Show"]
impl<C: Copy, N: Copy> SingleEffectMachine for Prompt<C, N> {
  type Input = ();
  type State = State<C, N>;
  type Request = Answer<C, N>;
  type Effect = Action<N>;

  fn initialize((): &(), previous: Option<Self::State>) -> Result<Turn<C, N>, Never> {
    Ok(Turn {
      state: match previous {
        Some(saved) => saved,
        None => State::Asking,
      },
      effect: None,
    })
  }

  fn handle(state: Self::State, answer: Self::Request) -> Result<Turn<C, N>, Never> {
    match state {
      State::Chosen(_) | State::Cancelled | State::Ended => Ok(Turn {
        state,
        effect: None,
      }),
      State::Asking | State::Revising(_) => settle(answer),
    }
  }
}

fn settle<C, N: Copy>(answer: Answer<C, N>) -> Result<Turn<C, N>, Never> {
  Ok(match answer {
    Answer::Chosen(choice) => Turn {
      state: State::Chosen(choice),
      effect: None,
    },
    Answer::Cancelled => Turn {
      state: State::Cancelled,
      effect: None,
    },
    Answer::Ended => Turn {
      state: State::Ended,
      effect: None,
    },
    Answer::Corrected(note) => Turn {
      state: State::Revising(note),
      effect: Some(Action::Show(note)),
    },
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_correction_stays_open_and_a_settled_prompt_ignores_a_later_answer() {
    let Ok(open) = Prompt::<u8, &str>::initialize(&(), None);
    assert_eq!(open.state, State::Asking);
    assert_eq!(open.effect, None);
    let Ok(revised) =
      Prompt::<u8, &str>::handle(open.state, Answer::Corrected("use the other disk"));
    assert_eq!(revised.state, State::Revising("use the other disk"));
    assert_eq!(revised.effect, Some(Action::Show("use the other disk")));
    let Ok(settled) = Prompt::<u8, &str>::handle(revised.state, Answer::Chosen(1));
    assert_eq!(settled.state, State::Chosen(1));
    assert_eq!(settled.effect, None);
    let Ok(late) = Prompt::<u8, &str>::handle(settled.state, Answer::Corrected("no"));
    assert_eq!(late.state, State::Chosen(1));
    assert_eq!(late.effect, None);
  }

  #[test]
  fn restoring_a_correction_does_not_show_it_again() {
    let Ok(restored) =
      Prompt::<u8, &str>::initialize(&(), Some(State::Revising("use the other disk")));
    assert_eq!(restored.state, State::Revising("use the other disk"));
    assert_eq!(restored.effect, None);
    let Ok(ended) = Prompt::<u8, &str>::handle(State::Asking, Answer::Ended);
    assert_eq!(ended.state, State::Ended);
    let Ok(ignored) = Prompt::<u8, &str>::handle(ended.state, Answer::Cancelled);
    assert_eq!(ignored.state, State::Ended);
    assert_eq!(ignored.effect, None);
  }
}
