//! A machine whose initializer and each request can emit at most one effect.
//! The driver receives that effect inline with the next state.

use core::borrow::Borrow;

use crate::{EffectDependencies, Never, portable::Effect};

pub trait SingleEffectMachine {
  type Input;
  type State;
  type Request;
  type Effect: EffectDependencies;

  #[doc = "Uses no services."]
  fn initialize(
    input: &Self::Input,
    previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never>;

  #[doc = "Uses no services."]
  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never>;

  #[doc = "Build a program from a fresh or saved machine. The input may be"]
  #[doc = "owned or borrowed. Initialization and all I/O wait until the effect runs."]
  #[must_use]
  fn program<Context, Work>(
    input: impl Borrow<Self::Input>,
    previous: Option<Self::State>,
    limit: u32,
    interpret: impl Fn(Self::Effect) -> Work,
  ) -> impl Effect<Self::State, SingleTransition<Self::State, Self::Effect>, Context>
  where
    Work: Effect<Self::Request, Never, Context>,
  {
    move |services: &mut Context| {
      let Ok(turn) = Self::initialize(input.borrow(), previous);
      Self::run_portable_effects(turn, limit, services, interpret)
    }
  }

  #[doc = "Process one external request and its immediate replies with the same provider."]
  #[must_use]
  fn respond<Context, Work>(
    state: Self::State,
    request: Self::Request,
    limit: u32,
    interpret: impl Fn(Self::Effect) -> Work,
  ) -> impl Effect<Self::State, SingleTransition<Self::State, Self::Effect>, Context>
  where
    Work: Effect<Self::Request, Never, Context>,
  {
    move |services: &mut Context| {
      let Ok(turn) = Self::handle(state, request);
      Self::run_portable_effects(turn, limit, services, interpret)
    }
  }

  #[doc = "Continue a suspended turn in the same execution without reinitializing."]
  #[must_use]
  fn resume<Context, Work>(
    turn: SingleTransition<Self::State, Self::Effect>,
    limit: u32,
    interpret: impl Fn(Self::Effect) -> Work,
  ) -> impl Effect<Self::State, SingleTransition<Self::State, Self::Effect>, Context>
  where
    Work: Effect<Self::Request, Never, Context>,
  {
    move |services: &mut Context| Self::run_portable_effects(turn, limit, services, interpret)
  }

  /// Move owned state through one transition and commit it before returning the effect.
  /// This also works when the driver stores a machine's state in a separate field.
  #[doc = "Uses no services."]
  fn apply_to(
    state: &mut Self::State,
    request: Self::Request,
  ) -> Result<Option<Self::Effect>, Never>
  where
    Self::State: Default,
  {
    let Ok(next) = Self::handle(core::mem::take(state), request);
    *state = next.state;
    Ok(next.effect)
  }

  #[doc = "Commit a small state change before returning work to the caller."]
  #[doc = "Useful when the caller must release a lock before interpreting it."]
  #[doc = "Uses no services."]
  fn observe(&mut self, request: Self::Request) -> Result<Option<Self::Effect>, Never>
  where
    Self: Copy + SingleEffectMachine<State = Self>,
  {
    let Ok(next) = Self::handle(*self, request);
    *self = next.state;
    Ok(next.effect)
  }

  fn run_effects<Context>(
    turn: SingleTransition<Self::State, Self::Effect>,
    limit: u32,
    context: &mut Context,
    perform: impl Fn(&mut Context, Self::Effect) -> Self::Request,
  ) -> Result<Self::State, SingleTransition<Self::State, Self::Effect>> {
    let interpreter = &perform;
    Self::resume(turn, limit, |pending| {
      move |services: &mut Context| Ok(interpreter(services, pending))
    })
    .run(context)
  }

  #[doc = "Run each requested effect through a portable interpreter. Put provider"]
  #[doc = "failures in the reply so the machine handles them like any other request."]
  fn run_portable_effects<Context, Work>(
    mut turn: SingleTransition<Self::State, Self::Effect>,
    limit: u32,
    context: &mut Context,
    interpret: impl Fn(Self::Effect) -> Work,
  ) -> Result<Self::State, SingleTransition<Self::State, Self::Effect>>
  where
    Work: Effect<Self::Request, Never, Context>,
  {
    for _ in 0..limit {
      let SingleTransition { state, effect } = turn;
      let pending = match effect {
        Some(effect_2) => effect_2,
        None => return Ok(state),
      };
      let Ok(reply) = interpret(pending).run(context);
      let Ok(next) = Self::handle(state, reply);
      turn = next;
    }

    let SingleTransition { state, effect } = turn;

    match effect {
      Some(pending) => Err(SingleTransition {
        state,
        effect: Some(pending),
      }),
      None => Ok(state),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SingleTransition<S, E> {
  pub state: S,
  pub effect: Option<E>,
}

#[doc = "Machines whose saved state identifies all outstanding work. Only these"]
#[doc = "machines can safely checkpoint at a budget boundary without saving the"]
#[doc = "separate effect. Initialization owns the recovery policy on the next run."]
pub trait RestorableMachine: SingleEffectMachine {
  #[must_use]
  fn checkpoint<Context, Work>(
    input: impl Borrow<Self::Input>,
    previous: Option<Self::State>,
    limit: u32,
    interpret: impl Fn(Self::Effect) -> Work,
  ) -> impl Effect<Self::State, Never, Context>
  where
    Work: Effect<Self::Request, Never, Context>,
  {
    Self::program(input, previous, limit, interpret).result().map(|turn| match turn {
      Ok(done) => done,
      Err(pending) => pending.state,
    })
  }
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
  use super::*;
  use crate::Service;

  struct Countdown;

  #[derive(Debug, PartialEq, Eq)]
  struct Decrement(u8);

  impl EffectDependencies for Decrement {
    fn services(&self) -> Result<&'static [Service], Never> {
      Ok(&[])
    }
  }

  impl SingleEffectMachine for Countdown {
    type Input = u8;
    type State = u8;
    type Request = u8;
    type Effect = Decrement;

    fn initialize(
      input: &u8,
      _previous: Option<u8>,
    ) -> Result<SingleTransition<u8, Decrement>, Never> {
      next(*input)
    }

    fn handle(_state: u8, reply: u8) -> Result<SingleTransition<u8, Decrement>, Never> {
      next(reply)
    }
  }

  fn next(left: u8) -> Result<SingleTransition<u8, Decrement>, Never> {
    let effect = match left {
      0 => None,
      1..=u8::MAX => Some(Decrement(left)),
    };

    Ok(SingleTransition {
      state: left,
      effect,
    })
  }

  #[test]
  fn applying_a_request_commits_the_state_even_without_an_effect() {
    let mut state = 2;

    assert_eq!(Countdown::apply_to(&mut state, 1), Ok(Some(Decrement(1))));
    assert_eq!(state, 1);
    assert_eq!(Countdown::apply_to(&mut state, 0), Ok(None));
    assert_eq!(state, 0);
  }

  #[test]
  fn a_supplied_machine_can_pause_before_io_and_resume_without_replaying() -> Result<(), &'static str> {
    let count = |Decrement(left)| {
      move |calls: &mut u8| {
        *calls = calls.within_limits_add(1);
        Ok(left.within_limits_subtract(1))
      }
    };
    let mut calls = 0;
    let program = Countdown::program(2, None, 0, count);
    let pending = match program.run(&mut calls) {
      Err(issued) => issued,
      Ok(_) => return Err("lost the pending decrement"),
    };
    assert_eq!(calls, 0);
    assert_eq!(pending.effect, Some(Decrement(2)));

    let finished = Countdown::resume(pending, 2, count).run(&mut calls)
      .map_err(|_| "failed to finish")?;
    assert_eq!((finished, calls), (0, 2));

    let next = Countdown::respond(finished, 1, 1, count).run(&mut calls)
      .map_err(|_| "failed to handle a new request")?;
    assert_eq!((next, calls), (0, 3));
    Ok(())
  }

  #[test]
  fn a_limited_run_keeps_the_pending_effect_and_resumes_in_order() -> Result<(), &'static str> {
    let Ok(first) = Countdown::initialize(&2, None);
    let mut performed = 0_u8;
    let decrement = |Decrement(left)| {
      move |count: &mut u8| {
        *count = count.within_limits_add(1);
        Ok(left.within_limits_subtract(1))
      }
    };
    let pending = match Countdown::run_portable_effects(first, 1, &mut performed, decrement) {
      Err(pending) => pending,
      Ok(_) => return Err("countdown stopped early"),
    };

    assert_eq!(performed, 1);
    assert_eq!(pending.state, 1);
    assert_eq!(pending.effect, Some(Decrement(1)));

    let settled = Countdown::run_portable_effects(pending, 1, &mut performed, decrement)
      .map_err(|_| "countdown did not settle")?;
    assert_eq!(performed, 2);
    assert_eq!(settled, 0);

    let Ok(finished) = Countdown::initialize(&0, None);
    let finished_state = Countdown::run_portable_effects(finished, 0, &mut performed, decrement)
      .map_err(|_| "finished countdown requested an effect")?;
    assert_eq!(finished_state, 0);
    assert_eq!(performed, 2);

    Ok(())
  }
}
