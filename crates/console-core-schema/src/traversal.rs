//! Run a finite list of schema operations in order. A turn owns at most one
//! outstanding effect. The synchronous runner delivers its reply before
//! advancing. Failure drops the partial batch and prevents later requests.

use super::{Effect, Never};
use alloc::vec::Vec;
use console_core_state_machine::{EffectDependencies, SingleEffectMachine, SingleTransition};

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
  TooManyRequests,
  Interrupted,
  Operation(E),
}

struct Progress<'a, W, V> {
  pending: &'a [W],
  collected: Vec<V>,
}

type Turn<'a, W, V, E> = SingleTransition<Result<Progress<'a, W, V>, E>, W>;

impl<'a, W: Copy, V> Progress<'a, W, V> {
  fn accept<E>(mut self, reply: Result<V, E>) -> Result<Turn<'a, W, V, E>, Never> {
    let remaining = match self.pending.split_first() {
      Some((_, rest)) => rest,
      None => return self.next(),
    };

    match reply {
      Ok(value) => {
        self.collected.push(value);
        self.pending = remaining;
        self.next()
      }
      Err(error) => Ok(SingleTransition {
        state: Err(error),
        effect: None,
      }),
    }
  }

  fn next<E>(self) -> Result<Turn<'a, W, V, E>, Never> {
    Ok(SingleTransition {
      effect: self.pending.first().copied(),
      state: Ok(self),
    })
  }
}

struct Traverse<'a, W, V, E>(core::marker::PhantomData<(&'a W, V, E)>);

#[doc = "Owner = one caller of collect"]
#[doc = "Lifetime = 4294967295 replies at most, bounded by the checked input length"]
#[doc = "Cost = 1 outstanding operation and at most one result per item"]
#[doc = "Failure = stop at the first error and drop earlier results"]
#[doc = "Recovery = resume the pending turn in the same execution"]
#[doc = "Late events = the synchronous driver cannot overlap requests and terminal states ignore replies"]
#[doc = "Authorize Initialize by caller -> Effect"]
#[doc = "Authorize Ok by interpreter -> Effect"]
#[doc = "Authorize Err by interpreter -> none"]
impl<'a, W: EffectDependencies + Copy, V, E> SingleEffectMachine for Traverse<'a, W, V, E> {
  type Input = &'a [W];
  type Effect = W;
  type State = Result<Progress<'a, W, V>, E>;
  type Request = Result<V, E>;

  fn initialize(
    input: &&'a [W],
    previous: Option<Self::State>,
  ) -> Result<Turn<'a, W, V, E>, Never> {
    match previous {
      None => Progress {
        pending: input,
        collected: Vec::with_capacity(input.len()),
      }
      .next(),
      Some(Ok(saved)) => saved.next(),
      Some(Err(error)) => Ok(SingleTransition {
        state: Err(error),
        effect: None,
      }),
    }
  }

  fn handle(state: Self::State, reply: Self::Request) -> Result<Turn<'a, W, V, E>, Never> {
    let progress = match state {
      Ok(progress) => progress,
      Err(error) => {
        return Ok(SingleTransition {
          state: Err(error),
          effect: None,
        });
      }
    };
    progress.accept(reply)
  }
}

#[doc = "One step per request. No work occurs until the caller supplies the provider."]
#[must_use = "run the ordered requests with their provider"]
pub fn collect<W: EffectDependencies + Copy, V, E, C, Task: Effect<V, E, C>>(
  requests: &[W],
  interpret: impl Fn(W) -> Task,
) -> impl Effect<Vec<V>, Failure<E>, C> {
  move |context: &mut C| {
    let limit = u32::try_from(requests.len()).map_err(|_| Failure::TooManyRequests)?;
    let program = Traverse::program(requests, None, limit, |work| interpret(work).result());
    let state = program.run(context).map_err(|_| Failure::Interrupted)?;
    let done = state.map_err(Failure::Operation)?;
    Ok(done.collected)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Clone, Copy, PartialEq, Eq, Debug)]
  struct Read(u8);

  impl EffectDependencies for Read {
    fn services(&self) -> Result<&'static [console_core_state_machine::Service], Never> {
      Ok(&[])
    }
  }

  #[test]
  fn failure_stops_the_machine_without_issuing_later_reads() {
    let mut trace = Vec::new();
    let effect = collect(&[Read(1), Read(2), Read(3)], |Read(n)| {
      move |log: &mut Vec<u8>| {
        log.push(n);

        match n {
          2 => Err("offline"),
          _ => Ok(n),
        }
      }
    });
    assert!(trace.is_empty());
    assert_eq!(effect.run(&mut trace), Err(Failure::Operation("offline")));
    assert_eq!(trace, [1, 2]);
  }

  #[test]
  fn resume_continues_at_the_next_effect_without_replaying_work() -> Result<(), &'static str> {
    let requests = [Read(1), Read(2)];
    let Ok(start) = Traverse::<_, u8, Never>::initialize(&requests.as_slice(), None);
    let mut trace = Vec::new();
    let read = |log: &mut Vec<u8>, Read(n)| {
      log.push(n);
      Ok(n)
    };
    let pending = match Traverse::run_effects(start, 1, &mut trace, read) {
      Err(turn) => turn,
      Ok(_) => return Err("unexpected completion after one step"),
    };
    assert_eq!(pending.effect, Some(Read(2)));
    let done = Traverse::run_effects(pending, 1, &mut trace, read);
    assert!(matches!(done, Ok(Ok(Progress { pending: [], .. }))));
    assert_eq!(trace, [1, 2]);
    Ok(())
  }
}
