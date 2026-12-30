use console_core_effect::{
  environment, path, platform,
  portable::{Effect, Layer, Never, service},
  redaction::Redacted,
  testing::{Denied, Variables},
};

#[test]
fn the_platform_only_resolves_the_selected_roles() {
  let bundle = platform::Platform {
    files: (),
    paths: (),
    environment: Variables(&[("theme", Some("dark")), ("locale", None)]),
    processes: (),
    terminal: (),
    diagnostics: (),
    clock: (),
    random: (),
  };
  let provider = platform::layer(|_: &mut ()| Ok::<_, Denied>(bundle));
  let read = service(platform::Settings, environment::read("theme"))
    .zip(service(platform::Settings, environment::read("locale")));
  assert_eq!(
    provider.provide(read).run(&mut ()),
    Ok((Some("dark"), None))
  );
  let mut settings = Variables(&[]);
  assert_eq!(environment::read("theme").run(&mut settings), Err(Denied));
}

#[test]
fn malformed_components_cannot_invoke_the_directory_provider() {
  struct Directory;

  impl path::Directory for Directory {
    type Error = Never;
    type Child = u8;

    fn child(&mut self, component: &str) -> Result<u8, Never> {
      assert_eq!(component, "notes");
      Ok(9)
    }
  }

  for component in ["", ".", "..", "../../etc", "root\\file", "x:y", "name\0"] {
    assert_eq!(
      path::child(component).run(&mut Directory),
      Err(path::Failure::InvalidComponent)
    );
  }

  assert_eq!(path::child("notes").run(&mut Directory), Ok(9));
}

#[test]
fn diagnostics_and_refusals_do_not_expose_a_secret() {
  let Ok(value) = Redacted::new("hidden");
  assert_eq!(format!("{value:?} {value}"), "[redacted] [redacted]");
  let mut accessed = None;
  let denied = value.use_with(
    |_: &mut Option<()>| Err(Denied),
    |_, marker| {
      *marker = Some(());
      Ok(())
    },
  );
  assert_eq!(denied.run(&mut accessed), Err(Denied));
  assert_eq!(accessed, None);
}

#[cfg(feature = "host")]
mod hosted {
  use console_core_effect::{
    AsyncLayer, Effect, Exit, Runtime,
    async_effect::DriveError,
    layer_memoization,
    metric::{Distribution, Outcome},
    platform_logger::{Annotation, LogDestination, Message, Settings, Severity},
    platform_runtime, portable,
  };
  use console_core_time::Duration;
  use std::sync::mpsc;

  #[doc = "Runtime::run drives this root on the calling thread. The destination accepts a function pointer, so its observation stays on the test thread."]
  #[test]
  fn platform_reports_the_failure_once_and_preserves_its_typed_cause() {
    use console_core_effect::Cause;
    use std::cell::Cell;

    std::thread_local! {
      static REPORT: Cell<Option<()>> = const { Cell::new(None) };
    }

    const OUTPUT: &LogDestination = &LogDestination {
      minimum: Severity::Error,
      write: |record| {
        assert_eq!(record.module, "platform_runtime");
        assert_eq!(record.severity, Severity::Error);
        assert!(record.message.to_string().starts_with("program failed"));
        assert_eq!(REPORT.replace(Some(())), None);
      },
    };
    let Ok(runtime) = Runtime::default().with_logging(Settings {
      minimum: Severity::Error,
      destination: Some(OUTPUT),
    });
    let app = platform_runtime::program(
      AsyncLayer::value(()),
      Effect::<(), _>::fail(|| "private failure"),
      Effect::succeed(()),
    );
    assert!(matches!(
      runtime.run(app, ()),
      Exit::Failure(Cause::Fail("private failure"))
    ));
    assert_eq!(REPORT.take(), Some(()));
  }

  #[test]
  fn a_graph_shares_one_scoped_service_per_root_and_drains_in_order() {
    fn shared_value<S: AsRef<u8>>((left, right): &(S, S)) -> Result<u8, ()> {
      std::ptr::eq(left.as_ref(), right.as_ref())
        .then_some(*left.as_ref())
        .ok_or(())
    }

    let (sent, events) = mpsc::sync_channel(8);
    let on_open = sent.clone();
    let on_close = sent.clone();
    let source = AsyncLayer::scoped(
      Effect::<_, (), ()>::from_sync(move |_| {
        on_open.try_send("open").map(|()| 42_u8).map_err(|_| ())
      }),
      move |_| {
        let end = on_close.try_send("release").map_err(|_| ());
        core::future::ready(end)
      },
    );
    let Ok(shared) = layer_memoization::graph(source, |reuse| reuse.clone().zip(reuse));
    let shutdown = Effect::from_sync(move |_| sent.try_send("shutdown").map_err(|_| ()));
    let app = platform_runtime::program(shared, Effect::from_sync(shared_value), shutdown);
    let runtime = Runtime::default();

    for _ in 0..2 {
      assert!(matches!(runtime.run(app.clone(), ()), Exit::Success(42)));
    }

    assert!(
      events
        .try_iter()
        .eq(["open", "shutdown", "release", "open", "shutdown", "release"])
    );
  }

  #[test]
  fn scoped_diagnostics_record_the_same_span_and_virtual_time() -> Result<(), DriveError> {
    const OUTPUT: &LogDestination = &LogDestination {
      minimum: Severity::Trace,
      write: |record| {
        assert_eq!(record.severity, Severity::Info);
        assert_eq!(record.module, "test");
        assert_eq!(
          record.message.to_string(),
          "started span=1 source=\"local\""
        );
      },
    };
    let Ok(configured) = Runtime::default().with_logging(Settings {
      minimum: Severity::Warning,
      destination: Some(OUTPUT),
    });
    let Ok(runtime) = configured.with_recorder(|_| {});
    let (sender, samples) = mpsc::sync_channel(1);
    let message = Effect::<(), ()>::log(
      Severity::Info,
      Message {
        module: "test",
        text: "started",
      },
    );
    let quiet = Effect::log(
      Severity::Info,
      Message {
        module: "test",
        text: "quiet",
      },
    );
    let job = message
      .annotate(Annotation {
        key: "source",
        value: "local",
      })
      .with_log_level(Severity::Info)
      .zip(quiet)
      .zip(Effect::sleep(Duration::from_millis(17)))
      .measure("refresh", move |sample| {
        assert_eq!(sender.try_send(sample), Ok(()));
        Ok(())
      })
      .with_span("refresh");
    let Ok(mut driver) = runtime.test_driver(job, (), 10);
    driver.advance_by(Duration::from_secs(1))?;
    assert!(matches!(driver.exit(), Ok(Some(Exit::Success(_)))));
    let mut distribution = Distribution::default();

    for sample in samples.try_iter() {
      assert_eq!(sample.span, Some(1));
      assert_eq!(sample.outcome, Outcome::Success);
      let Ok(()) = portable::Effect::run(Distribution::observe(sample), &mut distribution);
    }

    assert_eq!(distribution.buckets, [0, 0, 1, 0]);
    assert_eq!(distribution.latest, Duration::from_millis(17));
    Ok(())
  }
}
