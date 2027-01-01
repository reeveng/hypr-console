//! Work that does not depend on itself, spread across the cores.
//!
//! A folder of photographs wants a picture made of each, a list of icons wants
//! each one decoded, and the checks that run on an emulated handheld each want a
//! handheld of their own. None of the pieces reads another's answer, and each of
//! them was done one after another on a machine with eight cores and seven of
//! them idle. [`map`] is the one call for that: a list in, a function
//! over one item, the answers out in the order the items were.
//!
//! **It is rayon's shape and not rayon.** `par_iter().map().collect()` is the
//! right idea and a work-stealing pool is more than a list of independent pieces
//! needs: the workers claim successive indices in one borrowed list. A slow
//! item holds up one core, and the others can keep claiming work. The atomic
//! index governs only which worker gets each item. The scope lends the
//! immutable list to every worker and joins them before returning.
//!
//! [`map`] uses one worker per core, limited by the number of items. Decoders with
//! a caller-supplied thread budget use [`map_with_threads`] for borrowed tile
//! columns or [`FifoPool`] for pictures that outlive the call that submits them.
//! [`for_each`] runs independent effects with the given worker limit and
//! returns each effect's typed result in input order. A failed effect stays
//! in its slot and the other effects still run.
//!
//! Supply a worker provider with `map(items, each).provide(workers)` or use
//! `cores.run(map(items, each))` for a fixed budget.
//!
//! **The thread that asked is one of them.** It would only wait for the others
//! otherwise, so it takes from the queue like they do, and one fewer thread is
//! started. A list of one is done where it was asked for, with no thread
//! started at all, and so is any list on a machine of one core.
//!
//! **A piece that panics is an answer with a piece missing.** The rest are
//! finished and joined, because a scope does not end while anything it started
//! is running, and then the whole call says [`Error::Defect`] rather than handing
//! back a list shorter than the one it was given.
//!
//! This is not where a thread that listens goes. A socket read for as long as a
//! program runs is `console_program_lifetime::threads`, and it is started once
//! and let go of; this is work that ends, and it is waited for.

use std::fmt;
use std::iter;
use std::num::NonZeroU32;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use crate::Effect;
use console_core_concurrency::{Failed, ScopedThreads, Worker, WorkerState, Workers};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

mod fifo;
mod inbox;
mod latest;
mod lifecycle;
mod work_queue;
pub use fifo::FifoPool;
pub use latest::{Latest, LatestReceiver, LatestSender, LatestValue, Unsubmitted, WorkerStopped};
pub use work_queue::WorkQueue;

#[derive(Default)]
pub struct HostWorkers {
  ids: console_core_randomness::SharedRegistry,
}

impl From<console_core_randomness::SharedRegistry> for HostWorkers {
  fn from(ids: console_core_randomness::SharedRegistry) -> Self {
    Self { ids }
  }
}

impl HostWorkers {
  pub fn identifiers(&self) -> Result<&console_core_randomness::SharedRegistry, Never> {
    Ok(&self.ids)
  }

  #[doc = "Run one independent worker group. For a longer session, reuse a host."]
  pub fn run<Value, Failure>(
    effect: impl crate::Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    crate::Effect::run(effect.provide(Self::default()), &mut ())
  }
}

impl Workers for HostWorkers {
  type StartError = std::io::Error;

  fn scoped_threads(&self) -> Result<ScopedThreads, Never> {
    Ok(ScopedThreads::Host)
  }

  fn parallelism(&self) -> Result<std::num::NonZeroU32, Never> {
    let Ok(count) = threads();

    Ok(match std::num::NonZeroU32::new(count) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => std::num::NonZeroU32::MIN,
    })
  }

  fn start(&self, name: String, work: impl FnOnce() + Send + 'static) -> std::io::Result<Worker> {
    let id = self.ids.identifier()?;
    let started = thread::Builder::new().name(name).spawn(work)?;

    let Ok(worker) = Worker::with_completion(
      id,
      started,
      |handle| Ok(WorkerState::from(handle.is_finished())),
      |handle| handle.join().map_err(|_panicked| Failed),
    );

    Ok(worker)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
  Defect,
}

impl fmt::Display for Error {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Error::Defect => write!(
        formatter,
        "a piece of the work panicked, so the answer is missing a piece"
      ),
    }
  }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cores {
  counted: NonZeroU32,
}

impl Cores {
  /// Supply this batch's worker budget for the duration of a scoped effect.
  pub fn run<Value, Failure>(
    self,
    work: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    work.provide(self).run(&mut ())
  }

  /// A batch with zero items still has its caller and spawns no threads.
  pub fn for_batch(width: u32) -> Result<Self, Never> {
    match NonZeroU32::new(width) {
      Some(count) => Self::limited(count),
      None => Self::one(),
    }
  }

  pub fn one() -> Result<Cores, Never> {
    Ok(Cores {
      counted: NonZeroU32::MIN,
    })
  }

  pub fn limited(limit: NonZeroU32) -> Result<Cores, Never> {
    Ok(Cores { counted: limit })
  }

  /// Apply a workload-specific ceiling without increasing the provider's grant.
  pub fn up_to(self, maximum: NonZeroU32) -> Result<Cores, Never> {
    Self::limited(self.counted.min(maximum))
  }

  pub fn count(self) -> Result<NonZeroU32, Never> {
    Ok(self.counted)
  }
}

impl Workers for Cores {
  type StartError = std::io::Error;

  fn scoped_threads(&self) -> Result<ScopedThreads, Never> {
    Ok(ScopedThreads::Host)
  }

  fn parallelism(&self) -> Result<NonZeroU32, Never> {
    self.count()
  }

  fn start(&self, name: String, work: impl FnOnce() + Send + 'static) -> std::io::Result<Worker> {
    HostWorkers::default().start(name, work)
  }
}

#[must_use = "the batch runs only when supplied with a worker provider"]
pub fn map<T, R, F, Executor: Workers>(
  items: &[T],
  each: F,
) -> impl Effect<Vec<R>, Error, Executor>
where
  T: Sync,
  R: Send,
  F: Fn(&T) -> R + Sync,
{
  map_with_threads(items, each).map_error(|_panic| Error::Defect)
}

#[must_use = "the batch runs only when supplied with a worker provider"]
pub fn for_each<Item, Reply, Failure, Executor: Workers>(
  items: &[Item],
  effect: impl Fn(&Item) -> Result<Reply, Failure> + Sync,
) -> impl Effect<Vec<Result<Reply, Failure>>, Error, Executor>
where
  Item: Sync,
  Reply: Send,
  Failure: Send,
{
  map(items, effect)
}

/// Preserve the original panic payload for callers that resume unwinding.
#[must_use = "the batch runs only when supplied with a worker provider"]
pub fn map_with_threads<T, R, F, Executor: Workers>(
  items: &[T],
  each: F,
) -> impl Effect<Vec<R>, Box<dyn std::any::Any + Send>, Executor>
where
  T: Sync,
  R: Send,
  F: Fn(&T) -> R + Sync,
{
  move |executor: &mut Executor| {
    let Ok(mode) = executor.scoped_threads();
    let width = match mode {
      ScopedThreads::CallerOnly => NonZeroU32::MIN,
      ScopedThreads::Host => {
        let Ok(limit) = executor.parallelism();
        limit
      }
    };
    scoped_batch(width.get(), items, each)
  }
}

fn scoped_batch<T, R, F>(width: u32, items: &[T], each: F) -> thread::Result<Vec<R>>
where
  T: Sync,
  R: Send,
  F: Fn(&T) -> R + Sync,
{
  let Ok(many) = fitted::<_, u32>(items.len());
  let workers = width.min(many);
  let cursor = AtomicU64::new(0);
  let (next, apply) = (&cursor, &each);

  let finished = thread::scope(|scope| {
    let mut started = Vec::new();

    for _ in 1..workers {
      match thread::Builder::new().spawn_scoped(scope, move || drain(items, next, apply)) {
        Ok(worker) => started.push(worker),
        Err(_caller_will_drain_remaining_items) => break,
      }
    }

    let here = catch_unwind(AssertUnwindSafe(|| drain(items, next, apply)));

    let outcomes = iter::once(here)
      .chain(started.into_iter().map(|worker| worker.join()))
      .collect::<Vec<_>>();

    outcomes
  });

  let mut answered = Vec::new();

  for worker in finished {
    let Ok(done) = worker?;
    answered.extend(done);
  }

  answered.sort_by_key(|(at, _)| *at);

  Ok(answered.into_iter().map(|(_, answer)| answer).collect())
}

fn threads() -> Result<u32, Never> {
  match thread::available_parallelism() {
    Ok(threads) => fitted::<_, u32>(threads.get()),
    Err(_the_machine_will_not_say) => Ok(1),
  }
}

fn drain<T, R, F>(items: &[T], next: &AtomicU64, each: &F) -> Result<Vec<(u64, R)>, Never>
where
  F: Fn(&T) -> R,
{
  let mut done = Vec::new();

  for _ in items {
    let claimed =
      match next.try_update(Ordering::Relaxed, Ordering::Relaxed, |at| at.checked_add(1)) {
        Ok(claimed) => claimed,
        Err(_reached_the_end) => break,
      };
    let Ok(position) = index(claimed);
    let item = match items.get(position) {
      Some(item) => item,
      None => break,
    };

    done.push((claimed, each(item)));
  }

  Ok(done)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
  use console_core_time::Duration;
  use console_operating_system_waiting::{Outcome, Ready, Schedule, until};
  use std::collections::BTreeSet;
  use std::sync::mpsc::sync_channel;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn a_host_worker_reports_completion_after_its_work_ends() -> Result<(), Failure> {
    let (release, waiting) = sync_channel::<()>(1);
    let worker = HostWorkers::default().start("completion fixture".to_owned(), move || {
      let _released = waiting.recv_timeout(Duration::from_secs(5));
    })?;

    assert_eq!(worker.state(), Ok(WorkerState::Pending));
    release.send(())?;

    let Ok(patience) = Schedule::asking_every(Duration::from_secs(2), Duration::from_millis(1));
    let Ok(outcome) = console_operating_system_waiting::clock::LiveClock::run(until(patience, || {
      let Ok(state) = worker.state();

      Ok(match state {
        WorkerState::Finished => Ready::Yes,
        WorkerState::Pending => Ready::NotYet,
      })
    }));

    assert_eq!(outcome, Outcome::Happened);
    assert_eq!(worker.join(), Ok(()));

    Ok(())
  }

  #[test]
  fn an_algorithm_can_only_narrow_the_available_worker_budget() {
    let four = NonZeroU32::MIN.within_limits_add(3);
    let Ok(one) = Cores::one();
    let Ok(grant) = Cores::limited(four);
    assert_eq!(one.up_to(four), Ok(one));
    assert_eq!(grant.up_to(NonZeroU32::MIN), Ok(one));
    assert_eq!(grant.up_to(four), Ok(grant));
  }

  #[test]
  fn the_answers_come_back_in_the_order_the_items_went_in() -> Result<(), Failure> {
    let items: Vec<u32> = (0..500).collect();
    let Ok(cores) = Cores::limited(NonZeroU32::MIN.within_limits_add(3));

    let answered = cores.run(map(&items, |item| item.within_limits_multiply(2)))?;

    assert_eq!(
      answered,
      items
        .iter()
        .map(|item| item.within_limits_multiply(2))
        .collect::<Vec<u32>>()
    );

    Ok(())
  }

  #[test]
  fn providing_a_serial_executor_defers_work_and_keeps_it_on_the_caller() {
    let calls = AtomicU64::new(0);
    let work = map(&[1, 2, 3], |_| {
      let _previous = calls.fetch_add(1, Ordering::SeqCst);
      thread::current().id()
    })
    .provide(console_core_concurrency::Serial);

    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(work.run(&mut ()), Ok(vec![thread::current().id(); 3]));
    assert_eq!(calls.load(Ordering::SeqCst), 3);
  }

  #[test]
  fn nothing_to_do_is_nothing_done() {
    let items: Vec<u32> = Vec::new();
    let Ok(cores) = Cores::limited(NonZeroU32::MIN.within_limits_add(3));

    assert_eq!(cores.run(map(&items, |item| *item)), Ok(Vec::new()));
  }

  #[test]
  fn each_effect_returns_its_reply_or_failure_in_input_order() -> Result<(), Failure> {
    let limit = NonZeroU32::new(2).ok_or("invalid test concurrency limit")?;
    let Ok(cores) = Cores::limited(limit);
    let effect = |&item: &u32| match item {
      0 => Err("zero"),
      1..=u32::MAX => Ok(item.wrapping_mul(2)),
    };
    let replies = cores.run(for_each(&[5, 0, 2, 7], effect))?;
    let empty = cores.run(for_each(&[], effect))?;
    assert_eq!(replies, [Ok(10), Err("zero"), Ok(4), Ok(14)]);
    assert_eq!(empty, []);

    Ok(())
  }

  #[test]
  fn the_pieces_run_on_more_than_one_thread_where_there_is_more_than_one_core()
  -> Result<(), Failure> {
    let Ok(cores) = Cores::limited(NonZeroU32::MIN.within_limits_add(3));
    let used = threads_used(cores)?;

    assert_eq!(
      used,
      cores.counted.get().min(8),
      "one thread per core, and every one of them used"
    );

    Ok(())
  }

  #[test]
  fn the_width_is_the_count_it_was_handed_rather_than_one_it_takes_again() -> Result<(), Failure>
  {
    let two = threads_used(Cores {
      counted: NonZeroU32::MIN.within_limits_add(1),
    })?;
    let one = threads_used(Cores {
      counted: NonZeroU32::MIN,
    })?;

    assert_eq!(two, 2);
    assert_eq!(one, 1, "which is the thread that asked, and no other");

    Ok(())
  }

  fn threads_used(cores: Cores) -> Result<u32, Failure> {
    let items: Vec<u32> = (0..8).collect();
    let Ok(a_while) = Schedule::of(Duration::from_millis(50));

    let ran_on = cores.run(map(&items, |_| {
      let Ok(_held_long_enough_for_the_others_to_start) =
        console_operating_system_waiting::clock::LiveClock::run(until(a_while, || Ok(Ready::NotYet)));

      format!("{:?}", std::thread::current().id())
    }))?;

    let threads: BTreeSet<String> = ran_on.into_iter().collect();
    let Ok(used) = fitted::<_, u32>(threads.len());

    Ok(used)
  }

  #[test]
  fn a_piece_that_panics_is_a_defect_rather_than_a_short_answer() {
    let items: Vec<u32> = (0..16).collect();
    let Ok(cores) = Cores::limited(NonZeroU32::MIN.within_limits_add(3));

    assert_eq!(cores.run(map(&items, seventh_panics)), Err(Error::Defect));
    assert_eq!(
      cores.run(map(&[7], seventh_panics)),
      Err(Error::Defect),
      "and so is one done by the thread that asked"
    );
  }

  fn seventh_panics(item: &u32) -> Result<u32, Never> {
    Ok(match *item {
      7 => panic!("the seventh piece"),
      other => other,
    })
  }
}

#[cfg(test)]
mod worker_identity {
  use super::*;
  use console_core_randomness::{Claim, Randomness};

  struct Replay([u8; 16]);

  impl Randomness for Replay {
    type Error = std::io::Error;

    fn fill(&mut self, bytes: &mut [u8]) -> std::io::Result<()> {
      let destination: &mut [u8; 16] = bytes.try_into().map_err(std::io::Error::other)?;
      *destination = self.0;
      Ok(())
    }
  }

  #[test]
  fn restarting_a_named_worker_issues_a_new_id() -> std::io::Result<()> {
    let host = HostWorkers::default();
    let first = host.start(String::from("same"), || {})?;
    let Ok(id) = first.id();
    assert_eq!(first.join(), Ok(()));
    let Ok(bits) = id.bits();
    let mut replay = Replay(bits.to_be_bytes());
    let Ok(registry) = host.identifiers();
    let collision = registry.reserve_identifier::<()>(&mut replay, |_| Ok(Claim::Reserved));
    assert_eq!(
      collision.err().map(|error| error.kind()),
      Some(std::io::ErrorKind::AlreadyExists)
    );
    let next = host.start(String::from("same"), || {})?;
    let Ok(replacement) = next.id();
    assert_ne!(id, replacement);
    assert_eq!(next.join(), Ok(()));
    Ok(())
  }
}
