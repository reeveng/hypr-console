use console_core_effect_hosted::{
  channel,
  channel_schema::Decode,
  layer_map,
  layer_reference::Current,
  portable::{Effect, Layer, Never},
  pull::{Items, Pull, Take},
  reference_counted_map::{Failure, Lease, Leases},
  transaction::atomic,
  transactional_deferred::Reply,
  transactional_priority_queue::PriorityQueue,
  transactional_reentrant_lock::{Lock, Refused},
  transactional_semaphore::Credits,
};
use console_core_schema::{Integer, InvalidInteger};
use console_core_time::{Date, Duration};
use core::num::NonZeroU32;

#[test]
fn a_schedule_resumes_at_the_first_unexamined_minute() {
  use console_core_effect_hosted::{cron::Schedule, date_time::LocalTime};
  let minute = |seconds| LocalTime {
    date: Date {
      year: 2026,
      month: 12,
      day: 30,
    },
    since_midnight: Duration::from_secs(seconds),
  };
  let mut window = [minute(3600), minute(3660), minute(3720)].into_iter();
  let schedule = Schedule {
    month: Some(12),
    day: None,
    hour: Some(1),
    minute: Some(1),
  };
  assert_eq!(schedule.next(0).run(&mut window), Ok(None));
  assert_eq!(schedule.next(1).run(&mut window), Ok(None));
  assert_eq!(schedule.next(2).run(&mut window), Ok(Some(minute(3660))));
  assert_eq!(window.next(), Some(minute(3720)));
}

#[test]
fn schema_errors_consume_only_the_rejected_input() {
  let mut source = Decode {
    source: Items(["5", "10", "0"].into_iter().fuse()),
    schema: Integer(0..=9),
  };
  assert_eq!(source.pull().run(&mut ()), Ok(Take::Item(5)));
  assert_eq!(
    source.pull().run(&mut ()),
    Err(channel::Failure::Transform(InvalidInteger::OutOfRange))
  );
  assert_eq!(source.pull().run(&mut ()), Ok(Take::Item(0)));
  assert_eq!(source.pull().run(&mut ()), Ok(Take::End));
}

#[test]
fn a_rejected_completion_rolls_back_the_credit_and_priority_queue() {
  type Pending = (Credits, PriorityQueue<u8, 2>, Reply<u8>);
  let Ok(credits) = Credits::new(1);
  let mut state: Pending = (credits, PriorityQueue::EMPTY, Reply::PENDING);
  let count = NonZeroU32::MIN;
  assert_eq!(Reply::set_once(9).run(&mut state.2), Ok(()));
  let work = atomic(|pending: &mut Pending| {
    Credits::reserve(count).run(&mut pending.0).map_err(|_| 0)?;
    PriorityQueue::offer(4).run(&mut pending.1)?;
    Reply::set_once(7).run(&mut pending.2)
  });
  assert_eq!(work.run(&mut state), Err(7));
  assert_eq!(Reply::poll().run(&mut state.2), Ok(Some(9)));
  assert_eq!(Credits::reserve(count).run(&mut state.0), Ok(()));
  assert_eq!(Credits::release(count).run(&mut state.0), Ok(()));
  assert_eq!(
    Credits::release(count).run(&mut state.0),
    Err(console_core_effect_hosted::transactional_semaphore::Refused::ExcessReturn)
  );
  assert_eq!(PriorityQueue::take().run(&mut state.1), Ok(None));
  assert_eq!(
    PriorityQueue::offer(4)
      .zip(PriorityQueue::offer(2))
      .run(&mut state.1),
    Ok(((), ()))
  );
  assert_eq!(PriorityQueue::offer(1).run(&mut state.1), Err(1));
  assert_eq!(PriorityQueue::take().run(&mut state.1), Ok(Some(2)));
}

#[test]
fn reentry_requires_the_same_owner_until_the_last_release() {
  let mut lock = Lock::FREE;
  assert_eq!(
    Lock::enter(1).zip(Lock::enter(1)).run(&mut lock),
    Ok(((), ()))
  );
  assert_eq!(Lock::leave(2).run(&mut lock), Err(Refused::NotOwner));
  assert_eq!(Lock::leave(1).run(&mut lock), Ok(()));
  assert_eq!(Lock::enter(2).run(&mut lock), Err(Refused::Busy));
  assert_eq!(Lock::leave(1).run(&mut lock), Ok(()));
  assert_eq!(Lock::enter(2).run(&mut lock), Ok(()));
}

#[test]
fn a_layer_checks_each_lease_and_reclaims_the_slot_after_last_use() {
  type Table = Leases<u8, u8, 1>;
  let mut table = Table::EMPTY;
  let acquire = |_: &mut ()| Ok::<_, u8>(7);
  let allow = |_: &mut ()| Ok::<_, u8>(());
  let held = table.lease(1, allow, acquire).run(&mut ());
  assert_eq!(held.as_ref().map(AsRef::as_ref), Ok(&7));
  let refused = layer_map::select(&mut table, 1, |_: &mut ()| Err(5), acquire);
  let read = |value: &mut Lease<u8>| Ok(*value.as_ref());
  assert_eq!(
    refused.provide(read).run(&mut ()),
    Err(Failure::Provider(5))
  );
  let cached = layer_map::select(&mut table, 1, allow, |_: &mut ()| Ok(8));
  assert_eq!(cached.provide(read).run(&mut ()), Ok(7));
  assert_eq!(
    table.lease(2, |_: &mut ()| Err(5), acquire).run(&mut ()),
    Err(Failure::Provider(5))
  );
  assert_eq!(
    table.lease(2, allow, acquire).run(&mut ()),
    Err(Failure::Full)
  );
  drop(held);
  assert_eq!(
    table
      .lease(2, allow, acquire)
      .run(&mut ())
      .as_ref()
      .map(AsRef::as_ref),
    Ok(&7)
  );

  let mut current = Current(3);
  assert_eq!(current.reload(|_: &mut ()| Err(4)).run(&mut ()), Err(4));
  let program = current
    .layer()
    .provide(|service: &mut &mut u8| Ok::<_, Never>(**service));
  assert_eq!(program.run(&mut ()), Ok(3));
}

mod hosted {
  use super::*;
  use console_core_effect_hosted::{
    AsyncLayer, Cause, Exit, Runtime, async_effect,
    execution_plan::{Decision, fallback},
    fiber_diagnostics::{Status, observe},
    fiber_handle::Handle,
    fiber_map::Children,
    fiber_set::Group,
    managed_runtime::ManagedRuntime,
    pool, standard_input_output,
    synchronized_reference::{Mutex, attempt},
  };

  #[test]
  fn one_transfer_reports_a_short_write_and_end_of_input() -> std::io::Result<()> {
    let mut buffer = [0_u8; 2];
    let count = standard_input_output::write(b"abc").run(&mut buffer.as_mut_slice())?;
    assert_eq!(count, 2);
    let mut input = buffer.as_slice();
    let mut received = [0_u8; 3];
    let read = standard_input_output::read(&mut received).run(&mut input)?;
    assert_eq!(read, 2);
    assert_eq!(received, [b'a', b'b', 0]);
    let end = standard_input_output::read(&mut received).run(&mut input)?;
    assert_eq!(end, 0);
    Ok(())
  }

  #[test]
  fn replacing_a_handle_cancels_the_old_job_before_its_first_turn() {
    type Job = async_effect::Effect<u8, &'static str>;
    let root = Job::with_scoped_driver(|driver| {
      Box::pin(async move {
        let mut slot = Handle::EMPTY;
        let prior = Job::fail(|| "retired child ran");

        for work in [prior, Job::succeed(9)] {
          let child = match driver.run(work.fork_scoped()).await {
            Exit::Success(child) => child,
            Exit::Failure(error) => return Exit::Failure(error),
          };
          let Ok(()) = Handle::install(child).run(&mut slot);
        }

        let Ok(current) = Handle::take().run(&mut slot);

        match current {
          Some(child) => driver.join(child).await,
          None => Exit::Failure(Cause::Fail("missing replacement")),
        }
      })
    });
    assert!(matches!(Runtime::default().run(root, ()), Exit::Success(9)));
  }

  fn transfer_child(
    child: async_effect::Fiber<u8, &'static str>,
  ) -> Result<async_effect::Fiber<u8, &'static str>, Cause<&'static str>> {
    let mut children = Children::<u8, u8, _, 1>::EMPTY;
    Children::install(1, child)
      .run(&mut children)
      .map_err(|_untracked| Cause::Fail("child table full"))?;
    let Ok(selected) = Children::take(1).run(&mut children);
    let tracked = selected.ok_or(Cause::Fail("missing child"))?;
    let mut group = Group::<_, _, 1>::EMPTY;
    Group::add(tracked)
      .run(&mut group)
      .map_err(|_untracked| Cause::Fail("child group full"))?;
    let Ok(member) = Group::take().run(&mut group);
    member.ok_or(Cause::Fail("missing group member"))
  }

  #[test]
  fn one_session_shares_a_provider_across_fallback_and_children() {
    type Job = async_effect::Effect<u8, &'static str, u8>;
    let session = ManagedRuntime {
      runtime: Runtime::default(),
      layer: AsyncLayer::value(8_u8),
    };
    let result = session.session((), |driver| {
      Box::pin(async move {
        let first = Job::fail(|| "retry");
        let work = fallback(
          first,
          |_| Decision::Fallback,
          Job::from_sync(|value| Ok(*value)),
        );
        let child = match driver.run(work.fork_scoped()).await {
          Exit::Success(child) => child,
          Exit::Failure(error) => return Exit::Failure(error),
        };
        assert_eq!(observe().run(&mut &child), Ok(Status::Running));

        match transfer_child(child) {
          Ok(found) => driver.join(found).await,
          Err(error) => Exit::Failure(error),
        }
      })
    });
    assert!(matches!(result, Exit::Success(8)));
  }

  #[test]
  fn a_pool_skips_busy_slots_and_releases_a_failed_borrow() {
    let services = [Mutex::new(1_u8), Mutex::new(2_u8)];
    let mut available = services.as_slice();
    let [first, _] = &services;
    let result = attempt(move |_: &mut u8| {
      let rejected = pool::borrow(|slot: &mut u8| Err::<(), _>(*slot));
      assert_eq!(rejected.run(&mut available), Err(pool::Failure::Use(2)));
      pool::borrow(|slot: &mut u8| Ok::<_, Never>(*slot)).run(&mut available)
    })
    .run(&mut { first });
    assert_eq!(result, Ok(2));
  }
}
