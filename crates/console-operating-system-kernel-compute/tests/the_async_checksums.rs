#![cfg(all(target_os = "linux", feature = "hosted-compute"))]

use console_core_computer_concepts::Equality;
use console_core_time::Duration;
use std::io;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use console_core_effect::async_effect::TestClock;
use console_core_effect::{Cause, Effect, Exit, Runtime};
use console_kernel::compute::{BLOCK_BYTES, checksum_sum};
use console_operating_system::program_runtime::compute::Backend;
use console_operating_system::program_runtime::compute::effect::{Compute, ComputeError};
use console_operating_system_kernel_compute::{Checksummed, Output, checksums_effect};

const LIMIT: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_secs(1);

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the batch becomes immutable input for a reusable checksum recipe"
  )
)]
fn checksum(count: u32) -> io::Result<(Effect<Checksummed, ComputeError, Compute>, u32)> {
  let blocks: Vec<_> = (0..count).map(|_| [29; BLOCK_BYTES]).collect();
  let mut scratch = vec![0; blocks.len()];
  let report = |fault| io::Error::other(format!("{fault:?}"));
  let expected = checksum_sum(&blocks, &mut scratch).map_err(report)?;
  let effect = checksums_effect(Arc::from(blocks), Output::Sum, None).map_err(report)?;

  Ok((effect, expected))
}

#[test]
fn a_failed_gpu_attempt_falls_back_to_one_cpu_result() -> io::Result<()> {
  let (checksum, expected) = checksum(3)?;
  let (report, attempts) = mpsc::sync_channel(8);
  let layer = Compute::scripted_layer(move || {
    let announce = report.clone();
    move |_, backend| {
      announce.try_send(backend).map_err(io::Error::other)?;

      match backend {
        Backend::Vulkan => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
        Backend::Cpu | Backend::SerialCpu => Ok(()),
      }
    }
  });
  let running = Runtime::default().start(layer.provide(checksum), ())?;
  let exit = running.wait();
  assert!(matches!(exit, Exit::Success(Checksummed::Sum(sum)) if sum == expected));
  assert_eq!(
    attempts.try_iter().collect::<Vec<_>>(),
    [Backend::Vulkan, Backend::Cpu]
  );
  Ok(())
}

#[test]
fn interrupted_checksums_discard_a_late_reply_and_remove_queued_work() -> io::Result<()> {
  let (submitted, began) = mpsc::sync_channel(8);
  let (resume, blocked) = mpsc::sync_channel(8);
  let (cancelled, observed) = mpsc::sync_channel(8);
  let first_input = 3;
  let queued_input = 5;
  let final_input = 7;
  let layer = blocked_layer(submitted, blocked, first_input);
  let (first, _) = checksum(first_input)?;
  let (queued, _) = checksum(queued_input)?;
  let (last, expected) = checksum(final_input)?;
  let program = after_cancelling(first, queued, last, cancelled);

  let clock = TestClock::default();
  let running = Runtime::from(clock.clone()).start(layer.provide(program), ())?;
  assert_eq!(
    began.recv_timeout(LIMIT),
    Ok((u64::from(first_input), Backend::Vulkan))
  );
  check_wait_for_sleepers(&resume, &observed, &clock)?;
  assert!(matches!(running.wait(), Exit::Success(Checksummed::Sum(sum)) if sum == expected));
  assert_eq!(
    began.try_iter().collect::<Vec<_>>(),
    [(u64::from(final_input), Backend::Vulkan)]
  );
  Ok(())
}

#[cfg(test)]
fn check_wait_for_sleepers(
  resume: &std::sync::mpsc::SyncSender<()>,
  observed: &std::sync::mpsc::Receiver<()>,
  clock: &TestClock,
) -> io::Result<()> {
  clock.wait_for_sleepers(1, LIMIT)?;
  let Ok(()) = clock.adjust(TICK);
  assert_eq!(observed.recv_timeout(LIMIT), Ok(()));
  resume.try_send(()).map_err(io::Error::other)?;
  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "constructing the layer only stages the test work. Startup and dispatch report errors when driven"
  )
)]
fn blocked_layer(
  announce: mpsc::SyncSender<(u64, Backend)>,
  blocked: mpsc::Receiver<()>,
  first_input: u32,
) -> console_core_effect::AsyncLayer<Compute, ComputeError> {
  let gate = Mutex::new(Some(blocked));
  Compute::scripted_layer(move || {
    let report = announce.clone();
    #[cfg_attr(
      dylint_lib = "explicit057_no_unbounded_wait",
      expect(
        explicit057_no_unbounded_wait,
        reason = "the test factory only takes the receiver once and releases the guard before waiting for it"
      )
    )]
    let wait = gate
      .lock()
      .map(|mut pending| pending.take())
      .map_err(|_| "compute gate lock poisoned");
    move |work: console_operating_system::program_runtime::compute::Workload, backend| {
      report
        .try_send((work.size, backend))
        .map_err(io::Error::other)?;

      match Equality::from(work.size == u64::from(first_input)) {
        Equality::Equal => {
          let receiver = wait.as_ref().map_err(|fault| io::Error::other(*fault))?;
          let resume = receiver
            .as_ref()
            .ok_or_else(|| io::Error::other("compute gate already taken"))?;

          resume.recv_timeout(LIMIT).map_err(io::Error::other)
        }
        Equality::Unequal => Ok(()),
      }
    }
  })
}

fn after_cancelling(
  first: Effect<Checksummed, ComputeError, Compute>,
  queued: Effect<Checksummed, ComputeError, Compute>,
  last: Effect<Checksummed, ComputeError, Compute>,
  cancelled: mpsc::SyncSender<()>,
) -> Effect<Checksummed, ComputeError, Compute> {
  Effect::with_scoped_driver(move |driver| {
    let start = first.clone().fork_scoped();
    let enqueue = queued.clone().fork_scoped();
    let check = last.clone();
    let report = cancelled.clone();
    Box::pin(async move {
      let active = match driver.run(start).await {
        Exit::Success(child) => child,
        Exit::Failure(cause) => return Exit::Failure(cause),
      };
      let waiting = match driver.run(enqueue).await {
        Exit::Success(child) => child,
        Exit::Failure(cause) => return Exit::Failure(cause),
      };

      match driver.run(Effect::sleep(TICK)).await {
        Exit::Failure(cause) => return Exit::Failure(cause),
        Exit::Success(()) => {}
      }

      let Ok(()) = waiting.interrupt();
      let Ok(()) = active.interrupt();

      for child in [waiting, active] {
        match driver.await_exit(child).await {
          Exit::Failure(cause) => return Exit::Failure(cause),
          Exit::Success(exit) => assert!(matches!(exit, Exit::Failure(Cause::Interrupt))),
        }
      }

      match report.try_send(()) {
        Err(fault) => Exit::Failure(Cause::Fail(ComputeError::from(io::Error::other(fault)))),
        Ok(()) => driver.run(check).await,
      }
    })
  })
}
