use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::{Duration, DurationArithmetic};
use std::io::{self, Write};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, mpsc};

use console_core_effect::async_effect::TestClock;
use console_core_effect::{AsyncLayer, Cause, Effect, Exit, Runtime};
use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;
use console_operating_system_linux::compute_map;
use console_operating_system_linux::program_runtime::compute::effect::{
  Compute, ComputeError, Program, VulkanMode, WorkerPlacement,
};
use console_operating_system_linux::program_runtime::compute::machine::{
  Continuation, Decision, Error, Limits, Machine, TransitionTable,
};

const WAIT: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_secs(1);
const TWO: NonZeroU32 = {
  let Ok(value) = WithinLimits(NonZeroU32::MIN).add(1);
  value
};
const FOUR: NonZeroU32 = {
  let Ok(value) = WithinLimits(NonZeroU32::MIN).add(3);
  value
};

#[derive(Debug)]
enum ApplicationError {
  Worker,
  Transition,
  Denied,
}

impl From<ComputeError> for ApplicationError {
  fn from(_: ComputeError) -> Self {
    Self::Worker
  }
}

impl From<Error> for ApplicationError {
  fn from(_: Error) -> Self {
    Self::Transition
  }
}

compute_map! {
  static TRANSITION = [64, 1, 1] |item| {
    let Ok(lane): Result<u32, Never> = item.index();
    let Ok(state): Result<u32, Never> = item.word(u32::wrapping_mul(2, lane));
    let Ok(event): Result<u32, Never> = item.word(u32::wrapping_add(u32::wrapping_mul(2, lane), 1));

    let mut result: u32 = u32::wrapping_mul(event, 2);

    match state {
      0u32 => { result = u32::wrapping_add(event, 1); }
      _ => {}
    }

    result
  }
}

compute_map! {
  static DECODE_RGB565 = [64, 1, 1] |item| {
    let Ok(lane): Result<u32, Never> = item.index();
    let Ok(state): Result<u32, Never> = item.word(u32::wrapping_mul(2, lane));
    let Ok(event): Result<u32, Never> = item.word(u32::wrapping_add(u32::wrapping_mul(2, lane), 1));
    let mut result: u32 = event;

    match state {
      1u32 => {
        let red: u32 = u32::wrapping_div(u32::wrapping_mul(u32::wrapping_shr(event, 11) & 31, 255), 31);
        let green: u32 = u32::wrapping_div(u32::wrapping_mul(u32::wrapping_shr(event, 5) & 63, 255), 63);
        let blue: u32 = u32::wrapping_div(u32::wrapping_mul(event & 31, 255), 31);
        result = u32::wrapping_shl(red, 16) | u32::wrapping_shl(green, 8) | blue;
      }
      _ => {}
    }

    result
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the compute projection retains the runtime's service for the lifetime of a queued dispatch"
  )
)]
#[cfg(test)]
fn staggered_decodes(
  layer: AsyncLayer<Compute, ComputeError>,
  shader: Option<PathBuf>,
  on_first_reply: impl FnOnce(),
) -> io::Result<Vec<u32>> {
  let (report, replies) = mpsc::sync_channel(2);
  let (decoded, early_decode) = mpsc::sync_channel(1);
  let program = Program {
    kernel: &DECODE_RGB565,
    spirv: shader,
  };
  let Ok(machine) = Machine::new(
    "staggered RGB565 decodes",
    program,
    Arc::clone,
    move |state, proposal| match (state.state, state.event, proposal) {
      (0, 1, 1) | (0, 2, 2) => {
        let announce = report.clone();
        let (delay, pixel) = match proposal {
          1 => (TICK, 0xf800),
          _ => (TICK.within_limits_multiply(2), 0x001f),
        };
        Decision::Perform(Effect::sleep(delay).and_then(move |()| {
          let notice = announce.clone();
          Effect::from_async(move |_| {
            let sent = notice.clone();
            async move {
              sent.try_send(proposal).map_err(io::Error::other)?;
              Ok(Continuation {
                state: 1,
                event: pixel,
              })
            }
          })
        }))
      }
      (1, 0xf800, 0xff0000) => {
        let report_decode = decoded.clone();
        Decision::Perform(Effect::from_async(move |_| {
          let send_decode = report_decode.clone();
          async move {
            send_decode.try_send(proposal).map_err(io::Error::other)?;
            Ok(Continuation {
              state: 2,
              event: proposal,
            })
          }
        }))
      }
      (1, _, _) | (2, 0xff0000, 0xff0000) => Decision::Complete(proposal),
      _ => Decision::Reject,
    },
  );
  let budget = Limits {
    rounds: NonZeroU32::MIN.within_limits_add(2),
    concurrent_effects: TWO,
  };
  let clock = TestClock::default();
  let lanes = vec![
    Continuation { state: 0, event: 1 },
    Continuation {
      state: 1,
      event: 0x07e0,
    },
    Continuation { state: 0, event: 2 },
  ];
  let running = Runtime::from(clock.clone())
    .start(layer.provide(machine.run(lanes, budget)), ())?;
  clock.wait_for_sleepers(2, WAIT)?;
  let Ok(()) = clock.adjust(TICK);
  assert_eq!(replies.recv_timeout(WAIT), Ok(1));
  assert_eq!(early_decode.recv_timeout(WAIT), Ok(0xff0000));
  assert_eq!(replies.try_recv(), Err(mpsc::TryRecvError::Empty));
  on_first_reply();
  let Ok(()) = clock.adjust(TICK);
  assert_eq!(replies.recv_timeout(WAIT), Ok(2));

  match running.wait() {
    Exit::Success(values) => Ok(values),
    Exit::Failure(fault) => Err(io::Error::other(format!("{fault:?}"))),
  }
}

#[test]
fn a_ready_decode_finishes_while_an_unrelated_input_is_pending() -> io::Result<()> {
  let _source = DECODE_RGB565.glsl()?;
  let (announce, batches) = mpsc::sync_channel(4);
  let layer = Compute::scripted_layer(move || {
    let reported = announce.clone();
    move |work, _| reported.try_send(work.size).map_err(io::Error::other)
  });
  let output = staggered_decodes(layer, None, || {
    assert_eq!(batches.recv_timeout(WAIT), Ok(3));
    assert_eq!(batches.recv_timeout(WAIT), Ok(1));
    assert_eq!(batches.recv_timeout(WAIT), Ok(1));
  })?;
  assert_eq!(batches.try_iter().collect::<Vec<_>>(), [1]);
  assert_eq!(output, [0xff0000, 0x00ff00, 0x0000ff]);
  Ok(())
}

fn program(shader: Option<PathBuf>) -> Result<Program, Never> {
  Ok(Program {
    kernel: &TRANSITION,
    spirv: shader,
  })
}

fn initial() -> Result<Vec<Continuation>, Never> {
  Ok(vec![
    Continuation { state: 0, event: 5 },
    Continuation { state: 0, event: 9 },
  ])
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the compute projection retains the runtime's service for the lifetime of a queued dispatch"
  )
)]
fn test_machine(
  shader: Option<PathBuf>,
  reported: mpsc::SyncSender<()>,
  delay: Duration,
) -> Result<Machine<ComputeError, Compute>, Never> {
  let Ok(program) = program(shader);
  Machine::new(
    "portable machine test",
    program,
    Arc::clone,
    move |state, word| match (
      state.state,
      word == state.event.wrapping_add(1),
      word == state.event.wrapping_mul(2),
    ) {
      (0, true, _) => {
        let notice = reported.clone();
        Decision::Perform(Effect::sleep(delay).and_then(move |()| {
          let done = notice.clone();
          Effect::from_async(move |_| {
            let announce = done.clone();
            async move {
              let _metadata = console_core_atomic_writes::LocalFiles::run(
                console_core_atomic_writes::filesystem::metadata(env!("CARGO_MANIFEST_DIR")),
              )?;
              announce.try_send(()).map_err(io::Error::other)?;
              Ok(Continuation {
                state: 1,
                event: word,
              })
            }
          })
        }))
      }
      (1, _, true) => Decision::Complete(word),
      _ => Decision::Reject,
    },
  )
}

#[test]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the test exercises the runtime's shared service projection across an effect and a compute request"
  )
)]
fn an_application_effect_keeps_its_services_and_typed_failure() {
  type Services = (Arc<Compute>, Arc<u32>);
  let Ok(program) = program(None);
  let Ok(machine) = Machine::new(
    "portable application effect",
    program,
    |services: &Arc<Services>| Arc::clone(&services.0),
    |_, _| {
      Decision::Perform(Effect::from_async(|services: Arc<Services>| async move {
        match *services.1 {
          42 => Err(ApplicationError::Denied),
          event => Ok(Continuation { state: 1, event }),
        }
      }))
    },
  );
  let layer = Compute::worker_layer(WorkerPlacement::SerialCpu).zip(AsyncLayer::value(42));
  let Ok(input) = initial();
  let budget = Limits {
    rounds: TWO,
    concurrent_effects: NonZeroU32::MIN,
  };
  let exit = Runtime::default().run(layer.provide(machine.run(input, budget)), ());
  assert!(matches!(
    exit,
    Exit::Failure(Cause::Fail(ApplicationError::Denied))
  ));
}

#[test]
fn bounded_concurrency_preserves_result_order_and_resumes_after_host_io() -> io::Result<()> {
  let (reported, calls) = mpsc::sync_channel(4);
  let Ok(machine) = test_machine(None, reported, TICK);
  let Ok(input) = initial();
  let budget = Limits {
    rounds: TWO,
    concurrent_effects: TWO,
  };
  let clock = TestClock::default();
  let running = Runtime::from(clock.clone())
    .start(Compute::cpu_layer().provide(machine.run(input, budget)), ())?;
  clock.wait_for_sleepers(2, WAIT)?;
  assert_eq!(calls.try_iter().count(), 0);
  let Ok(()) = clock.adjust(TICK);
  assert!(matches!(running.wait(), Exit::Success(values) if values == [12, 20]));
  assert_eq!(calls.try_iter().count(), 2);
  Ok(())
}

#[test]
fn exhausting_the_transition_budget_does_not_start_pending_effects() {
  let (reported, calls) = mpsc::sync_channel(4);
  let Ok(machine) = test_machine(None, reported, Duration::ZERO);
  let Ok(input) = initial();
  let budget = Limits {
    rounds: NonZeroU32::MIN,
    concurrent_effects: NonZeroU32::MIN,
  };
  let result = Runtime::default().run(
    Compute::serial_cpu_layer().provide(machine.run(input, budget)),
    (),
  );
  assert!(
    matches!(result, Exit::Failure(Cause::Fail(ComputeError::Dispatch(error)))
    if matches!(error.get_ref().and_then(|fault| fault.downcast_ref::<Error>()), Some(Error::RoundsExhausted)))
  );
  assert_eq!(calls.try_iter().count(), 0);
}

#[test]
fn an_unauthorized_lane_prevents_the_wave_from_starting_effects() {
  let (reported, calls) = mpsc::sync_channel(4);
  let Ok(machine) = test_machine(None, reported, Duration::ZERO);
  let budget = Limits {
    rounds: TWO,
    concurrent_effects: TWO,
  };
  let input = vec![
    Continuation { state: 0, event: 5 },
    Continuation { state: 2, event: 9 },
  ];
  let result = Runtime::default().run(
    Compute::serial_cpu_layer().provide(machine.run(input, budget)),
    (),
  );
  assert!(
    matches!(result, Exit::Failure(Cause::Fail(ComputeError::Dispatch(error)))
    if matches!(error.get_ref().and_then(|fault| fault.downcast_ref::<Error>()), Some(Error::InvalidReply)))
  );
  assert_eq!(calls.try_iter().count(), 0);
}

#[test]
fn cancellation_cannot_commit_a_transition_returned_late() -> io::Result<()> {
  let (reported, calls) = mpsc::sync_channel(4);
  let (began, started) = mpsc::sync_channel(1);
  let (release, gate) = mpsc::sync_channel(1);
  let unopened = Mutex::new(Some(gate));
  let layer = Compute::scripted_layer(move || {
    let receiver = unopened.lock().take();
    let announce = began.clone();
    move |_, _| {
      let wait = receiver
        .as_ref()
        .ok_or_else(|| io::Error::other("missing worker gate"))?;
      announce.try_send(()).map_err(io::Error::other)?;
      wait.recv_timeout(WAIT).map_err(io::Error::other)
    }
  });
  let Ok(machine) = test_machine(None, reported, Duration::ZERO);
  let Ok(input) = initial();
  let budget = Limits {
    rounds: TWO,
    concurrent_effects: TWO,
  };
  let running = Runtime::default().start(layer.provide(machine.run(input, budget)), ())?;
  started.recv_timeout(WAIT).map_err(io::Error::other)?;
  let Ok(()) = running.interrupt();
  release.try_send(()).map_err(io::Error::other)?;
  assert!(matches!(running.wait(), Exit::Failure(Cause::Interrupt)));
  assert_eq!(calls.try_iter().count(), 0);
  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the compute projection retains the runtime's service for the lifetime of a queued dispatch"
  )
)]
#[cfg(test)]
fn run_table(
  layer: console_core_effect::AsyncLayer<Compute, ComputeError>,
  shader: Option<PathBuf>,
) -> io::Result<()> {
  let two = NonZeroU32::MIN.within_limits_add(1);
  let table = TransitionTable::new(two, two, vec![7, 9, 20, 30]).map_err(io::Error::other)?;
  let Ok(machine) = Machine::from_table(
    "portable table test",
    table,
    shader,
    Arc::clone,
    |state, word| match state.state {
      0 => Decision::Continue(Continuation {
        state: 1,
        event: u32::from(word == 9),
      }),
      1 => Decision::Complete(word),
      _ => Decision::<ComputeError, Compute>::Reject,
    },
  );
  let budget = Limits {
    rounds: TWO,
    concurrent_effects: NonZeroU32::MIN,
  };
  let input = vec![
    Continuation { state: 0, event: 0 },
    Continuation { state: 0, event: 1 },
  ];
  let result = Runtime::default().run(layer.provide(machine.run(input, budget)), ());
  assert!(matches!(result, Exit::Success(values) if values == [20, 30]));
  Ok(())
}

#[test]
fn a_table_requires_a_complete_bounded_shape_and_runs_without_a_custom_kernel() -> io::Result<()>
{
  assert!(matches!(
    TransitionTable::new(NonZeroU32::MIN, NonZeroU32::MIN, vec![]),
    Err(Error::InvalidTable),
  ));
  let _table_shader = TransitionTable::glsl()?;
  let _custom_shader = TRANSITION.glsl()?;
  run_table(Compute::serial_cpu_layer(), None)
}

#[derive(Debug, PartialEq, Eq)]
enum WorkflowEvent {
  Read(u32),
  TimerElapsed(u32),
  Published(u32),
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the compute projection retains the runtime's service for the lifetime of a queued dispatch"
  )
)]
#[cfg(test)]
fn workflow(
  layer: AsyncLayer<Compute, ComputeError>,
  shader: Option<PathBuf>,
) -> io::Result<(Vec<u32>, Vec<WorkflowEvent>)> {
  let (recorded, trace) = mpsc::sync_channel(3);
  let (publish, publication) = mpsc::sync_channel(1);
  let Ok(program) = program(shader);
  let Ok(machine) = Machine::new(
    "portable effect series",
    program,
    Arc::clone,
    move |state, proposal| {
      let incremented = proposal == state.event.wrapping_add(1);
      let doubled = proposal == state.event.wrapping_mul(2);

      match (state.state, incremented, doubled) {
        (0, true, _) => {
          let announce = recorded.clone();
          Decision::Perform(Effect::from_async(move |_| {
            let notice = announce.clone();
            async move {
              let manifest = console_core_atomic_writes::LocalFiles::run(
                console_core_atomic_writes::filesystem::read(concat!(
                  env!("CARGO_MANIFEST_DIR"),
                  "/Cargo.toml"
                )),
              )?;
              let first = manifest
                .first()
                .copied()
                .ok_or_else(|| io::Error::other("empty manifest"))?;
              let event = u32::from(first);
              notice
                .try_send(WorkflowEvent::Read(event))
                .map_err(io::Error::other)?;
              Ok(Continuation { state: 1, event })
            }
          }))
        }
        (1, _, true) => {
          let announce = recorded.clone();
          Decision::Perform(Effect::sleep(TICK).and_then(move |()| {
            let notice = announce.clone();
            Effect::from_async(move |_| {
              let report = notice.clone();
              async move {
                report
                  .try_send(WorkflowEvent::TimerElapsed(proposal))
                  .map_err(io::Error::other)?;
                Ok(Continuation {
                  state: 2,
                  event: proposal,
                })
              }
            })
          }))
        }
        (2, _, true) => {
          let announce = recorded.clone();
          let publishing = publish.clone();
          Decision::Perform(Effect::from_async(move |_| {
            let notice = announce.clone();
            let send = publishing.clone();
            async move {
              send.try_send(proposal).map_err(io::Error::other)?;
              notice
                .try_send(WorkflowEvent::Published(proposal))
                .map_err(io::Error::other)?;
              Ok(Continuation {
                state: 3,
                event: proposal,
              })
            }
          }))
        }
        (3, _, true) => Decision::Complete(proposal),
        _ => Decision::Reject,
      }
    },
  );
  let budget = Limits {
    rounds: FOUR,
    concurrent_effects: NonZeroU32::MIN,
  };
  let clock = TestClock::default();
  let running = Runtime::from(clock.clone()).start(
    layer.provide(machine.run(vec![Continuation { state: 0, event: 0 }], budget)),
    (),
  )?;
  clock.wait_for_sleepers(1, WAIT)?;
  assert_eq!(publication.try_recv(), Err(mpsc::TryRecvError::Empty));
  let Ok(()) = clock.adjust(TICK);
  let values = match running.wait() {
    Exit::Success(values) => values,
    Exit::Failure(fault) => return Err(io::Error::other(format!("{fault:?}"))),
  };
  assert_eq!(publication.try_iter().collect::<Vec<_>>(), [364]);
  Ok((values, trace.try_iter().collect()))
}

#[test]
fn a_workflow_reads_waits_and_publishes_in_order() -> io::Result<()> {
  let actual = workflow(Compute::serial_cpu_layer(), None)?;
  assert_eq!(
    actual,
    (
      vec![728],
      vec![
        WorkflowEvent::Read(91),
        WorkflowEvent::TimerElapsed(182),
        WorkflowEvent::Published(364)
      ],
    )
  );
  Ok(())
}

#[test]
#[ignore = "requires a Vulkan worker plus PORTABLE_MACHINE_WORKER and PORTABLE_MACHINE_SPIRV"]
#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "this test owns the PORTABLE_MACHINE_WORKER and PORTABLE_MACHINE_SPIRV development paths and reads them once before launching jobs"
  )
)]
fn vulkan_and_cpu_resume_the_same_program() -> io::Result<()> {
  let path = |name| {
    std::env::var_os(name)
      .map(PathBuf::from)
      .ok_or_else(|| io::Error::other(format!("missing {name}")))
  };
  let worker = path("PORTABLE_MACHINE_WORKER")?;
  let shader = path("PORTABLE_MACHINE_SPIRV")?;
  let transition_source = TRANSITION.glsl()?;
  compile(&shader, &transition_source)?;

  let (reported, calls) = mpsc::sync_channel(4);

  let (decode_shader, decode_source) =
    prepare_decode_shader(&worker, &shader, &reported, &calls)?;
  check_decode_source(worker, &shader, decode_shader, &decode_source)
}

#[cfg(test)]
fn prepare_decode_shader(
  worker: &PathBuf,
  shader: &PathBuf,
  reported: &std::sync::mpsc::SyncSender<()>,
  calls: &std::sync::mpsc::Receiver<()>,
) -> io::Result<(PathBuf, std::string::String)> {
  for (layer, spirv) in [
    (Compute::serial_cpu_layer(), None),
    (
      Compute::vulkan_layer(worker.clone(), VulkanMode::Require),
      Some(shader.clone()),
    ),
  ] {
    let Ok(machine) = test_machine(spirv, reported.clone(), Duration::ZERO);
    let Ok(input) = initial();
    let budget = Limits {
      rounds: TWO,
      concurrent_effects: NonZeroU32::MIN,
    };
    let result = Runtime::default().run(layer.provide(machine.run(input, budget)), ());
    assert!(matches!(result, Exit::Success(values) if values == [12, 20]));
  }

  assert_eq!(calls.try_iter().count(), 4);
  let cpu_workflow = workflow(Compute::serial_cpu_layer(), None)?;
  let gpu_workflow = workflow(
    Compute::vulkan_layer(worker.clone(), VulkanMode::Require),
    Some(shader.clone()),
  )?;
  assert_eq!(gpu_workflow, cpu_workflow);
  let decode_shader = shader.with_extension("decode.spv");
  let decode_source = DECODE_RGB565.glsl()?;
  Ok((decode_shader, decode_source))
}

#[cfg(test)]
fn check_decode_source(
  worker: PathBuf,
  shader: &PathBuf,
  decode_shader: PathBuf,
  decode_source: &str,
) -> io::Result<()> {
  compile(&decode_shader, decode_source)?;
  let cpu = staggered_decodes(Compute::cpu_layer(), None, || {})?;
  let gpu = staggered_decodes(
    Compute::vulkan_layer(worker.clone(), VulkanMode::Require),
    Some(decode_shader),
    || {},
  )?;
  assert_eq!(gpu, cpu);
  let table_shader = shader.with_extension("table.spv");
  let table_source = TransitionTable::glsl()?;
  compile(&table_shader, &table_source)?;
  run_table(
    Compute::vulkan_layer(worker, VulkanMode::Require),
    Some(table_shader),
  )
}

#[cfg(test)]
fn compile(shader: &std::path::Path, source: &str) -> io::Result<()> {
  let Ok(mut command) = console_core_external_programs::Program::GlslangValidator.command();
  let mut compiler = command
    .args([
      "--stdin",
      "-S",
      "comp",
      "--target-env",
      "vulkan1.0",
      "-V",
      "-o",
    ])
    .arg(shader)
    .stdin(Stdio::piped())
    .spawn()?;
  let mut input = compiler
    .stdin
    .take()
    .ok_or_else(|| io::Error::other("missing compiler input"))?;
  input.write_all(source.as_bytes())?;
  drop(input);
  let compiled = console_program_lifetime::Children::wait(
    &mut console_program_lifetime::LocalChildren,
    &mut compiler,
  )?;
  assert!(compiled.success());

  Ok(())
}
