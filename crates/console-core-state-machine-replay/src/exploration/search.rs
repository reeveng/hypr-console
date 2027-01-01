//! Enumerate, sample and shrink histories using owned queues and witnesses.

use super::{Model, replay, run_actions};
use alloc::collections::{BTreeSet, VecDeque};
use alloc::vec::Vec;
use console_core_arithmetic::checked_in;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_number_conversion::{fixed_index, index};
use console_core_state_machine_contract::Fit;
use core::ops::ControlFlow;

use crate::{Observation, transcript};
use console_core_state_machine_contract::{MultiEffectMachine, Never};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
  pub states: u32,
  pub transitions: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
  pub states: u32,
  pub transitions: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exhausted {
  States,
  Transitions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unknown {
  NoActions,
  NoSamples,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict<A, F> {
  Proved(Counts),
  Bounded(Counts, Exhausted),
  Sampled(u64),
  Violated { trace: Vec<A>, fault: F },
  Unknown(Unknown),
}

#[doc = "Reuse the observation checks from verify with a deterministic production machine."]
pub struct Contract<'a, M: MultiEffectMachine, Check> {
  pub input: &'a M::Input,
  pub check: Check,
}

impl<M, Check, Fault> Model for Contract<'_, M, Check>
where
  M: MultiEffectMachine<State: Clone, Request: Clone>,
  Check: Fn(Observation<'_, M>) -> Result<(), Fault>,
{
  type State = M::State;
  type Action = M::Request;
  type Fault = Fault;

  fn initial(&self) -> Result<M::State, Fault> {
    transcript::checked_start::<M, _>(self.input, &self.check)
  }

  fn step(&self, before: &M::State, action: &M::Request) -> Result<M::State, Fault> {
    transcript::checked_step::<M, _>(before, action, &self.check)
  }
}

pub type Report<M> = Verdict<<M as Model>::Action, <M as Model>::Fault>;

struct Walk<S, A> {
  seen: BTreeSet<S>,
  pending: VecDeque<(S, Option<u32>)>,
  parents: Vec<(Option<u32>, A)>,
  counts: Counts,
  limits: Limits,
}

impl<S: Clone + Ord, A: Clone> Walk<S, A> {
  fn visit<F>(&mut self, state: S, parent: Option<u32>, action: &A) -> Result<(), Verdict<A, F>> {
    let capacity = checked_in(self.counts.states, ..self.limits.states);

    match (self.seen.get(&state), capacity) {
      (Some(_), Ok(_)) => return Ok(()),
      (Some(_), Err(_full)) => return Ok(()),
      (None, Err(_full)) => {
        return Err(Verdict::Bounded(self.counts, Exhausted::States));
      }
      (None, Ok(_)) => {}
    }

    let _previous = self.seen.replace(state.clone());
    let position = self.counts.states.within_limits_subtract(1);
    self.parents.push((parent, action.clone()));
    self.pending.push_back((state, Some(position)));
    self.counts.states = self.counts.states.within_limits_add(1);
    Ok(())
  }

  fn witness(&self, parent: Option<u32>, action: &A) -> Result<Vec<A>, Never> {
    let mut trace = alloc::vec![action.clone()];
    let mut current = parent;

    for _ in &self.parents {
      let position = match current {
        None => break,
        Some(number) => number,
      };
      let Ok(at) = index(position);

      match self.parents.get(at) {
        Some((previous, step)) => {
          trace.push(step.clone());
          current = *previous;
        }
        None => break,
      }
    }

    trace.reverse();
    Ok(trace)
  }

  fn advance<M: Model<State = S, Action = A>>(
    &mut self,
    model: &M,
    state: &S,
    parent: Option<u32>,
    action: &A,
  ) -> Result<(), Report<M>> {
    match checked_in(self.counts.transitions, ..self.limits.transitions) {
      Err(_exhausted) => {
        return Err(Verdict::Bounded(self.counts, Exhausted::Transitions));
      }
      Ok(_) => self.counts.transitions = self.counts.transitions.within_limits_add(1),
    }

    match model.step(state, action) {
      Err(fault) => {
        let Ok(trace) = self.witness(parent, action);
        Err(Verdict::Violated { trace, fault })
      }
      Ok(next) => self.visit(next, parent, action),
    }
  }

  fn traverse<M: Model<State = S, Action = A>>(
    &mut self,
    model: &M,
    actions: &[A],
  ) -> Result<(), Report<M>> {
    for _ in 0..self.limits.states {
      let pending = self.pending.pop_front();
      let (state, parent) = match pending {
        Some(node) => node,
        None => break,
      };

      for action in actions {
        self.advance(model, &state, parent, action)?;
      }
    }

    Ok(())
  }
}

#[doc = "Breadth-first search checks even self-loops and edges into visited states."]
#[doc = "The first violation has a shortest witness. Hitting a limit never proves a claim."]
pub fn explore<M: Model<State: Clone + Ord, Action: Clone>>(
  model: &M,
  actions: &[M::Action],
  limits: Limits,
) -> Result<Report<M>, Never> {
  let first = match starting_state(model, actions, limits) {
    Ok(first) => first,
    Err(outcome) => return Ok(outcome),
  };
  let mut walk = Walk {
    seen: BTreeSet::from([first.clone()]),
    pending: VecDeque::from([(first, None)]),
    parents: Vec::new(),
    counts: Counts {
      states: 1,
      transitions: 0,
    },
    limits,
  };

  let result = walk.traverse(model, actions);

  Ok(match result {
    Ok(()) => Verdict::Proved(walk.counts),
    Err(outcome) => outcome,
  })
}

fn starting_state<M: Model>(
  model: &M,
  actions: &[M::Action],
  limits: Limits,
) -> Result<M::State, Report<M>> {
  let first = model.initial().map_err(|fault| Verdict::Violated {
    trace: Vec::new(),
    fault,
  })?;

  match (actions, limits.states) {
    ([], _) => Err(Verdict::Unknown(Unknown::NoActions)),
    (_, 0) => Err(Verdict::Bounded(Counts::default(), Exhausted::States)),
    (_, 1..) => Ok(first),
  }
}

#[doc = "Remove actions only when replay still reports the same failure."]
#[doc = "The replay limit bounds minimization. A zero limit preserves the original witness."]
pub fn sample<'a, M: Model<Action: Clone + 'a, Fault: Eq>>(
  model: &M,
  traces: impl IntoIterator<Item = &'a [M::Action]>,
  replays: u32,
) -> Result<Report<M>, Never> {
  sample_with(model, traces, replays, |_| core::iter::empty())
}

#[doc = "After deleting redundant steps, try simpler values in preference order."]
#[doc = "All deletion and replacement attempts share the same replay budget."]
pub fn sample_with<'a, M, I>(
  model: &M,
  traces: impl IntoIterator<Item = &'a [M::Action]>,
  replays: u32,
  simpler: impl Fn(&M::Action) -> I,
) -> Result<Report<M>, Never>
where
  M: Model<Action: Clone + 'a, Fault: Eq>,
  I: IntoIterator<Item = M::Action>,
{
  let mut count = 0_u64;

  for trace in traces {
    count = count.within_limits_add(1);

    match replay(model, trace) {
      Ok(_) => {}
      Err(fault) => {
        let mut budget = 0..replays;
        let Ok(mut witness) = shrink(model, &[], trace, &fault, &mut budget);
        let Ok(()) = simplify(model, &mut witness, &fault, &mut budget, simpler);
        return Ok(Verdict::Violated {
          trace: witness,
          fault,
        });
      }
    }
  }

  Ok(match count {
    0 => Verdict::Unknown(Unknown::NoSamples),
    1.. => Verdict::Sampled(count),
  })
}

fn shrink<M: Model<Action: Clone, Fault: Eq>>(
  model: &M,
  fixed: &[M::Action],
  trace: &[M::Action],
  fault: &M::Fault,
  budget: &mut core::ops::Range<u32>,
) -> Result<Vec<M::Action>, Never> {
  let reduction = Reduction {
    model,
    fixed,
    fault,
  };
  let mut witness = trace.to_vec();
  let mut position = 0_u32;

  for _ in budget.clone() {
    let trial = reduction.try_deletion(&mut witness, position);

    match trial {
      Ok(()) => {
        let _dropped = witness.pop();
        position = 0;
      }
      Err(Trial::Exhausted) => break,
      Err(Trial::Required) => position = position.within_limits_add(1),
    }

    let _charged = budget.next();
  }

  Ok(witness)
}

enum Trial {
  Exhausted,
  Required,
}

struct Reduction<'a, M: Model> {
  model: &'a M,
  fixed: &'a [M::Action],
  fault: &'a M::Fault,
}

impl<M: Model<Fault: Eq>> Reduction<'_, M> {
  fn try_deletion(&self, witness: &mut [M::Action], position: u32) -> Result<(), Trial> {
    let Ok(at) = index(position);
    let (prefix, tail) = witness.split_at_mut_checked(at).ok_or(Trial::Exhausted)?;
    let (_, rest) = tail.split_first().ok_or(Trial::Exhausted)?;
    let actions = self.fixed.iter().chain(prefix.iter()).chain(rest);

    replay_change(self.model, actions, self.fault)?;
    tail.rotate_left(1);
    Ok(())
  }
}

fn replay_change<'a, M: Model<Action: 'a, Fault: Eq>>(
  model: &M,
  actions: impl IntoIterator<Item = &'a M::Action>,
  fault: &M::Fault,
) -> Result<(), Trial> {
  match run_actions(model, actions) {
    Ok(_) => Err(Trial::Required),
    Err(observed) => {
      let Ok(fit) = Fit::between(&observed, fault);

      match fit {
        Fit::Same => Ok(()),
        Fit::Different => Err(Trial::Required),
      }
    }
  }
}

struct WitnessStep<'a, A> {
  before: &'a [A],
  current: &'a mut A,
  after: &'a [A],
}

impl<'a, A> WitnessStep<'a, A> {
  fn at(witness: &'a mut [A], position: u64) -> Result<Self, Trial> {
    let Ok(at) = index(position);
    let (before, tail) = witness.split_at_mut_checked(at).ok_or(Trial::Exhausted)?;
    let (current, after) = tail.split_first_mut().ok_or(Trial::Exhausted)?;
    Ok(Self {
      before,
      current,
      after,
    })
  }

  fn simplify<M: Model<Action = A, Fault: Eq>, I: IntoIterator<Item = A>>(
    self,
    model: &M,
    fault: &M::Fault,
    budget: &mut core::ops::Range<u32>,
    simpler: &impl Fn(&A) -> I,
  ) -> Result<(), Never> {
    let Self {
      before,
      current,
      after,
    } = self;
    let mut candidates = simpler(current)
      .into_iter()
      .take(budget.len())
      .zip(&mut *budget);
    let replacement = candidates.find_map(|(candidate, _trial)| {
      let actions = before
        .iter()
        .chain(core::iter::once(&candidate))
        .chain(after.iter());

      match replay_change(model, actions, fault) {
        Ok(()) => Some(candidate),
        Err(_changed_outcome) => None,
      }
    });

    match replacement {
      Some(value) => *current = value,
      None => {}
    }

    Ok(())
  }
}

fn simplify<M: Model<Fault: Eq>, I: IntoIterator<Item = M::Action>>(
  model: &M,
  witness: &mut [M::Action],
  fault: &M::Fault,
  budget: &mut core::ops::Range<u32>,
  simpler: impl Fn(&M::Action) -> I,
) -> Result<(), Never> {
  let Ok(length) = fixed_index(witness.len());

  for position in 0..length {
    match budget.len() {
      0 => break,
      1.. => {}
    }

    let candidate = WitnessStep::at(witness, position);
    let step = match candidate {
      Ok(step) => step,
      Err(_end) => break,
    };
    let Ok(()) = step.simplify(model, fault, budget, &simpler);
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cases {
  pub depth: u16,
  pub samples: u32,
  pub replays: u32,
}

#[doc = "Generate fixed-length suffixes in alphabet order, including repeated actions."]
#[doc = "Keep the setup prefix during reduction. Only one history is stored at a time."]
#[doc = "Even a complete pass at this depth reports Sampled, never Proved."]
pub fn generate<M: Model<Action: Clone, Fault: Eq>>(
  model: &M,
  prefix: &[M::Action],
  actions: &[M::Action],
  cases: Cases,
) -> Result<Report<M>, Never> {
  match (cases.samples, cases.depth, actions) {
    (0, _, _) => Ok(Verdict::Unknown(Unknown::NoSamples)),
    (_, 1.., []) => Ok(Verdict::Unknown(Unknown::NoActions)),
    _ => generate_suffixes(model, prefix, actions, cases),
  }
}

fn generate_suffixes<M: Model<Action: Clone, Fault: Eq>>(
  model: &M,
  prefix: &[M::Action],
  actions: &[M::Action],
  cases: Cases,
) -> Result<Report<M>, Never> {
  let Ok(depth) = index(cases.depth);
  let mut suffixes = Suffixes {
    actions,
    digits: core::iter::repeat_n(actions, depth).collect(),
  };
  let mut suffix = Vec::with_capacity(suffixes.digits.len());
  let mut count = 0_u64;

  for _ in 0..cases.samples {
    suffix.clear();
    suffix.extend(
      suffixes
        .digits
        .iter()
        .flat_map(|choices| choices.first())
        .cloned(),
    );
    count = count.within_limits_add(1);

    match run_actions(model, prefix.iter().chain(&suffix)) {
      Ok(_) => {}
      Err(fault) => {
        let Ok(reduced) = shrink(model, prefix, &suffix, &fault, &mut (0..cases.replays));
        let mut trace = prefix.to_vec();
        trace.extend(reduced);
        return Ok(Verdict::Violated { trace, fault });
      }
    }

    let Ok(progress) = suffixes.advance();

    match progress {
      ControlFlow::Continue(()) => {}
      ControlFlow::Break(()) => break,
    }
  }

  Ok(Verdict::Sampled(count))
}

struct Suffixes<'a, A> {
  actions: &'a [A],
  digits: Vec<&'a [A]>,
}

impl<A> Suffixes<'_, A> {
  fn advance(&mut self) -> Result<ControlFlow<()>, Never> {
    for choices in self.digits.iter_mut().rev() {
      match choices.split_first() {
        Some((_, rest @ [_, ..])) => {
          *choices = rest;
          return Ok(ControlFlow::Continue(()));
        }
        Some((_, [])) | None => *choices = self.actions,
      }
    }

    Ok(ControlFlow::Break(()))
  }
}
