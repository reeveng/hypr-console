//! Run batches of bounded portable transitions with host-owned effect handling.
//!
//! A trusted application registers a table or portable map kernel and assigns a
//! workload name. The compute owner can use that name and the ready-lane count
//! to reuse placement measurements. Host effects run only after the owner has
//! published a complete transition reply and the host has authorized every lane.
//! Each effect reply resumes only its requesting lane. Pending lanes retain their
//! own transition budgets while other ready lanes are dispatched.

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::{fmt, io};

use console_core_effect::async_effect::{JoinMode, ScopedDriver};
use console_core_effect::{Cause, Effect, Exit};
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index};

use super::effect::{Compute, ComputeError, Program};
use super::{MAX_WORDS, Map, MapProgram, Target, Workload};

crate::compute_map! {
  static TABLE_KERNEL = [64, 1, 1] |item| {
    let Ok(lane): Result<u32, Never> = item.index();
    let Ok(width): Result<u32, Never> = item.extent(0);
    let Ok(states): Result<u32, Never> = item.param(0);
    let Ok(events): Result<u32, Never> = item.param(1);
    let Ok(state): Result<u32, Never> = item.word(u32::wrapping_mul(2, lane));
    let Ok(event): Result<u32, Never> = item.word(u32::wrapping_add(u32::wrapping_mul(2, lane), 1));

    let remaining_states: u32 = u32::saturating_sub(states, state);
    let remaining_events: u32 = u32::saturating_sub(events, event);
    let remaining: u32 = u32::min(remaining_states, remaining_events);

    match remaining {
      0u32 => { return 0u32; }
      _ => {}
    }

    let row: u32 = u32::wrapping_mul(state, events);
    let address: u32 = u32::wrapping_add(u32::wrapping_mul(2, width), u32::wrapping_add(row, event));
    let Ok(decision): Result<u32, Never> = item.word(address);
    decision
  }
}

pub struct TransitionTable {
  states: NonZeroU32,
  events: NonZeroU32,
  decisions: Vec<u32>,
}

impl TransitionTable {
  #[doc = "Provide one decision word per state/event pair in state-major order."]
  pub fn new(states: NonZeroU32, events: NonZeroU32, decisions: Vec<u32>) -> Result<Self, Error> {
    let Ok(length) = fixed_index(decisions.len());
    let expected = u64::from(states.get()).saturating_mul(u64::from(events.get()));

    match (length.cmp(&expected), length.cmp(&u64::from(MAX_WORDS))) {
      (Ordering::Equal, Ordering::Equal | Ordering::Less) => Ok(Self {
        states,
        events,
        decisions,
      }),
      _ => Err(Error::InvalidTable),
    }
  }

  #[doc = "Emit the trusted shader shared by all transition tables."]
  pub fn glsl() -> io::Result<String> {
    TABLE_KERNEL.glsl()
  }

  fn decision(&self, input: Continuation) -> Result<u32, Rejected> {
    match (input.state.cmp(&self.states.get()), input.event.cmp(&self.events.get())) {
      (Ordering::Less, Ordering::Less) => {}
      _ => return Err(Rejected),
    }

    let row = input.state.checked_mul(self.events.get()).ok_or(Rejected)?;
    let word = row.checked_add(input.event).ok_or(Rejected)?;
    let Ok(position) = index(word);
    self.decisions.get(position).copied().ok_or(Rejected)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Continuation {
  pub state: u32,
  pub event: u32,
}

pub enum Decision<E, R> {
  Continue(Continuation),
  Complete(u32),
  Perform(Effect<Continuation, E, R>),
  Reject,
}

#[derive(Clone, Copy)]
pub struct Limits {
  #[doc = "Maximum number of transitions for each lane."]
  pub rounds: NonZeroU32,
  #[doc = "Maximum number of running host effects in this batch."]
  pub concurrent_effects: NonZeroU32,
}

#[derive(Debug)]
pub enum Error {
  Compute(ComputeError),
  BatchTooLarge,
  InvalidTable,
  RoundsExhausted,
  InvalidReply,
}

impl fmt::Display for Error {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Compute(error) => error.fmt(out),
      Self::InvalidTable => {
        out.write_str("portable machine transition table has an invalid shape")
      }
      Self::BatchTooLarge => out.write_str("portable machine batch exceeds the arena limit"),
      Self::RoundsExhausted => out.write_str("portable machine exhausted its transition budget"),
      Self::InvalidReply => {
        out.write_str("portable machine received an invalid transition reply")
      }
    }
  }
}

impl std::error::Error for Error {}

impl From<Error> for ComputeError {
  fn from(error: Error) -> Self {
    match error {
      Error::Compute(compute) => compute,
      transition @ (Error::BatchTooLarge
      | Error::InvalidTable
      | Error::RoundsExhausted
      | Error::InvalidReply) => Self::Dispatch(io::Error::other(transition)),
    }
  }
}

type Authorize<E, R> = dyn Fn(Continuation, u32) -> Decision<E, R> + Send + Sync;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the effect runtime gives each run shared services and the projection selects the compute service for the pending dispatch"
  )
)]
pub struct Machine<E, R> {
  workload: &'static str,
  program: Program,
  table: Option<TransitionTable>,
  compute: fn(&Arc<R>) -> Arc<Compute>,
  authorize: Box<Authorize<E, R>>,
}

#[derive(Clone, Copy)]
enum Slot {
  Ready(Continuation, NonZeroU32),
  Waiting(NonZeroU32),
  Complete(u32),
}

struct ReadyLane {
  position: u64,
  state: Continuation,
  budget: NonZeroU32,
}

struct Rejected;

type LaneEffect<E, R> = Effect<(u64, Continuation), E, R>;

struct Authorized<E, R> {
  ready: u64,
  effects: Vec<LaneEffect<E, R>>,
}

impl<E, R> Machine<E, R>
where
  E: From<Error> + Send + 'static,
  R: Send + Sync + 'static,
{
  #[doc = "Register a trusted portable kernel and its CPU authorization function."]
  #[doc = "Each lane reads its state and event from consecutive words. The kernel only proposes a decision word."]
  #[doc = "The authorization function validates that word against the current continuation and may construct a typed effect using host authority. It must not perform an effect itself."]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the runtime supplies shared services and the projection retains the selected compute service until the request finishes"
    )
  )]
  pub fn new(
    workload: &'static str,
    program: Program,
    compute: fn(&Arc<R>) -> Arc<Compute>,
    authorize: impl Fn(Continuation, u32) -> Decision<E, R> + Send + Sync + 'static,
  ) -> Result<Self, console_core_never::Never> {
    Ok(Self {
      workload,
      program,
      table: None,
      compute,
      authorize: Box::new(authorize),
    })
  }

  #[doc = "Use a bounded state/event table. The host checks returned decisions against the registered table before authorization."]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the runtime supplies shared services and the projection retains the selected compute service until the request finishes"
    )
  )]
  pub fn from_table(
    workload: &'static str,
    table: TransitionTable,
    spirv: Option<PathBuf>,
    compute: fn(&Arc<R>) -> Arc<Compute>,
    authorize: impl Fn(Continuation, u32) -> Decision<E, R> + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    Ok(Self {
      workload,
      program: Program {
        kernel: &TABLE_KERNEL,
        spirv,
      },
      table: Some(table),
      compute,
      authorize: Box::new(authorize),
    })
  }

  #[doc = "Run a bounded group of independent machines, returning results in input order."]
  #[doc = "Each dispatch batches only ready lanes. An effect reply makes its lane ready independently."]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the reusable effect recipe retains the registered machine and lends it to each run without copying its transition table"
    )
  )]
  pub fn run(self, initial: Vec<Continuation>, limits: Limits) -> Effect<Vec<u32>, E, R> {
    let machine = Arc::new(self);
    Effect::with_scoped_driver(move |driver| {
      let active = Arc::clone(&machine);
      let slots = initial
        .iter()
        .map(|state| Slot::Ready(*state, limits.rounds))
        .collect();
      Box::pin(async move { active.schedule(driver, slots, limits).await })
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the scheduler returns the typed Exit of the batch"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "each dispatch retains the registered kernel independently until the compute owner completes it"
    )
  )]
  async fn schedule(
    self: &Arc<Self>,
    driver: &ScopedDriver<E, R>,
    mut slots: Vec<Slot>,
    limits: Limits,
  ) -> Exit<Vec<u32>, E> {
    let Ok(capacity) = index(limits.concurrent_effects.get());
    let Ok(mut ready_count) = fixed_index(slots.len());
    let transitions = u128::from(ready_count).saturating_mul(u128::from(limits.rounds.get()));
    let turns = transitions.saturating_mul(2).saturating_add(1);
    let mut queued = VecDeque::new();
    let mut pending = Vec::new();

    for _ in 0..turns {
      'launch: for _ in pending.len()..capacity {
        let effect: LaneEffect<E, R> = match queued.pop_front() {
          Some(effect) => effect,
          None => break 'launch,
        };

        match driver.run(effect.fork_scoped()).await {
          Exit::Success(fiber) => pending.push(fiber),
          Exit::Failure(fault) => return Exit::Failure(fault),
        }
      }

      let mode = match ready_count {
        0 => JoinMode::Wait,
        1.. => JoinMode::Ready,
      };

      match driver.join_ready(&mut pending, mode).await {
        Exit::Success(replies) => {
          for (position, state) in replies {
            let Ok(offset) = index(position);
            let slot = match slots.get_mut(offset) {
              Some(slot) => slot,
              None => return Self::fail(Error::InvalidReply),
            };

            match *slot {
              Slot::Waiting(budget) => {
                *slot = Slot::Ready(state, budget);
                ready_count = ready_count.saturating_add(1);
              }
              Slot::Ready(_, _) | Slot::Complete(_) => return Self::fail(Error::InvalidReply),
            }
          }
        }
        Exit::Failure(fault) => return Exit::Failure(fault),
      }

      match (pending.len().cmp(&capacity), queued.len()) {
        (Ordering::Less, 1..) => continue,
        _ => {}
      }

      let ready: Vec<_> = slots
        .iter()
        .enumerate()
        .filter_map(|(offset, slot)| match slot {
          Slot::Ready(state, budget) => {
            let Ok(position) = fixed_index(offset);
            Some(ReadyLane {
              position,
              state: *state,
              budget: *budget,
            })
          }
          Slot::Waiting(_) | Slot::Complete(_) => None,
        })
        .collect();

      match ready.as_slice() {
        [] => {
          let result: Result<Vec<_>, _> = slots
            .iter()
            .map(|slot| match slot {
              Slot::Complete(answer) => Ok(*answer),
              Slot::Waiting(_) | Slot::Ready(_, _) => Err(Error::InvalidReply),
            })
            .collect();
          return match result {
            Ok(values) => Exit::Success(values),
            Err(error) => Self::fail(error),
          };
        }
        [_, ..] => {}
      }

      let dispatch = match self.dispatch(&ready) {
        Ok(dispatch) => dispatch,
        Err(error) => return Self::fail(error),
      };
      let replies = match driver.run(dispatch).await {
        Exit::Success(replies) => replies,
        Exit::Failure(fault) => return Exit::Failure(fault),
      };

      match self.authorize_wave(&mut slots, &ready, replies) {
        Ok(Authorized {
          ready: continuing,
          effects,
        }) => {
          ready_count = continuing;
          queued.extend(effects);
        }
        Err(error) => return Self::fail(error),
      }
    }

    Self::fail(Error::RoundsExhausted)
  }

  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "constructs the typed failure Exit of the batch"
    )
  )]
  fn fail<A>(error: Error) -> Exit<A, E> {
    Exit::Failure(Cause::Fail(E::from(error)))
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the compute owner runs this request with the registered program and shader path alive for its entire lifetime"
    )
  )]
  fn dispatch(self: &Arc<Self>, ready: &[ReadyLane]) -> Result<Effect<Vec<u32>, E, R>, Error> {
    let (table_words, parameters): (&[u32], [u32; 2]) = match &self.table {
      Some(table) => (
        table.decisions.as_slice(),
        [table.states.get(), table.events.get()],
      ),
      None => (&[], [0; 2]),
    };
    let Ok(count) = fixed_index(ready.len());
    let Ok(table_length) = fixed_index(table_words.len());
    let arena = count.saturating_mul(3).saturating_add(table_length);

    match arena.cmp(&u64::from(MAX_WORDS)) {
      Ordering::Equal | Ordering::Less => {}
      Ordering::Greater => return Err(Error::BatchTooLarge),
    }

    let Ok(width) = fitted::<u64, u32>(count);
    let input: Vec<_> = ready
      .iter()
      .flat_map(|lane| [lane.state.state, lane.state.event])
      .chain(table_words.iter().copied())
      .collect();
    let kernel = Arc::clone(self);
    Ok(Compute::execute_with(
      Workload {
        effect: self.workload,
        size: count,
      },
      move |target: Target<'_>| {
        super::map(
          target,
          Map {
            program: MapProgram {
              kernel: kernel.program.kernel,
              spirv: kernel.program.spirv.as_deref(),
            },
            input: &input,
            dimensions: [width, 1, 1],
            parameters,
          },
        )
      },
      self.compute,
      |error| E::from(Error::Compute(error)),
    ))
  }

  fn authorize_wave(
    &self,
    slots: &mut [Slot],
    ready: &[ReadyLane],
    words: Vec<u32>,
  ) -> Result<Authorized<E, R>, Error> {
    match words.len().cmp(&ready.len()) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => return Err(Error::InvalidReply),
    }

    let mut effects = Vec::new();
    let mut continuing = 0_u64;

    for (lane, word) in ready.iter().zip(words) {
      match &self.table {
        Some(table) => {
          let expected = table
            .decision(lane.state)
            .map_err(|Rejected| Error::InvalidReply)?;

          match expected.cmp(&word) {
            Ordering::Equal => {}
            Ordering::Less | Ordering::Greater => return Err(Error::InvalidReply),
          }
        }
        None => {}
      }

      let position = lane.position;
      let Ok(offset) = index(position);
      let slot = slots.get_mut(offset).ok_or(Error::InvalidReply)?;
      *slot = match (self.authorize)(lane.state, word) {
        Decision::Continue(next) => {
          let budget = lane
            .budget
            .get()
            .checked_sub(1)
            .and_then(NonZeroU32::new)
            .ok_or(Error::RoundsExhausted)?;
          continuing = continuing.saturating_add(1);
          Slot::Ready(next, budget)
        }
        Decision::Complete(answer) => Slot::Complete(answer),
        Decision::Perform(effect) => {
          let budget = lane
            .budget
            .get()
            .checked_sub(1)
            .and_then(NonZeroU32::new)
            .ok_or(Error::RoundsExhausted)?;
          effects.push(effect.map(move |reply| (position, reply)));
          Slot::Waiting(budget)
        }
        Decision::Reject => return Err(Error::InvalidReply),
      };
    }

    Ok(Authorized {
      ready: continuing,
      effects,
    })
  }
}
