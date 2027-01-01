//! A machine on its own thread, pressed from several: what arrives, what comes
//! back to whom, what a fall costs, and what is still there after a restart.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_effect::portable::Effect;
use console_core_schema::{Schema, Snapshot};
use console_core_time::Duration;
use std::num::NonZeroU16;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use console_core_concurrency_actors::{
  Actor, BootError, Completion, Completions, Fatal, KeyValueStore, ReadError, SendError,
  StopReason, SubmitError, Supervision, boot, boot_buffered, boot_serializable,
};
use console_core_state_machine::{
  Decoder, EffectCollector, EffectDependencies, Encoder, MultiEffectMachine, Never, ParseError,
  Serializable, SerializableMachine, Service, Version,
};
use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_temporary_directories::fresh;
use console_operating_system_waiting::{Schedule, until_some};
use console_operating_system_workers::{HostWorkers, Workers};

type Failure = Box<dyn std::error::Error>;

const PATIENCE: Duration = Duration::from_secs(5);
const KEY: &str = "walk";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Depth(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
  Down,
  Up,
  Fall,
  LeaveTrail,
  Echo(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WalkEffect {
  StandingAt(Depth),
  Echoed(u64),
}

impl EffectDependencies for WalkEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::StandingAt(_) | Self::Echoed(_) => &[],
    })
  }
}

impl Serializable for Depth {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    self.0.encode(encoder)
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    u64::decode(decoder).map(Depth)
  }
}

struct Walk;

fn fall() -> ! {
  std::panic::resume_unwind(Box::new("injected handler defect"))
}

#[doc = "Owner = walk actor"]
#[doc = "Lifetime = 1 mailbox turn"]
#[doc = "Cost = 1 depth update or echo"]
#[doc = "Failure = A fall spends a restart or ends the worker"]
#[doc = "Recovery = Restore the last saved depth"]
#[doc = "Late events = Only the live mailbox accepts requests"]
#[doc = "Authorize Initialize by actor host -> StandingAt"]
#[doc = "Authorize Down by mailbox sender -> none"]
#[doc = "Authorize Echo by mailbox sender -> Echoed"]
#[doc = "Authorize Fall by mailbox sender -> none"]
#[doc = "Authorize LeaveTrail by mailbox sender -> StandingAt"]
#[doc = "Authorize Up by mailbox sender -> none"]
impl MultiEffectMachine for Walk {
  type Input = Depth;
  type State = Depth;
  type Request = Request;
  type Effect = WalkEffect;

  fn initialize(
    input: &Depth,
    previous: Option<Depth>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Depth, Never> {
    let start = match previous {
      Some(kept) => kept,
      None => *input,
    };
    let Ok(()) = effects.offer(WalkEffect::StandingAt(start));

    Ok(start)
  }

  fn handle(
    state: Depth,
    request: Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Depth, Never> {
    match request {
      Request::Down => Ok(Depth(state.0.within_limits_add(1))),
      Request::Up => Ok(Depth(state.0.within_limits_subtract(1))),
      Request::Fall => fall(),
      Request::LeaveTrail => {
        let next = Depth(5);
        let Ok(()) = effects.offer(WalkEffect::StandingAt(next));
        Ok(next)
      }
      Request::Echo(said) => {
        let Ok(()) = effects.offer(WalkEffect::Echoed(said));

        Ok(state)
      }
    }
  }
}

impl SerializableMachine for Walk {
  const VERSION: Version = Version(1);
}

fn within<T: Send + 'static>(
  patience: Duration,
  doing: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Failure> {
  let (said, hear) = sync_channel(1);
  let asking = HostWorkers::default().start(String::from("actor-test"), move || {
    let returned = said.send(doing()).map_err(|_reader_gone| ReadError::Closed);

    assert_eq!(
      returned,
      Ok(()),
      "the test stopped waiting before the operation finished"
    );
  })?;

  let result = hear.recv_timeout(patience)?;
  asking
    .join()
    .map_err(|_failed| "actor test worker failed")?;
  Ok(result)
}

fn boot_kept_walk(
  depth: Depth,
  store: KeyValueStore,
) -> Result<console_core_concurrency_actors::Booted<Walk>, BootError> {
  boot_serializable::<Walk, _, _>(depth, store, KEY)
    .provide((HostWorkers::default(), LocalFiles))
    .run(&mut ())
}

#[test]
fn a_refused_worker_cannot_leave_an_actor_or_a_pending_join() {
  use console_core_concurrency::Worker;
  use std::io;
  use std::num::NonZeroU32;
  use std::sync::atomic::{AtomicU32, Ordering};

  #[derive(Default)]
  struct Refusing(AtomicU32);

  impl Workers for Refusing {
    type StartError = io::Error;

    fn parallelism(&self) -> Result<NonZeroU32, Never> {
      Ok(NonZeroU32::MIN)
    }

    fn start(&self, _name: String, _work: impl FnOnce() + Send + 'static) -> io::Result<Worker> {
      let _attempt = self.0.fetch_add(1, Ordering::SeqCst);
      Err(io::Error::from(io::ErrorKind::PermissionDenied))
    }
  }

  let workers = Refusing::default();
  let start = boot::<Walk, _>(Depth(0)).provide(&workers);
  assert_eq!(workers.0.load(Ordering::SeqCst), 0);
  assert!(matches!(
    start.run(&mut ()),
    Err(BootError::Thread(io::ErrorKind::PermissionDenied))
  ));
  assert_eq!(workers.0.load(Ordering::SeqCst), 1);
}

#[test]
fn supplied_mailbox_receives_work_only_when_run() -> Result<(), Failure> {
  let walk = boot::<Walk, _>(Depth(0))
    .provide(HostWorkers::default())
    .run(&mut ())?;
  let request = console_core_concurrency_actors::send(Request::Down).provide(&walk.actor);
  assert_eq!(walk.actor.get(), Ok(Depth(0)));
  assert_eq!(request.run(&mut ()), Ok(Vec::new()));
  let read = console_core_concurrency_actors::project::<Walk, _>(|depth| Ok(depth.0));
  assert_eq!(read.provide(&walk.actor).run(&mut ()), Ok(1));
  let late = console_core_concurrency_actors::send(Request::Up).provide(&walk.actor);
  let Ok(()) = HostWorkers::run(walk.scope.close());
  assert_eq!(late.run(&mut ()), Err(SendError::Closed));
  Ok(())
}

fn kept(store: &KeyValueStore, wanted: Depth) -> Result<Option<Depth>, Never> {
  Ok(match LocalFiles::run(store.get(KEY)) {
    Ok(Some(bytes)) => {
      let restored = Snapshot::<Walk>::SCHEMA.decode_matching_effect(&bytes, &wanted);

      match Effect::run(restored, &mut ()) {
        Ok(found) => found,
        Err(_not_yet_a_snapshot) => None,
      }
    }
    Ok(None) => None,
    Err(_unreadable) => None,
  })
}

#[test]
fn it_holds_a_state_without_a_lock() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(0)))?;

  let Ok(worker) = walk.actor.worker_id();
  assert_eq!(walk.actor.clone().worker_id(), Ok(worker));
  walk.actor.send(Request::Down)?;
  walk.actor.send(Request::Down)?;
  walk.actor.send(Request::Up)?;

  assert_eq!(walk.actor.get(), Ok(Depth(1)));
  assert_eq!(walk.actor.project(|depth| Ok(depth.0)), Ok(1));

  let Ok(()) = HostWorkers::run(walk.scope.close());
  assert_eq!(
    walk.actor.project(|depth| Ok(depth.0)),
    Err(ReadError::Closed)
  );

  Ok(())
}

#[test]
fn a_failed_projection_releases_the_reader_and_keeps_the_actor_state() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(3)))?;
  walk.actor.send(Request::Down)?;
  let reader = walk.actor.clone();
  let failed = within(PATIENCE, move || reader.project::<u64>(|_| fall()))?;
  assert_eq!(failed, Err(ReadError::Closed));
  assert_eq!(walk.actor.project(|depth| Ok(depth.0)), Ok(4));
  walk.actor.send(Request::Up)?;
  assert_eq!(walk.actor.get(), Ok(Depth(3)));
  let Ok(()) = HostWorkers::run(walk.scope.close());
  Ok(())
}

#[test]
fn every_request_from_every_thread_arrives() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(0)))?;

  let _senders = HostWorkers::run(console_operating_system_workers::map(&[(); 8], |()| {
    let actor = walk.actor.clone();

    for _ in 0..1000 {
      assert_eq!(actor.send(Request::Down), Ok(Vec::new()));
    }
  }))?;

  assert_eq!(walk.actor.get(), Ok(Depth(8000)));

  let Ok(()) = HostWorkers::run(walk.scope.close());

  Ok(())
}

#[test]
fn what_a_request_decided_goes_back_to_whoever_sent_it() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(0)))?;

  assert_eq!(
    walk.effects,
    vec![WalkEffect::StandingAt(Depth(0))],
    "what initializing decided was not handed back"
  );

  let senders: Vec<u64> = (0..16).collect();
  let _echoes = HostWorkers::run(console_operating_system_workers::map(&senders, |&who| {
    let actor = walk.actor.clone();

    for round in 0..64_u64 {
      let mine = who.within_limits_multiply(1000).within_limits_add(round);
      assert_eq!(
        actor.send(Request::Echo(mine)),
        Ok(vec![WalkEffect::Echoed(mine)]),
        "an effect went to the wrong sender"
      );
    }
  }))?;

  let Ok(()) = HostWorkers::run(walk.scope.close());

  Ok(())
}

#[test]
fn a_request_the_machine_falls_under_is_told_rather_than_left_waiting() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(3)))?;

  walk.actor.send(Request::Down)?;
  walk.actor.send(Request::Down)?;

  let actor = walk.actor.clone();
  let said = within(PATIENCE, move || actor.send(Request::Fall))?;

  assert_eq!(
    said,
    Err(SendError::MachineDefect(vec![WalkEffect::StandingAt(
      Depth(3)
    )])),
    "the sender of a fall was not told the machine started again"
  );
  assert_eq!(
    walk.actor.get(),
    Ok(Depth(3)),
    "the machine did not start over after the fall"
  );

  let Ok(()) = HostWorkers::run(walk.scope.close());

  Ok(())
}

#[test]
fn what_was_sent_behind_a_fall_still_arrives() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(0)))?;

  walk.actor.send(Request::Down)?;

  assert_eq!(
    walk.actor.send(Request::Fall),
    Err(SendError::MachineDefect(vec![WalkEffect::StandingAt(
      Depth(0)
    )]))
  );

  for _ in 0..7 {
    walk.actor.send(Request::Down)?;
  }

  assert_eq!(
    walk.actor.get(),
    Ok(Depth(7)),
    "the seven sent after the fall did not all arrive"
  );

  let Ok(()) = HostWorkers::run(walk.scope.close());

  Ok(())
}

#[test]
fn restarts_are_bounded_across_successful_requests() -> Result<(), Failure> {
  for limit in [0, 1, 2] {
    let policy = Supervision::<Walk> {
      max_restarts: limit,
      ..Supervision::default()
    };
    let walk = HostWorkers::run(policy.boot(Depth(0)))?;

    for _ in 0..limit {
      assert_eq!(
        walk.actor.send(Request::Fall),
        Err(SendError::MachineDefect(vec![WalkEffect::StandingAt(
          Depth(0)
        )]))
      );
      walk.actor.send(Request::Down)?;
    }

    assert_eq!(
      walk.actor.send(Request::Fall),
      Err(SendError::Stopped(StopReason::RestartLimit))
    );
    assert_eq!(walk.actor.send(Request::Down), Err(SendError::Closed));
    assert_eq!(
      HostWorkers::run(walk.scope.finish()),
      Err(StopReason::RestartLimit)
    );
  }

  Ok(())
}

const LOST: Fatal = Fatal("the walk has left the marked trail");

fn on_trail(depth: &Depth) -> Result<(), Fatal> {
  match depth.0 {
    0..=4 => Ok(()),
    5.. => Err(LOST),
  }
}

fn saved_trail() -> Result<KeyValueStore, Failure> {
  let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    fresh("actor-terminal"),
  )?;
  let Ok(store) = KeyValueStore::file_system(directory);
  let initial = boot_kept_walk(Depth(4), store.clone())?;
  HostWorkers::run(initial.scope.finish())?;
  Ok(store)
}

#[test]
fn a_fatal_state_never_replaces_the_last_valid_snapshot() -> Result<(), Failure> {
  let policy = || Supervision::<Walk> {
    validate: on_trail,
    ..Supervision::default()
  };
  assert!(matches!(
    HostWorkers::run(policy().boot(Depth(5))),
    Err(BootError::Stopped(StopReason::Fatal(LOST)))
  ));
  let store = saved_trail()?;
  let walk = policy()
    .boot_serializable(Depth(0), store.clone(), KEY)
    .run(&mut (HostWorkers::default(), LocalFiles))?;
  let other = walk.actor.clone();
  assert_eq!(
    walk.actor.send(Request::Down),
    Err(SendError::Stopped(StopReason::Fatal(LOST)))
  );
  assert_eq!(other.get(), Err(ReadError::Closed));
  assert_eq!(
    HostWorkers::run(walk.scope.finish()),
    Err(StopReason::Fatal(LOST))
  );
  let replacement = boot_kept_walk(Depth(0), store)?;
  assert_eq!(replacement.actor.get(), Ok(Depth(4)));
  assert_eq!(other.send(Request::Down), Err(SendError::Closed));
  HostWorkers::run(replacement.scope.finish())?;
  Ok(())
}

#[test]
fn an_ended_actor_says_so_to_every_handle() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(0)))?;
  let one = walk.actor.clone();
  let other = walk.actor.clone();
  let Ok(()) = HostWorkers::run(walk.scope.close());

  let sent = within(PATIENCE, move || one.send(Request::Down))?;
  let read = within(PATIENCE, move || other.get())?;

  assert_eq!(sent, Err(SendError::Closed));
  assert_eq!(read, Err(ReadError::Closed));

  Ok(())
}

struct Paused(std::cell::Cell<Option<Receiver<()>>>);

impl Workers for Paused {
  type StartError = std::io::Error;

  fn parallelism(&self) -> Result<std::num::NonZeroU32, Never> {
    Ok(std::num::NonZeroU32::MIN)
  }

  fn start(
    &self,
    name: String,
    work: impl FnOnce() + Send + 'static,
  ) -> std::io::Result<console_core_concurrency::Worker> {
    let gate = self
      .0
      .take()
      .ok_or_else(|| std::io::Error::other("worker already started"))?;
    HostWorkers::default().start(name, move || {
      assert_eq!(gate.recv_timeout(PATIENCE), Ok(()));
      work();
    })
  }
}

fn paused_walk(
  policy: Supervision<Walk>,
) -> Result<
  (
    console_core_concurrency_actors::Booted<Walk>,
    SyncSender<()>,
  ),
  Failure,
> {
  let (release, gate) = sync_channel(1);
  let mut workers = Paused(std::cell::Cell::new(Some(gate)));
  let capacity = NonZeroU16::MIN.within_limits_add(1);
  let busy = policy.boot_buffered(Depth(4), capacity).run(&mut workers)?;
  Ok((busy, release))
}

#[cfg(test)]
fn fill_mailbox(
  busy: &Actor<Walk>,
  events: &mut Completions<u16, WalkEffect>,
) -> Result<(), Failure> {
  busy.try_submit(events, 1, Request::Down)?;
  busy.try_submit(events, 2, Request::Echo(20))?;
  assert_eq!(
    busy.try_submit(events, 3, Request::Echo(30)),
    Err(SubmitError::MailboxFull(Request::Echo(30)))
  );
  Ok(())
}

#[cfg(test)]
fn check_independent_completion(
  other: &Actor<Walk>,
  events: &mut Completions<u16, WalkEffect>,
) -> Result<(), Failure> {
  other.try_submit(events, 4, Request::Echo(40))?;
  assert_eq!(
    other.try_submit(events, 5, Request::Down),
    Err(SubmitError::CompletionsFull(Request::Down))
  );
  let unrelated = events.recv_timeout(PATIENCE)?;
  assert_eq!(
    unrelated,
    Completion {
      id: 4,
      result: Ok(vec![WalkEffect::Echoed(40)])
    }
  );
  assert_eq!(events.try_recv(), Err(TryRecvError::Empty));

  Ok(())
}

#[cfg(test)]
fn release_mailbox(
  release: SyncSender<()>,
  events: &mut Completions<u16, WalkEffect>,
) -> Result<(), Failure> {
  release.try_send(())?;
  let released = events.recv_timeout(PATIENCE)?;
  assert_eq!(
    released,
    Completion {
      id: 1,
      result: Ok(vec![])
    }
  );
  let queued = events.recv_timeout(PATIENCE)?;
  assert_eq!(
    queued,
    Completion {
      id: 2,
      result: Ok(vec![WalkEffect::Echoed(20)])
    }
  );

  Ok(())
}

#[test]
fn fatal_turn_discards_its_effects_and_releases_every_queued_reply() -> Result<(), Failure> {
  let policy = Supervision::<Walk> {
    validate: on_trail,
    ..Supervision::default()
  };
  let (busy, release) = paused_walk(policy)?;
  let Ok(mut events) = Completions::new(NonZeroU16::MIN.within_limits_add(1));
  busy.actor.try_submit(&mut events, 1, Request::LeaveTrail)?;
  busy.actor.try_submit(&mut events, 2, Request::Echo(30))?;
  release.try_send(())?;
  let stop = StopReason::Fatal(LOST);
  check_terminal_replies(&mut events, stop)?;
  assert_eq!(HostWorkers::run(busy.scope.finish()), Err(stop));
  assert_eq!(
    busy.actor.try_submit(&mut events, 3, Request::Echo(40)),
    Err(SubmitError::Closed(Request::Echo(40)))
  );
  assert_eq!(events.try_recv(), Err(TryRecvError::Empty));
  Ok(())
}

#[cfg(test)]
fn check_terminal_replies(
  events: &mut Completions<u16, WalkEffect>,
  stop: StopReason,
) -> Result<(), Failure> {
  let first = events.recv_timeout(PATIENCE)?;
  assert_eq!(
    first,
    Completion {
      id: 1,
      result: Err(SendError::Stopped(stop))
    }
  );
  let late = events.recv_timeout(PATIENCE)?;
  assert_eq!(
    late,
    Completion {
      id: 2,
      result: Err(SendError::Closed)
    }
  );
  Ok(())
}

#[test]
fn a_timed_out_rendezvous_abandons_the_turn_and_stops_the_worker() -> Result<(), Failure> {
  let policy = Supervision::<Walk> {
    reply_timeout: Duration::ZERO,
    ..Supervision::default()
  };
  let (busy, release) = paused_walk(policy)?;
  assert_eq!(busy.actor.get(), Err(ReadError::TimedOut));
  assert_eq!(
    busy.actor.clone().send(Request::Down),
    Err(SendError::TimedOut)
  );
  release.try_send(())?;
  assert_eq!(
    HostWorkers::run(busy.scope.finish()),
    Err(StopReason::ReplyAbandoned)
  );
  Ok(())
}

#[test]
fn an_abandoned_completion_stops_the_actor_before_another_turn() -> Result<(), Failure> {
  let (busy, release) = paused_walk(Supervision::default())?;
  let Ok(mut events) = Completions::new(NonZeroU16::MIN);
  busy.actor.try_submit(&mut events, 1, Request::Echo(40))?;
  drop(events);
  release.try_send(())?;
  assert_eq!(
    HostWorkers::run(busy.scope.finish()),
    Err(StopReason::ReplyAbandoned)
  );
  Ok(())
}

#[test]
fn event_submission_bounds_each_queue_and_keeps_actors_independent() -> Result<(), Failure> {
  let (busy, release) = paused_walk(Supervision::default())?;
  let other = HostWorkers::run(boot_buffered::<Walk, _>(Depth(0), NonZeroU16::MIN))?;
  let Ok(mut events) = Completions::new(NonZeroU16::MIN.within_limits_add(2));

  fill_mailbox(&busy.actor, &mut events)?;
  check_independent_completion(&other.actor, &mut events)?;
  release_mailbox(release, &mut events)?;

  let Ok(()) = HostWorkers::run(busy.scope.close());
  let Ok(()) = HostWorkers::run(other.scope.close());
  assert_eq!(
    other.actor.try_submit(&mut events, 6, Request::Down),
    Err(SubmitError::Closed(Request::Down))
  );
  assert_eq!(events.try_recv(), Err(TryRecvError::Empty));

  Ok(())
}

#[test]
fn a_machine_restart_returns_its_effects_as_a_completion_event() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot_buffered::<Walk, _>(Depth(3), NonZeroU16::MIN))?;
  let Ok(mut events) = Completions::new(NonZeroU16::MIN);

  walk.actor.try_submit(&mut events, 1, Request::Fall)?;
  let restarted = events.recv_timeout(PATIENCE)?;
  assert_eq!(
    restarted,
    Completion {
      id: 1,
      result: Err(SendError::MachineDefect(vec![WalkEffect::StandingAt(
        Depth(3)
      )])),
    }
  );
  walk.actor.try_submit(&mut events, 2, Request::Echo(10))?;

  let Ok(()) = HostWorkers::run(walk.scope.close());
  let echoed = events.try_recv()?;
  assert_eq!(
    echoed,
    Completion {
      id: 2,
      result: Ok(vec![WalkEffect::Echoed(10)])
    }
  );

  Ok(())
}

#[test]
fn a_kept_machine_comes_back_where_it_was() -> Result<(), Failure> {
  let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    fresh("actor-comes-back"),
  )?;
  let Ok(store) = KeyValueStore::file_system(directory);
  let walk = boot_kept_walk(Depth(0), store.clone())?;

  for _ in 0..5 {
    walk.actor.send(Request::Down)?;
  }

  let Ok(()) = HostWorkers::run(walk.scope.close());
  let again = boot_kept_walk(Depth(0), store)?;

  assert_eq!(again.actor.get(), Ok(Depth(5)));
  assert_eq!(
    again.effects,
    vec![WalkEffect::StandingAt(Depth(5))],
    "initializing was not handed the state it had"
  );

  let Ok(()) = HostWorkers::run(again.scope.close());

  Ok(())
}

#[test]
fn a_kept_machine_is_saved_once_nothing_is_waiting_for_it() -> Result<(), Failure> {
  let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    fresh("actor-saved-idle"),
  )?;
  let Ok(store) = KeyValueStore::file_system(directory);
  let walk = boot_kept_walk(Depth(0), store.clone())?;

  for _ in 0..3 {
    walk.actor.send(Request::Down)?;
  }

  let Ok(patience) = Schedule::of(PATIENCE);
  let Ok(saved) =
    console_operating_system_waiting::clock::LiveClock::run(until_some(patience, || {
      kept(&store, Depth(3))
    }));

  assert_eq!(
    saved,
    Some(Depth(3)),
    "the state was not written while the actor stood idle"
  );

  let Ok(()) = HostWorkers::run(walk.scope.close());

  Ok(())
}

#[test]
fn a_kept_machine_that_falls_starts_again_from_where_it_was_kept() -> Result<(), Failure> {
  let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    fresh("actor-falls-kept"),
  )?;
  let Ok(store) = KeyValueStore::file_system(directory);
  let walk = boot_kept_walk(Depth(0), store.clone())?;

  for _ in 0..4 {
    walk.actor.send(Request::Down)?;
  }

  let Ok(patience) = Schedule::of(PATIENCE);
  let Ok(saved) =
    console_operating_system_waiting::clock::LiveClock::run(until_some(patience, || {
      kept(&store, Depth(4))
    }));

  assert_eq!(saved, Some(Depth(4)));
  assert_eq!(
    walk.actor.send(Request::Fall),
    Err(SendError::MachineDefect(vec![WalkEffect::StandingAt(
      Depth(4)
    )]))
  );
  assert_eq!(
    walk.actor.get(),
    Ok(Depth(4)),
    "the fall threw away what was kept"
  );

  let Ok(()) = HostWorkers::run(walk.scope.close());

  Ok(())
}

#[test]
fn a_saved_state_that_will_not_be_read_starts_fresh() -> Result<(), Failure> {
  let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    fresh("actor-garbage"),
  )?;
  let Ok(store) = KeyValueStore::file_system(directory);

  LocalFiles::run(store.set(KEY, b"not a snapshot"))?;

  let walk = boot_kept_walk(Depth(2), store)?;

  assert_eq!(walk.actor.get(), Ok(Depth(2)));

  let Ok(()) = HostWorkers::run(walk.scope.close());

  Ok(())
}

#[test]
fn a_key_that_will_not_be_read_is_not_started_over() -> Result<(), Failure> {
  let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    fresh("actor-unreadable"),
  )?;

  LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::create_folders(directory.join(KEY)),
  )?;

  let Ok(store) = KeyValueStore::file_system(directory);

  assert!(
    matches!(boot_kept_walk(Depth(0), store), Err(BootError::Store(_))),
    "an unreadable save was booted over"
  );

  Ok(())
}
