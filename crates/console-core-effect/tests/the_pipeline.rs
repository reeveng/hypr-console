//! Exercise the capability crates through the public facade.

use console_core_effect::{
  cache::{Cache, Failure},
  channel::Channel,
  metric::Outcomes,
  partitioned_semaphore::{self, Partitions},
  portable::{Effect, Never},
  queue::{Queue, Refused},
  reference,
  request::{Request, Resolver, send},
  request_resolver::batch,
  scoped_cache, scoped_reference,
  semaphore::Semaphore,
  sink::Demand,
  stream::{Stop, pump},
  subscription_reference::Subscription,
  take::Take,
  transaction::atomic,
};

#[test]
fn committed_actions_resume_after_an_empty_queue_and_a_failed_delivery()
-> Result<(), console_core_effect::portable::bounded::Backpressure> {
  use console_core_effect::portable::{
    Service,
    bounded::{EffectCredits, Transitions},
    refresh::{self, Policy, Publish, Refresh, Request},
  };
  use console_core_effect::stream::Failure;

  type Reader = Refresh<u8>;
  type Turns = Transitions<refresh::State, refresh::Effect<u8>, 2>;
  let policy = Policy {
    publish: Publish::Each,
    reading: &[Service::FileSystem],
    publishing: &[],
  };
  let mut credits = EffectCredits(3);
  let mut turns = Turns::initialize_multi::<Reader>(&policy, None, &mut credits)?;
  let mut delivered = Vec::new();
  let mut send = |action, log: &mut Vec<refresh::Effect<u8>>| {
    log.push(action);
    Ok::<_, Never>(Demand::More)
  };
  assert_eq!(
    pump(&mut turns, &mut send, 1).run(&mut delivered),
    Ok(Stop::Pending)
  );
  turns.dispatch_multi::<Reader>(Request::Refresh, &mut credits)?;
  drop(pump(&mut turns, &mut send, 1));
  assert_eq!(
    pump(&mut turns, &mut send, 1).run(&mut delivered),
    Ok(Stop::Budget)
  );
  turns.dispatch_multi::<Reader>(Request::Refresh, &mut credits)?;
  turns.dispatch_multi::<Reader>(Request::Completed(7), &mut credits)?;

  let mut refuse = |action, _: &mut ()| Err(action);
  assert_eq!(
    pump(&mut turns, &mut refuse, 2).run(&mut ()),
    Err(Failure::Write(refresh::Effect::Publish(&[], 7)))
  );
  assert_eq!(
    pump(&mut turns, &mut send, 2).run(&mut delivered),
    Ok(Stop::Pending)
  );
  assert_eq!(
    delivered,
    [
      refresh::Effect::Read(policy.reading),
      refresh::Effect::Read(policy.reading)
    ]
  );
  assert_eq!(credits, EffectCredits(0));
  Ok(())
}

#[test]
fn the_pipeline_resumes_without_read_ahead() {
  type Mail = Queue<u8, 2>;
  let mut queue = Mail::EMPTY;
  let push = Mail::offer(3).zip(Mail::offer(4));
  assert_eq!(push.run(&mut queue), Ok(((), ())));
  assert_eq!(Mail::offer(5).run(&mut queue), Err(Refused::Full(5)));

  let Ok(mut source) = Channel::<_, _, u16, Never>::new(queue, |value: u8| {
    move |log: &mut Vec<u16>| {
      log.push(0);
      Ok(u16::from(value))
    }
  });
  let mut log = Vec::new();
  let mut stop = |item, output: &mut Vec<u16>| {
    output.push(item);
    Ok::<_, Never>(Demand::Stop)
  };
  let mut more = |item, output: &mut Vec<u16>| {
    output.push(item);
    Ok::<_, Never>(Demand::More)
  };
  drop(pump(&mut source, &mut more, 1));
  assert_eq!(
    pump(&mut source, &mut more, 0).run(&mut log),
    Ok(Stop::Budget)
  );
  assert!(log.is_empty());
  assert_eq!(
    pump(&mut source, &mut stop, 3).run(&mut log),
    Ok(Stop::Sink)
  );
  assert_eq!(log, [0, 3]);
  assert_eq!(
    pump(&mut source, &mut more, 1).run(&mut log),
    Ok(Stop::Budget)
  );
  assert_eq!(
    pump(&mut source, &mut more, 2).run(&mut log),
    Ok(Stop::Pending)
  );
  assert_eq!(log, [0, 3, 0, 4]);
  assert_eq!(Mail::offer(5).run(&mut source.source), Ok(()));
  let Ok(()) = Mail::close().run(&mut source.source);
  assert_eq!(
    Mail::offer(6).run(&mut source.source),
    Err(Refused::Closed(6))
  );
  assert_eq!(pump(&mut source, &mut more, 2).run(&mut log), Ok(Stop::End));
  assert_eq!(log, [0, 3, 0, 4, 0, 5]);
}

#[test]
fn a_slow_subscriber_preserves_the_previous_value_and_all_cursors() -> Result<(), Refused<u8>> {
  type Current = Subscription<u8, 2, 1>;
  let mut state = Current::new(1)?;
  let read = |subscription: &mut Current, reader| {
    let Ok(receive) = subscription.receive(reader);
    receive.map(|work| {
      let Ok(take) = work.run(&mut ());
      take
    })
  };
  assert_eq!(read(&mut state, 0), Some(Take::Item(1)));
  assert_eq!(Current::set(2).run(&mut state), Err(Refused::Full(2)));
  assert_eq!(Current::get().run(&mut state), Ok(1));
  assert_eq!(read(&mut state, 0), Some(Take::Pending));
  assert_eq!(read(&mut state, 1), Some(Take::Item(1)));
  assert_eq!(Current::set(2).run(&mut state), Ok(()));
  assert_eq!(read(&mut state, 0), Some(Take::Item(2)));
  assert_eq!(read(&mut state, 1), Some(Take::Item(2)));
  assert_eq!(read(&mut state, 2), None);
  Ok(())
}

#[test]
fn rollback_and_metrics_have_different_lifetimes() {
  let mut state = 4;
  let mut observations = Outcomes::default();
  let turn = |slot: &mut u8| {
    let Ok(_) = reference::replace(7).run(slot);
    Err::<(), _>("refused")
  };
  assert_eq!(
    observations.measure(atomic(turn)).run(&mut state),
    Err("refused")
  );
  assert_eq!(reference::get().run(&mut state), Ok(4));
  let change = reference::modify(|old: &u8| Ok::<_, Never>((9, *old)));
  assert_eq!(observations.measure(atomic(change)).run(&mut state), Ok(4));
  assert_eq!(
    observations,
    Outcomes {
      succeeded: 1,
      failed: 1
    }
  );
  let refresh = scoped_reference::refresh(&mut state, |_: &mut ()| Err("offline"));
  assert_eq!(refresh.run(&mut ()), Err("offline"));
  assert_eq!(state, 9);
}

#[test]
fn failed_shared_admission_returns_the_partition_permit()
-> Result<(), partitioned_semaphore::Refused> {
  let Ok(shared) = Semaphore::new(1);
  let Ok(left) = Semaphore::new(1);
  let Ok(right) = Semaphore::new(1);
  let limits = Partitions {
    shared,
    limits: [left, right],
  };
  let mut provider = &limits;
  let first = Partitions::acquire(0).run(&mut provider)?;
  assert!(matches!(
    Partitions::acquire(0).run(&mut provider),
    Err(partitioned_semaphore::Refused::Partition)
  ));
  assert!(matches!(
    Partitions::acquire(1).run(&mut provider),
    Err(partitioned_semaphore::Refused::Shared)
  ));
  assert!(matches!(
    Partitions::acquire(2).run(&mut provider),
    Err(partitioned_semaphore::Refused::Unknown)
  ));
  drop(first);
  let _second = Partitions::acquire(1).run(&mut provider)?;
  Ok(())
}

struct Lookup(u8);

impl Request for Lookup {
  type Reply = u8;
  type Error = &'static str;
}

#[test]
fn batch_keeps_each_reply_and_checks_authority_on_cache_hits() {
  struct Store {
    reads: Vec<u8>,
    permission: Result<(), &'static str>,
  }

  struct Cached<'a> {
    cache: &'a mut Cache<u8, u8, 1>,
    store: &'a mut Store,
  }

  impl Resolver<Lookup> for Cached<'_> {
    fn resolve(&mut self, Lookup(key): Lookup) -> Result<u8, &'static str> {
      self
        .cache
        .lookup(
          key,
          |source: &mut Store, _| source.permission,
          |source, requested| {
            source.reads.push(*requested);
            Ok(*requested)
          },
          |value| *value,
        )
        .run(self.store)
        .map_err(|error| match error {
          Failure::Full => "capacity",
          Failure::Provider(reason) => reason,
        })
    }
  }

  let mut database = Store {
    reads: Vec::new(),
    permission: Ok(()),
  };
  let program = scoped_cache::scoped(|cache: &mut Cache<u8, u8, 1>, store: &mut Store| {
    let mut handler = Cached { cache, store };
    let Ok(replies) = batch([Lookup(1), Lookup(2), Lookup(1)]).run(&mut handler);
    assert_eq!(replies, [Ok(1), Err("capacity"), Ok(1)]);
    handler.store.permission = Err("revoked");
    let reply = send(Lookup(1)).run(&mut handler);
    assert_eq!(Cache::invalidate(1).run(cache), Ok(Some(1)));
    reply
  });
  assert_eq!(program.run(&mut database), Err("revoked"));
  assert_eq!(database.reads, [1]);
}
