use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::future::pending;
use std::io;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, TryRecvError};

use console_core_effect_hosted::async_effect::{
  Completer, Deferred, Running, TestClock, deferred,
};
use console_core_effect_hosted::{
  AsyncLayer, Cause, Concurrency, Effect, Exit, Runtime, Schedule,
};
use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;

const LIMIT: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_secs(1);
type RuntimeError = &'static str;

#[test]
fn providing_a_service_is_lazy_and_shares_it_across_runs() {
  let count = Effect::<u32, RuntimeError, AtomicU32>::from_sync(|calls| {
    Ok(calls.fetch_add(1, Ordering::SeqCst))
  })
  .provide(AtomicU32::new(0));
  let runtime = Runtime::default();
  assert!(matches!(runtime.run(count.clone(), ()), Exit::Success(0)));
  assert!(matches!(runtime.run(count, ()), Exit::Success(1)));
}

fn quiet<A: Send + 'static>() -> Result<Effect<A, RuntimeError>, Never> {
  Ok(Effect::from_async(|_| pending()))
}

#[test]
fn a_later_failure_drains_an_earlier_pending_effect() -> io::Result<()> {
  let (released, cleanup) = mpsc::sync_channel(1);
  let Ok(pending) = quiet::<()>();
  let first = pending.on_exit(move |exit| {
    assert!(matches!(exit, Exit::Failure(Cause::Interrupt)));
    let cleanup_notice = released.clone();
    async move {
      cleanup_notice
        .try_send(())
        .map_err(|_| "cleanup receiver closed")
    }
  });
  let second = Effect::from_async(|_| async { Err("second failed") });
  let concurrency = Concurrency::Bounded(NonZeroU32::MIN.within_limits_add(1));
  let run = Effect::all(vec![first, second], concurrency);
  let exit = Runtime::default().run(run.timeout(LIMIT, || "timed out"), ());
  assert!(matches!(exit, Exit::Failure(Cause::Fail("second failed"))));
  cleanup.try_recv().map_err(io::Error::other)
}

#[test]
fn bounded_waves_return_submission_order_after_out_of_order_replies() -> io::Result<()> {
  let Ok((release, first_gate)) = deferred();
  let waiting = Mutex::new(Some(first_gate));
  let (mark, marked) = mpsc::sync_channel(1);
  let first = Effect::from_async(move |_| {
    let pending = waiting.lock().take();
    let mark_done = mark.clone();
    async move {
      let gate = pending.ok_or("first effect started twice")?;
      gate.await.ok_or("first effect was not released")?;
      mark_done.try_send(()).map_err(|_| "first reply lost")?;
      Ok(1)
    }
  });
  let (notify, finished) = mpsc::sync_channel(1);
  let second = Effect::from_async(move |_| {
    let done = notify.try_send(()).map_err(|_| "second reply lost");
    async move { done.map(|()| 2) }
  });
  let first_finished = Mutex::new(marked);
  let third = Effect::from_async(move |_| {
    let after_wave = first_finished
      .lock()
      .try_recv()
      .map_err(|_| "next wave started early");
    async move { after_wave.map(|()| 3) }
  });
  let effects = Effect::collect_bounded(
    vec![first, second, third],
    NonZeroU32::MIN.within_limits_add(1),
  );
  let running = Runtime::default().start(effects.timeout(LIMIT, || "timed out"), ())?;
  finished.recv_timeout(LIMIT).map_err(io::Error::other)?;
  let Ok(()) = release.send(());
  assert!(matches!(running.wait(), Exit::Success(values) if values == [1, 2, 3]));
  Ok(())
}

#[test]
fn a_rolling_batch_refills_a_slot_while_its_first_child_still_waits() -> io::Result<()> {
  let Ok((release, first_gate)) = deferred();
  let waiting = Mutex::new(Some(first_gate));
  let (notify, third_started) = mpsc::sync_channel(1);
  let first = Effect::from_async(move |_| {
    let pending = waiting.lock().take();
    async move {
      let gate = pending.ok_or("first effect started twice")?;
      gate.await.ok_or("first gate closed")?;
      Ok(1)
    }
  });
  let second = Effect::succeed(2);
  let third = Effect::from_sync(move |_| {
    notify
      .try_send(())
      .map_err(|_| "third effect did not report")?;
    Ok(3)
  });
  let fourth = Effect::succeed(4);
  let effects = Effect::all(vec![first, second, third, fourth], Concurrency::Inherit)
    .pipe(|batch| batch.with_concurrency(NonZeroU32::MIN.within_limits_add(1)))
    .pipe(|batch| batch.timeout(LIMIT, || "batch stalled"));
  let running = Runtime::default().start(effects, ())?;
  third_started
    .recv_timeout(LIMIT)
    .map_err(io::Error::other)?;
  let Ok(()) = release.send(());

  assert!(matches!(running.wait(), Exit::Success(values) if values == [1, 2, 3, 4]));
  Ok(())
}

#[test]
fn a_failed_traversal_does_not_prepare_queued_work() -> io::Result<()> {
  let (created, starts) = mpsc::sync_channel(2);
  let traversal = Effect::for_each_discard(vec![1, 2], Concurrency::default(), move |item| {
    let recorded = created.try_send(*item).map_err(|_| "trace closed");
    Effect::<(), RuntimeError>::from_sync(move |_| recorded.and(Err("first failed")))
  });
  assert_eq!(starts.try_recv(), Err(TryRecvError::Empty));
  let exit = Runtime::default().run(traversal, ());
  assert!(matches!(exit, Exit::Failure(Cause::Fail("first failed"))));
  assert_eq!(starts.try_iter().collect::<Vec<_>>(), [1]);
  Ok(())
}

#[test]
fn effect_pipes_share_services_and_keep_cleanup_failures() {
  struct Label(RuntimeError);

  let program =
    Effect::<u32, RuntimeError, u32>::from_portable(|| |service: &mut &u32| Ok(**service))
      .pipe(|read| read.zip(Effect::suspend(|| Effect::succeed(2))))
      .map(|(first, second)| first.within_limits_add(second))
      .tap(|value| {
        let expected = *value;
        Effect::from_sync(move |service: &u32| {
          assert_eq!(expected, service.within_limits_add(2));
          Ok(())
        })
      });
  assert!(matches!(
    Runtime::default().run(program, 3),
    Exit::Success(5)
  ));

  let failure = Effect::<(), RuntimeError, u32>::fail(|| "work")
    .ensuring(Effect::from_sync(|service: &u32| {
      assert_eq!(*service, 3);
      Err("cleanup")
    }))
    .map_error(Label)
    .catch_error(|_| Effect::succeed(()))
    .exit();
  assert!(matches!(
    Runtime::default().run(failure, 3),
    Exit::Success(Exit::Failure(Cause::Sequential(work, cleanup)))
      if matches!((work.as_ref(),cleanup.as_ref()), (Cause::Fail(Label("work")), Cause::Fail(Label("cleanup"))))
  ));
}

#[test]
fn repeat_uses_the_runtime_schedule_after_each_success() -> io::Result<()> {
  let (report, attempts) = mpsc::sync_channel(3);
  let work = Effect::<u32, RuntimeError, AtomicU32>::from_sync(move |counter| {
    let value = counter.fetch_add(1, Ordering::SeqCst).within_limits_add(1);
    report.try_send(value).map_err(|_| "attempt trace closed")?;
    Ok(value)
  });
  let Ok(spaced) = Schedule::spaced(TICK);
  let Ok(schedule) = spaced.up_to(TICK.within_limits_multiply(2));
  let clock = TestClock::default();
  let running = Runtime::from(clock.clone()).start(work.repeat(schedule), AtomicU32::new(0))?;

  for expected in [1, 2] {
    assert_eq!(attempts.recv_timeout(LIMIT), Ok(expected));
    clock.wait_for_sleepers(1, LIMIT)?;
    let Ok(()) = clock.adjust(TICK);
  }

  assert!(matches!(running.wait(), Exit::Success(3)));
  assert_eq!(attempts.try_recv(), Ok(3));
  Ok(())
}

#[test]
fn a_finalizer_effect_runs_with_services_after_interruption() -> io::Result<()> {
  let (report, released) = mpsc::sync_channel(1);
  let work = Effect::<(), RuntimeError, u32>::sleep(TICK)
    .ensuring(Effect::from_sync(move |service: &u32| {
      report.try_send(*service).map_err(|_| "trace closed")
    }))
    .exit();
  let clock = TestClock::default();
  let running = Runtime::from(clock.clone()).start(work, 12)?;
  clock.wait_for_sleepers(1, LIMIT)?;
  let Ok(()) = running.interrupt();

  assert!(matches!(running.wait(), Exit::Failure(Cause::Interrupt)));
  assert_eq!(released.try_recv(), Ok(12));
  Ok(())
}

#[test]
fn the_scope_interrupts_children_before_releasing_resources_in_reverse_order() -> io::Result<()> {
  let (saw, trace) = mpsc::sync_channel(8);
  let first_release = saw.clone();
  let second_release = saw.clone();
  let child_release = saw;
  let first = Effect::acquire_release(
    Effect::from_async(|_| async { Ok("first") }),
    move |value| {
      let released = first_release.clone();
      async move { released.try_send(*value).map_err(|_| "trace closed") }
    },
  );
  let second = Effect::acquire_release(
    Effect::from_async(|_| async { Ok("second") }),
    move |value| {
      let released = second_release.clone();
      async move { released.try_send(*value).map_err(|_| "trace closed") }
    },
  );
  let Ok((finish, wait)) = deferred();
  let waiting = Mutex::new(Some(wait));
  let child = Effect::<(), RuntimeError>::sleep(TICK).on_exit(move |exit| {
    assert!(matches!(exit, Exit::Failure(Cause::Interrupt)));
    let reported = child_release.clone();
    let gate = waiting.lock().take();
    async move {
      reported
        .try_send("child interrupted")
        .map_err(|_| "trace closed")?;
      let ready = gate.ok_or("cleanup started twice")?;
      ready.await.ok_or("gate closed")?;
      reported
        .try_send("child released")
        .map_err(|_| "trace closed")
    }
  });

  let clock = TestClock::default();
  let Ok(idle) = quiet::<()>();
  let program = first
    .and_then(move |_| second.clone())
    .and_then(move |_| {
      let quiet_child = idle.clone();
      child
        .clone()
        .fork_scoped()
        .and_then(move |_| quiet_child.clone())
    })
    .scoped();
  let running = Runtime::from(clock.clone()).start(program, ())?;
  clock.wait_for_sleepers(1, LIMIT)?;
  let Ok(()) = running.interrupt();
  assert_eq!(trace.recv_timeout(LIMIT), Ok("child interrupted"));
  assert_eq!(trace.try_recv(), Err(TryRecvError::Empty));
  let Ok(()) = finish.send(());
  assert!(matches!(running.wait(), Exit::Failure(Cause::Interrupt)));
  assert_eq!(
    trace.try_iter().collect::<Vec<_>>(),
    ["child released", "second", "first"]
  );
  Ok(())
}

#[test]
fn dropping_the_root_result_still_drives_async_cleanup() -> io::Result<()> {
  let (observed, milestones) = mpsc::sync_channel(8);
  let Ok((finish, wait)) = deferred();
  let waiting = Mutex::new(Some(wait));
  let clock = TestClock::default();
  let work = Effect::<(), RuntimeError>::sleep(TICK).on_exit(move |exit| {
    assert!(matches!(exit, Exit::Failure(Cause::Interrupt)));
    let reported = observed.clone();
    let gate = waiting.lock().take();
    async move {
      reported.try_send("interrupt").map_err(|_| "trace closed")?;
      let ready = gate.ok_or("cleanup started twice")?;
      ready.await.ok_or("gate closed")?;
      reported.try_send("complete").map_err(|_| "trace closed")
    }
  });

  let running = Runtime::from(clock.clone()).start(work, ())?;
  clock.wait_for_sleepers(1, LIMIT)?;
  drop(running);
  assert_eq!(milestones.recv_timeout(LIMIT), Ok("interrupt"));
  let Ok(()) = finish.send(());
  assert_eq!(milestones.recv_timeout(LIMIT), Ok("complete"));
  Ok(())
}

struct ResourceRun {
  clock: TestClock,
  releases: mpsc::Receiver<u32>,
  resume: Completer<()>,
  running: Running<(), RuntimeError>,
}

impl ResourceRun {
  fn start() -> io::Result<Self> {
    let clock = TestClock::default();
    let (started, releases) = mpsc::sync_channel(2);
    let Ok((resume, gate)) = deferred();
    let waiting = Mutex::new(Some(gate));
    let acquire = Effect::<(), RuntimeError>::sleep(TICK).map(|()| 42_u32);
    let resource = Effect::acquire_release(acquire, move |value| {
      let once = waiting.lock().take();
      let notify = started.clone();
      async move {
        notify.try_send(*value).map_err(|_| "trace closed")?;
        let release = once.ok_or("double release")?;
        release.await.ok_or("gate closed")?;
        Err("release failed")
      }
    });
    let program = resource.and_then(|_| Effect::sleep(TICK));
    let running = Runtime::from(clock.clone()).start(program, ())?;
    clock.wait_for_sleepers(1, LIMIT)?;
    Ok(Self {
      clock,
      releases,
      resume,
      running,
    })
  }

  fn acquire(&self) -> io::Result<()> {
    let Ok(()) = self.clock.adjust(TICK);
    self.clock.wait_for_sleepers(1, LIMIT)
  }
}

#[test]
fn interruption_during_acquisition_does_not_release_an_unowned_resource() -> io::Result<()> {
  let run = ResourceRun::start()?;
  let Ok(()) = run.running.interrupt();
  let Ok(()) = run.resume.send(());
  assert!(matches!(
    run.running.wait(),
    Exit::Failure(Cause::Interrupt)
  ));
  assert_eq!(run.releases.try_recv(), Err(TryRecvError::Disconnected));
  Ok(())
}

#[test]
fn interruption_during_use_still_reports_the_single_release_failure() -> io::Result<()> {
  let run = ResourceRun::start()?;
  run.acquire()?;
  let Ok(()) = run.running.interrupt();
  assert_eq!(run.releases.recv_timeout(LIMIT), Ok(42));
  let Ok(()) = run.running.interrupt();
  let Ok(()) = run.resume.send(());
  assert!(matches!(
    run.running.wait(),
    Exit::Failure(Cause::Sequential(work, release))
      if matches!((work.as_ref(),release.as_ref()), (Cause::Interrupt, Cause::Fail("release failed")))
  ));
  assert_eq!(run.releases.try_recv(), Err(TryRecvError::Disconnected));
  Ok(())
}

#[test]
fn interruption_during_release_does_not_replace_the_release_failure() -> io::Result<()> {
  let run = ResourceRun::start()?;
  run.acquire()?;
  let Ok(()) = run.clock.adjust(TICK);
  assert_eq!(run.releases.recv_timeout(LIMIT), Ok(42));
  let Ok(()) = run.running.interrupt();
  let Ok(()) = run.resume.send(());
  assert!(matches!(
    run.running.wait(),
    Exit::Failure(Cause::Fail("release failed"))
  ));
  assert_eq!(run.releases.try_recv(), Err(TryRecvError::Disconnected));
  Ok(())
}

#[test]
fn work_and_cleanup_failures_are_both_reported() -> io::Result<()> {
  let acquire = Effect::from_async(|_| async { Ok(()) });
  let resource = Effect::acquire_release(acquire, |_| async { Err("release") });
  let work =
    resource.and_then(|_| Effect::<(), RuntimeError>::from_async(|_| async { Err("work") }));
  let running = Runtime::default().start(work, ())?;
  let exit = running.wait();
  assert!(matches!(
    exit,
    Exit::Failure(Cause::Sequential(work_failure, release))
      if matches!((work_failure.as_ref(),release.as_ref()), (Cause::Fail("work"), Cause::Fail("release")))
  ));
  Ok(())
}

fn succeed_on_third_attempt(
  announce: mpsc::SyncSender<u32>,
) -> Result<Effect<u32, RuntimeError>, Never> {
  let count = AtomicU32::new(0);
  Ok(Effect::from_async(move |_| {
    let number = count.fetch_add(1, Ordering::SeqCst).within_limits_add(1);
    let attempted = announce
      .try_send(number)
      .map_err(|_| "attempt trace closed");
    async move {
      attempted?;

      match number {
        1 | 2 => Err("again"),
        finished => Ok(finished),
      }
    }
  }))
}

#[test]
fn a_shared_clock_parks_siblings_and_drives_retry_attempts() -> io::Result<()> {
  let clock = TestClock::default();
  let (announce, attempts) = mpsc::sync_channel(3);
  let Ok(attempt) = succeed_on_third_attempt(announce);
  let Ok(schedule) = Schedule::spaced(TICK);
  let retry = attempt.retry(schedule);
  let sibling = Effect::<(), RuntimeError>::sleep(TICK.within_limits_multiply(3));
  let concurrency = Concurrency::Bounded(NonZeroU32::MIN.within_limits_add(1));
  let program = Effect::all(vec![sibling.map(|()| None), retry.map(Some)], concurrency);

  assert_eq!(attempts.try_recv(), Err(TryRecvError::Empty));
  let running = Runtime::from(clock.clone()).start(program, ())?;
  clock.wait_for_sleepers(2, LIMIT)?;
  assert_eq!(attempts.try_recv(), Ok(1));
  assert_eq!(clock.elapsed(), Ok(Duration::ZERO));
  let Ok(()) = clock.adjust(TICK);
  clock.wait_for_sleepers(2, LIMIT)?;
  assert_eq!(attempts.try_recv(), Ok(2));
  let Ok(()) = clock.adjust(TICK);
  let Ok(()) = clock.adjust(TICK);
  assert!(matches!(running.wait(), Exit::Success(values) if values == [None, Some(3)]));
  Ok(())
}

fn slow_cleanup(
  entered: mpsc::SyncSender<()>,
  wait: Deferred<()>,
) -> Result<Effect<(), RuntimeError>, Never> {
  let waiting = Mutex::new(Some(wait));
  let work = Effect::<(), RuntimeError>::sleep(TICK.within_limits_multiply(2));
  Ok(work.on_exit(move |exit| {
    let interrupted = matches!(exit, Exit::Failure(Cause::Interrupt)).then_some(());
    let saw = entered.clone();
    let gate = waiting.lock().take();
    async move {
      interrupted.ok_or("loser was not interrupted")?;
      saw.try_send(()).map_err(|_| "trace closed")?;
      let ready = gate.ok_or("cleanup ran twice")?;
      ready.await.ok_or("gate closed")?;
      Err("cleanup")
    }
  }))
}

#[test]
fn timeout_waits_for_the_loser_and_preserves_cleanup_failure() -> io::Result<()> {
  let clock = TestClock::default();
  let (entered, interrupted) = mpsc::sync_channel(8);
  let Ok((finish, wait)) = deferred();
  let Ok(work) = slow_cleanup(entered, wait);
  let running = Runtime::from(clock.clone()).start(work.timeout(TICK, || "timeout"), ())?;
  clock.wait_for_sleepers(2, LIMIT)?;
  let Ok(()) = clock.adjust(TICK);
  assert_eq!(interrupted.recv_timeout(LIMIT), Ok(()));
  let Ok(()) = finish.send(());
  assert!(matches!(
    running.wait(),
    Exit::Failure(Cause::Sequential(timeout, loser))
      if matches!((timeout.as_ref(),loser.as_ref()), (Cause::Fail("timeout"), Cause::Sequential(interrupt, cleanup)) if matches!((interrupt.as_ref(),cleanup.as_ref()), (Cause::Interrupt, Cause::Fail("cleanup"))))
  ));
  Ok(())
}

#[test]
fn two_dependent_layers_acquire_and_release_one_shared_service() -> io::Result<()> {
  fn check<S: AsRef<u32>, Pair: AsRef<(S, S)>>(
    (provided, pair): &(S, Pair),
  ) -> Result<(), RuntimeError> {
    let (left, right) = pair.as_ref();
    [left, right]
      .into_iter()
      .all(|service| std::ptr::eq(provided.as_ref(), service.as_ref()))
      .then_some(())
      .ok_or("dependent layer received another service")
  }

  let (opened, acquisitions) = mpsc::sync_channel(2);
  let (closed, releases) = mpsc::sync_channel(2);
  let acquire = Effect::<u32, RuntimeError>::from_async(move |_| {
    let recorded = opened.try_send(()).map_err(|_| "acquisition trace closed");
    async move {
      recorded?;
      Ok(0)
    }
  });
  let common = AsyncLayer::scoped(acquire, move |_| {
    let recorded = closed.try_send(()).map_err(|_| "release trace closed");
    async move { recorded }
  });
  let dependent = || {
    AsyncLayer::new(Effect::<_, RuntimeError, u32>::from_async(|service| {
      core::future::ready(Ok(service))
    }))
  };
  let layers = common.provide_merge(dependent().zip(dependent()));
  let program = layers.provide(Effect::from_sync(check));
  let running = Runtime::default().start(program, ())?;
  assert!(matches!(running.wait(), Exit::Success(())));
  assert_eq!(acquisitions.try_iter().count(), 1);
  assert_eq!(releases.try_iter().count(), 1);
  Ok(())
}

#[test]
fn a_race_interrupts_and_drains_both_branches_when_the_parent_stops() -> io::Result<()> {
  let clock = TestClock::default();
  let (report, entered) = mpsc::sync_channel(2);
  let branch = |name| {
    let branch_report = report.clone();
    let Ok((finish, wait)) = deferred();
    let waiting = Mutex::new(Some(wait));
    let work = Effect::<(), RuntimeError>::sleep(TICK).on_exit(move |exit| {
      assert!(matches!(exit, Exit::Failure(Cause::Interrupt)));
      let reported = branch_report.clone();
      let gate = waiting.lock().take();
      async move {
        reported.try_send(name).map_err(|_| "trace closed")?;
        let ready = gate.ok_or("cleanup started twice")?;
        ready.await.ok_or("gate closed")
      }
    });
    (work, finish)
  };
  let (left, finish_left) = branch("left");
  let (right, finish_right) = branch("right");

  let running = Runtime::from(clock.clone()).start(left.race(right), ())?;
  clock.wait_for_sleepers(2, LIMIT)?;
  let Ok(()) = running.interrupt();
  assert_eq!(entered.recv_timeout(LIMIT), Ok("left"));
  assert_eq!(entered.recv_timeout(LIMIT), Ok("right"));
  let Ok(()) = finish_right.send(());
  let Ok(()) = finish_left.send(());
  assert!(matches!(running.wait(), Exit::Failure(Cause::Interrupt)));
  Ok(())
}

#[test]
fn the_live_clock_wakes_the_driver_at_the_first_deadline() -> io::Result<()> {
  let work =
    Effect::<(), RuntimeError>::sleep(Duration::from_millis(1)).timeout(TICK, || "timeout");
  let running = Runtime::default().start(work, ())?;
  assert!(matches!(running.wait(), Exit::Success(())));
  Ok(())
}

#[test]
fn rerunning_a_joined_recipe_creates_a_fresh_child() {
  let work = Effect::<u8, ()>::succeed(7).fork_join();
  let exit = Runtime::default().run(work.clone().zip(work), ());

  assert!(matches!(exit, Exit::Success((7, 7))));
}
