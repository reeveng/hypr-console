use console_core_arithmetic::WithinLimitsAdd;
use console_core_effect_hosted::portable::{
  Effect, Layer, Provides, layer, service, service_bundle,
};
use core::cell::Cell;
use core::mem::size_of_val;

#[derive(Debug, Eq, PartialEq)]
enum Fault {
  Unavailable,
  Full,
}

struct Port<'a> {
  releases: &'a Cell<u32>,
}

impl Drop for Port<'_> {
  fn drop(&mut self) {
    self.releases.set(self.releases.get().within_limits_add(1));
  }
}

trait Console {
  type Error;

  fn print(&mut self, line: &str) -> Result<(), Self::Error>;
}

#[must_use = "this effect does nothing until it is run"]
fn print<P: Console + ?Sized>(line: &str) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.print(line)
}

struct Output<'a>(&'a mut String);

impl Console for Output<'_> {
  type Error = Fault;

  fn print(&mut self, line: &str) -> Result<(), Fault> {
    self.0.push_str(line);
    Ok(())
  }
}

#[must_use]
fn announce<P: Console<Error = Fault> + ?Sized>() -> impl Effect<(), Fault, P> {
  print("boot").and_then(|()| print(" ready"))
}

#[test]
fn one_borrowed_service_is_shared_by_the_whole_program() -> Result<(), Fault> {
  let opened = Cell::new(0_u32);
  let releases = Cell::new(0_u32);
  let mut log = String::new();
  let port = layer::effect(|_: &mut ()| {
    opened.set(opened.get().within_limits_add(1));
    Ok(Port {
      releases: &releases,
    })
  });
  let output = Output(&mut log);
  let console = layer::effect(|_: &mut Port<'_>| Ok(output));
  let program = announce().and_then(|()| {
    assert_eq!(releases.get(), 0);
    print("!")
  });
  let ready = port.then(console).provide(program);
  assert_eq!(opened.get(), 0);
  ready.run(&mut ())?;
  assert_eq!(opened.get(), 1);
  assert_eq!(releases.get(), 1);
  assert_eq!(log, "boot ready!");
  Ok(())
}

#[test]
fn a_failed_constructor_drops_its_dependency_and_skips_the_program() {
  let releases = Cell::new(0);
  let port = layer::succeed(Port {
    releases: &releases,
  });
  let console = layer::effect(|_: &mut Port<'_>| Err::<Output<'_>, _>(Fault::Unavailable));
  let ready = port.then(console).provide(announce());
  assert_eq!(ready.run(&mut ()), Err(Fault::Unavailable));
  assert_eq!(releases.get(), 1);
}

struct Full;

impl Console for Full {
  type Error = Fault;

  fn print(&mut self, _: &str) -> Result<(), Fault> {
    Err(Fault::Full)
  }
}

#[test]
fn swapping_the_provider_preserves_the_program_and_adds_no_storage() {
  let ready = layer::succeed(Full).provide(announce());
  assert_eq!(size_of_val(&ready), size_of_val(&announce::<Full>()));
  assert_eq!(ready.run(&mut ()), Err(Fault::Full));
}

struct Display;

struct Journal;

service_bundle! {
  struct Outputs<'a, Log> {
    screen: Output<'a> => Display,
    log: Log => Journal,
  }
}

#[must_use]
fn startup<R>() -> impl Effect<((), ()), Fault, R>
where
  R: Provides<Display, Service: Console<Error = Fault>>
    + Provides<Journal, Service: Console<Error = Fault>>,
{
  service(Display, announce()).zip(service(Journal, print("recorded")))
}

#[test]
fn sibling_constructors_share_one_input_and_route_to_distinct_outputs() -> Result<(), Fault> {
  let mut primary = String::new();
  let mut secondary = String::new();
  let left_output = Output(&mut primary);
  let right_output = Output(&mut secondary);
  let first = |count: &mut u32| {
    *count = count.within_limits_add(1);
    Ok(left_output)
  };
  let second = |count: &mut u32| {
    *count = count.within_limits_add(1);
    Ok(right_output)
  };
  let outputs = layer::effect(
    first
      .zip(second)
      .map(|(screen, log)| Outputs { screen, log }),
  );
  let mut count = 0;
  outputs.provide(startup()).run(&mut count)?;
  assert_eq!(count, 2);
  assert_eq!(primary, "boot ready");
  assert_eq!(secondary, "recorded");
  Ok(())
}

#[test]
fn a_failing_journal_leaves_the_display_available() {
  let mut primary = String::new();
  let mut outputs = Outputs {
    screen: Output(&mut primary),
    log: Full,
  };
  assert_eq!(size_of_val(&outputs), size_of_val(&outputs.screen));
  assert_eq!(startup().run(&mut outputs), Err(Fault::Full));
  assert_eq!(service(Display, print("!")).run(&mut outputs), Ok(()));
  assert_eq!(primary, "boot ready!");
}

mod hosted {
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_effect_hosted::async_effect::TestClock;
  use console_core_effect_hosted::{AsyncLayer, Cause, Effect, Exit, Runtime};
  use console_core_time::Duration;
  use std::io;
  use std::sync::mpsc;

  #[derive(Debug, Eq, PartialEq)]
  enum Fault {
    Open,
    Release,
    Trace,
  }

  #[test]
  fn a_hidden_dependency_outlives_the_program_and_is_rebuilt_per_run() {
    let (report, trace) = mpsc::sync_channel(8);
    let opened = report.clone();
    let closed = report.clone();
    let upstream = AsyncLayer::scoped(
      Effect::<u32, Fault>::from_sync(move |_| {
        opened.try_send("open").map_err(|_| Fault::Trace)?;
        Ok(42)
      }),
      move |_| {
        let sent = closed.try_send("close").map_err(|_| Fault::Trace);
        async move { sent }
      },
    );
    let downstream = AsyncLayer::effect(Effect::from_sync(|value: &u32| Ok(value.to_string())));
    let program = Effect::from_sync(move |text: &String| {
      report.try_send("run").map_err(|_| Fault::Trace)?;
      Ok(text.clone())
    });
    let ready = upstream.then(downstream).provide(program);
    assert_eq!(trace.try_recv(), Err(mpsc::TryRecvError::Empty));
    let runtime = Runtime::default();

    for run in [ready.clone(), ready] {
      assert!(matches!(runtime.run(run, ()), Exit::Success(text) if text == "42"));
      assert_eq!(
        trace.try_iter().collect::<Vec<_>>(),
        ["open", "run", "close"]
      );
    }
  }

  #[test]
  fn failed_acquisition_retains_the_original_and_cleanup_errors() {
    let parent = AsyncLayer::scoped(Effect::<(), Fault>::succeed(()), |_| async {
      Err(Fault::Release)
    });
    let child = AsyncLayer::effect(Effect::<u32, Fault>::fail(|| Fault::Open));
    let program = parent.then(child).provide(Effect::succeed(()));
    assert!(matches!(
      Runtime::default().run(program, ()),
      Exit::Failure(Cause::Sequential(first, second))
        if matches!((first.as_ref(),second.as_ref()), (Cause::Fail(Fault::Open), Cause::Fail(Fault::Release)))
    ));
  }

  #[test]
  fn interruption_closes_the_dependent_before_its_provider() -> io::Result<()> {
    let (report, trace) = mpsc::sync_channel(3);
    let closed = report.clone();
    let parent = AsyncLayer::scoped(Effect::<u32, Fault>::succeed(1), move |service| {
      let sent = closed.try_send(*service).map_err(|_| Fault::Trace);
      async move { sent }
    });
    let child = AsyncLayer::scoped(
      Effect::from_sync(|value: &u32| Ok(value.within_limits_add(1))),
      move |service| {
        let sent = report.try_send(*service).map_err(|_| Fault::Trace);
        async move { sent }
      },
    );
    let clock = TestClock::default();
    let program = parent
      .then(child)
      .provide(Effect::sleep(Duration::from_secs(1)));
    let running = Runtime::from(clock.clone()).start(program, ())?;
    clock.wait_for_sleepers(1, Duration::from_secs(3))?;
    let Ok(()) = running.interrupt();
    assert!(matches!(running.wait(), Exit::Failure(Cause::Interrupt)));
    assert_eq!(trace.try_iter().collect::<Vec<_>>(), [2, 1]);
    Ok(())
  }
}

#[test]
fn scoped_handles_share_the_owner_and_preserve_both_failures() {
  use console_core_effect_hosted::portable::{ScopeError, using};

  let mut trace = Vec::new();
  let open = |owner: &mut Vec<u8>| {
    owner.push(1);
    Ok(7)
  };
  let program = using(
    open,
    |handle| {
      move |owner: &mut Vec<u8>| {
        owner.push(handle);
        Err::<(), _>(Fault::Full)
      }
    },
    |handle| {
      move |owner: &mut Vec<u8>| {
        owner.push(handle);
        Err(Fault::Unavailable)
      }
    },
  );

  assert!(trace.is_empty());
  assert_eq!(
    program.run(&mut trace),
    Err(ScopeError::UseAndRelease(Fault::Full, Fault::Unavailable))
  );
  assert_eq!(trace, [1, 7, 7]);
}

#[test]
fn a_failed_open_skips_both_use_and_release() {
  use console_core_effect_hosted::portable::{ScopeError, using};

  let program = using(
    |_: &mut u8| Err::<(), _>(Fault::Unavailable),
    |()| {
      |owner: &mut u8| {
        *owner = 1;
        Ok::<_, Fault>(())
      }
    },
    |()| {
      |owner: &mut u8| {
        *owner = 2;
        Ok(())
      }
    },
  );
  let mut owner = 0;
  assert_eq!(
    program.run(&mut owner),
    Err(ScopeError::Acquire(Fault::Unavailable))
  );
  assert_eq!(owner, 0);
}

#[test]
fn cleanup_failure_after_success_is_visible_to_the_caller() {
  use console_core_effect_hosted::portable::{ScopeError, from_result, using};

  let program = using(
    from_result(Ok(7)),
    |handle| from_result(Ok::<_, Fault>(handle)),
    |_| from_result(Err(Fault::Full)),
  );
  assert_eq!(program.run(&mut ()), Err(ScopeError::Release(Fault::Full)));
}

#[test]
fn nested_scopes_close_in_reverse_order_and_keep_the_inner_fault() {
  use console_core_effect_hosted::portable::{ScopeError, from_result, using};

  let outer = using(
    |trace: &mut Vec<u8>| {
      trace.push(1);
      Ok(1)
    },
    |_| {
      using(
        |trace: &mut Vec<u8>| {
          trace.push(2);
          Ok(2)
        },
        |_| from_result(Err::<(), _>("interrupted")),
        |id| {
          move |trace: &mut Vec<u8>| {
            trace.push(id);
            Err(Fault::Full)
          }
        },
      )
    },
    |id| {
      move |trace: &mut Vec<u8>| {
        trace.push(id);
        Err(Fault::Unavailable)
      }
    },
  );

  let mut trace = Vec::new();
  let inner = ScopeError::UseAndRelease("interrupted", Fault::Full);
  assert_eq!(
    outer.run(&mut trace),
    Err(ScopeError::UseAndRelease(inner, Fault::Unavailable))
  );
  assert_eq!(trace, [1, 2, 2, 1]);
}
