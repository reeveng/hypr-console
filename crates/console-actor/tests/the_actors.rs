//! A machine on its own thread, pressed from several: what arrives, what comes
//! back to whom, what a fall costs, and what is still there after a restart.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_schema::{Schema, Snapshot};
use console_core_time::Duration;
use std::num::NonZeroU16;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread::Builder;

use console_actor::{
  Actor, BootError, Closed, Completion, Completions, HostWorkers, KeyValueStore, SendError,
  SubmitError, boot, boot_buffered, boot_serializable,
};
use console_core_atomic_writes::LocalFiles;
use console_core_state_machine::{
  Decoder, EffectCollector, EffectDependencies, Encoder, MultiEffectMachine, Never, ParseError,
  Serializable, SerializableMachine, Service, Version,
};
use console_core_temporary_directories::fresh;
use console_program_lifetime::threads::{self, LocalThreads};
use console_waiting::{Schedule, until_some};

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
  Echo(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Effect {
  StandingAt(Depth),
  Echoed(u64),
}

impl EffectDependencies for Effect {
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

#[cfg_attr(
  dylint_lib = "explicit004_no_panic",
  allow(
    explicit004_no_panic,
    reason = "a machine that falls is what the actor's restart is for, and a panic is the only thing that presses it"
  )
)]
fn fall() -> ! {
  panic!("the machine fell where it was told to")
}

#[doc = "Owner = walk actor"]
#[doc = "Lifetime = 1 mailbox turn"]
#[doc = "Cost = 1 depth update or echo"]
#[doc = "Failure = A fall terminates the worker"]
#[doc = "Recovery = Restore the last saved depth"]
#[doc = "Late events = Only the live mailbox accepts requests"]
#[doc = "Authorize Initialize by actor host -> StandingAt"]
#[doc = "Authorize Down by mailbox sender -> none"]
#[doc = "Authorize Echo by mailbox sender -> Echoed"]
#[doc = "Authorize Fall by mailbox sender -> none"]
#[doc = "Authorize Up by mailbox sender -> none"]
impl MultiEffectMachine for Walk {
  type Input = Depth;
  type State = Depth;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    input: &Depth,
    previous: Option<Depth>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Depth, Never> {
    let start = match previous {
      Some(kept) => kept,
      None => *input,
    };
    let Ok(()) = effects.offer(Effect::StandingAt(start));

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
      Request::Echo(said) => {
        let Ok(()) = effects.offer(Effect::Echoed(said));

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
  let asking = LocalThreads::run(threads::spawn(Builder::new(), move || {
    let returned = said.send(doing()).map_err(|_reader_gone| Closed);

    assert_eq!(
      returned,
      Ok(()),
      "the test stopped waiting before the operation finished"
    );
  }))?;
  let Ok(()) = threads::let_go(asking);

  hear.recv_timeout(patience).map_err(Failure::from)
}

fn boot_kept_walk(
  depth: Depth,
  store: KeyValueStore,
) -> Result<console_actor::Booted<Walk>, BootError> {
  console_actor::Effect::run(
    boot_serializable::<Walk, _, _>(depth, store, KEY),
    &mut (HostWorkers::default(), LocalFiles),
  )
}

fn kept(store: &KeyValueStore, wanted: Depth) -> Result<Option<Depth>, Never> {
  Ok(match LocalFiles::run(store.get(KEY)) {
    Ok(Some(bytes)) => {
      let restored = Snapshot::<Walk>::SCHEMA.decode_matching_effect(&bytes, &wanted);

      match console_actor::Effect::run(restored, &mut ()) {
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
  assert_eq!(walk.actor.project(|depth| Ok(depth.0)), Err(Closed));

  Ok(())
}

#[test]
fn a_failed_projection_releases_the_reader_and_keeps_the_actor_state() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(3)))?;
  walk.actor.send(Request::Down)?;
  let reader = walk.actor.clone();
  let failed = within(PATIENCE, move || reader.project::<u64>(|_| fall()))?;
  assert_eq!(failed, Err(Closed));
  assert_eq!(walk.actor.project(|depth| Ok(depth.0)), Ok(4));
  walk.actor.send(Request::Up)?;
  assert_eq!(walk.actor.get(), Ok(Depth(3)));
  let Ok(()) = HostWorkers::run(walk.scope.close());
  Ok(())
}

#[test]
fn every_request_from_every_thread_arrives() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(0)))?;

  std::thread::scope(|senders| {
    for _ in 0..8 {
      let actor = walk.actor.clone();

      #[cfg_attr(
        dylint_lib = "explicit103_no_thread_per_item",
        expect(
          explicit103_no_thread_per_item,
          reason = "the test starts exactly eight concurrent senders, independent of any arriving workload"
        )
      )]
      senders.spawn(move || {
        for _ in 0..1000 {
          assert_eq!(actor.send(Request::Down), Ok(Vec::new()));
        }
      });
    }
  });

  assert_eq!(walk.actor.get(), Ok(Depth(8000)));

  let Ok(()) = HostWorkers::run(walk.scope.close());

  Ok(())
}

#[test]
fn what_a_request_decided_goes_back_to_whoever_sent_it() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(0)))?;

  assert_eq!(
    walk.effects,
    vec![Effect::StandingAt(Depth(0))],
    "what initializing decided was not handed back"
  );

  std::thread::scope(|senders| {
    for who in 0..16_u64 {
      let actor = walk.actor.clone();

      #[cfg_attr(
        dylint_lib = "explicit103_no_thread_per_item",
        expect(
          explicit103_no_thread_per_item,
          reason = "the test starts exactly sixteen concurrent senders to verify that each receives its own effects"
        )
      )]
      senders.spawn(move || {
        for round in 0..64_u64 {
          let mine = who.within_limits_multiply(1000).within_limits_add(round);

          assert_eq!(
            actor.send(Request::Echo(mine)),
            Ok(vec![Effect::Echoed(mine)]),
            "an effect went to the wrong sender"
          );
        }
      });
    }
  });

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
    Err(SendError::MachineDefect(vec![Effect::StandingAt(Depth(3))])),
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
    Err(SendError::MachineDefect(vec![Effect::StandingAt(Depth(0))]))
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
fn an_ended_actor_says_so_to_every_handle() -> Result<(), Failure> {
  let walk = HostWorkers::run(boot::<Walk, _>(Depth(0)))?;
  let one = walk.actor.clone();
  let other = walk.actor.clone();
  let Ok(()) = HostWorkers::run(walk.scope.close());

  let sent = within(PATIENCE, move || one.send(Request::Down))?;
  let read = within(PATIENCE, move || other.get())?;

  assert_eq!(sent, Err(SendError::Closed));
  assert_eq!(read, Err(Closed));

  Ok(())
}

#[derive(Debug)]
enum GatedRequest {
  Hold {
    started: SyncSender<()>,
    release: Receiver<()>,
  },
  Echo(u64),
}

struct Gated;

#[doc = "Owner = gated test actor"]
#[doc = "Lifetime = 1 bounded mailbox turn"]
#[doc = "Cost = 1 gate wait or echo"]
#[doc = "Failure = A missing release fails the test"]
#[doc = "Recovery = Restart the actor with a fresh gate"]
#[doc = "Late events = The worker consumes the gate once"]
#[doc = "Authorize Initialize by test host -> none"]
#[doc = "Authorize Echo by mailbox sender -> Echoed"]
#[doc = "Authorize Hold by mailbox sender -> none"]
#[doc = "Forbid StandingAt"]
impl MultiEffectMachine for Gated {
  type Input = ();
  type State = ();
  type Request = GatedRequest;
  type Effect = Effect;

  fn initialize(
    _: &(),
    _: Option<()>,
    _: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<(), Never> {
    Ok(())
  }

  fn handle(
    _: (),
    request: GatedRequest,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<(), Never> {
    match request {
      #[cfg_attr(
        dylint_lib = "explicit105_no_blocking_in_handler",
        expect(
          explicit105_no_blocking_in_handler,
          reason = "this test fixture parks one worker while the test fills its mailbox and observes a second actor complete"
        )
      )]
      GatedRequest::Hold { started, release } => hold_worker(started, release),
      GatedRequest::Echo(value) => effects.offer(Effect::Echoed(value)),
    }
  }
}

#[cfg(test)]
fn hold_worker(started: SyncSender<()>, release: Receiver<()>) -> Result<(), Never> {
  assert_eq!(started.try_send(()), Ok(()));
  assert_eq!(release.recv_timeout(PATIENCE), Ok(()));

  Ok(())
}

#[cfg(test)]
fn fill_mailbox(
  busy: &Actor<Gated>,
  events: &mut Completions<u16, Effect>,
) -> Result<SyncSender<()>, Failure> {
  let (started, began) = sync_channel(1);
  let (release, held) = sync_channel(1);

  busy.try_submit(
    events,
    1,
    GatedRequest::Hold {
      started,
      release: held,
    },
  )?;
  began.recv_timeout(PATIENCE)?;
  busy.try_submit(events, 2, GatedRequest::Echo(20))?;
  assert!(matches!(
    busy.try_submit(events, 3, GatedRequest::Echo(30)),
    Err(SubmitError::MailboxFull(GatedRequest::Echo(30)))
  ));

  Ok(release)
}

#[cfg(test)]
fn check_independent_completion(
  other: &Actor<Walk>,
  events: &mut Completions<u16, Effect>,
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
      result: Ok(vec![Effect::Echoed(40)])
    }
  );
  assert_eq!(events.try_recv(), Err(TryRecvError::Empty));

  Ok(())
}

#[cfg(test)]
fn release_mailbox(
  release: SyncSender<()>,
  events: &mut Completions<u16, Effect>,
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
      result: Ok(vec![Effect::Echoed(20)])
    }
  );

  Ok(())
}

#[test]
fn event_submission_bounds_each_queue_and_keeps_actors_independent() -> Result<(), Failure> {
  let busy = HostWorkers::run(boot_buffered::<Gated, _>((), NonZeroU16::MIN))?;
  let other = HostWorkers::run(boot_buffered::<Walk, _>(Depth(0), NonZeroU16::MIN))?;
  let Ok(mut events) = Completions::new(NonZeroU16::MIN.within_limits_add(2));

  let release = fill_mailbox(&busy.actor, &mut events)?;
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
      result: Err(SendError::MachineDefect(vec![Effect::StandingAt(Depth(3))])),
    }
  );
  walk.actor.try_submit(&mut events, 2, Request::Echo(10))?;

  let Ok(()) = HostWorkers::run(walk.scope.close());
  let echoed = events.try_recv()?;
  assert_eq!(
    echoed,
    Completion {
      id: 2,
      result: Ok(vec![Effect::Echoed(10)])
    }
  );

  Ok(())
}

#[test]
fn a_kept_machine_comes_back_where_it_was() -> Result<(), Failure> {
  let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(fresh(
    "actor-comes-back",
  ))?;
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
    vec![Effect::StandingAt(Depth(5))],
    "initializing was not handed the state it had"
  );

  let Ok(()) = HostWorkers::run(again.scope.close());

  Ok(())
}

#[test]
fn a_kept_machine_is_saved_once_nothing_is_waiting_for_it() -> Result<(), Failure> {
  let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(fresh(
    "actor-saved-idle",
  ))?;
  let Ok(store) = KeyValueStore::file_system(directory);
  let walk = boot_kept_walk(Depth(0), store.clone())?;

  for _ in 0..3 {
    walk.actor.send(Request::Down)?;
  }

  let Ok(patience) = Schedule::of(PATIENCE);
  let Ok(saved) =
    console_waiting::clock::LiveClock::run(until_some(patience, || kept(&store, Depth(3))));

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
  let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(fresh(
    "actor-falls-kept",
  ))?;
  let Ok(store) = KeyValueStore::file_system(directory);
  let walk = boot_kept_walk(Depth(0), store.clone())?;

  for _ in 0..4 {
    walk.actor.send(Request::Down)?;
  }

  let Ok(patience) = Schedule::of(PATIENCE);
  let Ok(saved) =
    console_waiting::clock::LiveClock::run(until_some(patience, || kept(&store, Depth(4))));

  assert_eq!(saved, Some(Depth(4)));
  assert_eq!(
    walk.actor.send(Request::Fall),
    Err(SendError::MachineDefect(vec![Effect::StandingAt(Depth(4))]))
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
  let directory =
    console_core_temporary_directories::LocalTemporaryDirectories::run(fresh("actor-garbage"))?;
  let Ok(store) = KeyValueStore::file_system(directory);

  LocalFiles::run(store.set(KEY, b"not a snapshot"))?;

  let walk = boot_kept_walk(Depth(2), store)?;

  assert_eq!(walk.actor.get(), Ok(Depth(2)));

  let Ok(()) = HostWorkers::run(walk.scope.close());

  Ok(())
}

#[test]
fn a_key_that_will_not_be_read_is_not_started_over() -> Result<(), Failure> {
  let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(fresh(
    "actor-unreadable",
  ))?;

  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    directory.join(KEY),
  ))?;

  let Ok(store) = KeyValueStore::file_system(directory);

  assert!(
    matches!(boot_kept_walk(Depth(0), store), Err(BootError::Store(_))),
    "an unreadable save was booted over"
  );

  Ok(())
}
