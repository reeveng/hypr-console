//! Collect a child’s output and status within a deadline and stream budgets.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_time::{Duration, DurationArithmetic};
use std::io;
use std::os::fd::OwnedFd;
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Output, Stdio};
use std::time::Instant;

use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_waiting::clock::SystemMonotonicClock;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use crate::Effect;
use crate::pipe::{LocalPipes, PipeReady, TimedReadPipe};

pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const KILLED_CHILD_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
pub struct CaptureBudget {
  pub time: Duration,
  pub stdout_bytes: u64,
  pub stderr_bytes: u64,
}

pub const COMMAND_BUDGET: CaptureBudget = CaptureBudget {
  time: COMMAND_TIMEOUT,
  stdout_bytes: 128 * 1024 * 1024,
  stderr_bytes: 16 * 1024 * 1024,
};
const PIPE_POLL: Duration = Duration::from_millis(50);
const EXIT_POLL: Duration = Duration::from_millis(10);
const REMAINING_PASSES: u32 = 1024;

#[doc = "Launch a configured command. The caller takes responsibility for reaping the child."]
#[must_use = "this effect does nothing until it is run"]
pub fn start_command() -> impl Effect<Child, io::Error, Command> {
  Command::spawn
}

#[doc = "Capture both streams within one deadline. Callers configure standard input."]
#[must_use = "this effect does nothing until it is run"]
pub fn capture_command(budget: CaptureBudget) -> impl Effect<Output, io::Error, Command> {
  capture_with_stderr(budget, Stdio::piped())
}

#[doc = "Capture standard output within a deadline and discard standard error."]
#[must_use = "this effect does nothing until it is run"]
pub fn capture_stdout(budget: CaptureBudget) -> impl Effect<Output, io::Error, Command> {
  capture_with_stderr(budget, Stdio::null())
}

#[must_use = "this effect does nothing until it is run"]
fn capture_with_stderr(
  budget: CaptureBudget,
  stderr: Stdio,
) -> impl Effect<Output, io::Error, Command> {
  move |command: &mut Command| {
    let child = start_command().run(command.stdout(Stdio::piped()).stderr(stderr))?;

    collect_child(child, budget, &mut IgnoreOutput)
  }
}

#[doc = "Wait for a command whose standard streams are inherited or supplied by the caller."]
#[must_use = "this effect does nothing until it is run"]
pub fn command_status(
  time: Duration,
) -> impl Effect<std::process::ExitStatus, io::Error, Command> {
  move |command: &mut Command| {
    let mut child = start_command().run(command)?;
    drop(child.stdin.take());

    match wait_child(&mut child, time) {
      Ok(status) => Ok(status),
      Err(fault) => {
        let Ok(()) = kill_and_reap(&mut child);

        Err(fault)
      }
    }
  }
}

pub trait OutputReport {
  fn wrote(&mut self, bytes: &[u8]) -> io::Result<()>;
}

pub struct IgnoreOutput;

impl OutputReport for IgnoreOutput {
  fn wrote(&mut self, _bytes: &[u8]) -> io::Result<()> {
    Ok(())
  }
}

pub fn collect_child(
  mut child: Child,
  budget: CaptureBudget,
  report: &mut impl OutputReport,
) -> io::Result<Output> {
  drop(child.stdin.take());
  let stdout = child.stdout.take();
  let stderr = child.stderr.take();

  let Ok(exit) = exit_descriptor(&child);

  match collect_with_exit(
    &mut child,
    exit,
    (stdout, stderr),
    Child::try_wait,
    budget,
    report,
  ) {
    Ok(output) => Ok(output),
    Err(fault) => {
      let Ok(()) = kill_and_reap(&mut child);

      Err(fault)
    }
  }
}

struct Capture {
  printing: Option<TimedReadPipe>,
  complaints: Option<TimedReadPipe>,
  stdout: Vec<u8>,
  stderr: Vec<u8>,
}

type CheckExit<P> = fn(&mut P) -> io::Result<Option<std::process::ExitStatus>>;

struct Reading<'p, P, Report> {
  child: &'p mut P,
  exit: Option<OwnedFd>,
  capture: Capture,
  report: &'p mut Report,
  phase: ChildPhase,
  started: Instant,
  budget: CaptureBudget,
}

enum ChildPhase {
  Running,
  Exited {
    status: std::process::ExitStatus,
    passes: u32,
  },
}

pub fn collect<P>(
  child: &mut P,
  streams: (Option<ChildStdout>, Option<ChildStderr>),
  try_wait: CheckExit<P>,
  budget: CaptureBudget,
  report: &mut impl OutputReport,
) -> io::Result<Output> {
  collect_with_exit(child, None, streams, try_wait, budget, report)
}

fn collect_with_exit<P>(
  child: &mut P,
  exit: Option<OwnedFd>,
  (printing, complaints): (Option<ChildStdout>, Option<ChildStderr>),
  try_wait: CheckExit<P>,
  budget: CaptureBudget,
  report: &mut impl OutputReport,
) -> io::Result<Output> {
  let Ok(started) = monotonic_now();
  let output = printing
    .map(|pipe| LocalPipes::run(TimedReadPipe::new(OwnedFd::from(pipe))))
    .transpose()?;
  let errors = complaints
    .map(|pipe| LocalPipes::run(TimedReadPipe::new(OwnedFd::from(pipe))))
    .transpose()?;
  let capture = Capture {
    printing: output,
    complaints: errors,
    stdout: Vec::new(),
    stderr: Vec::new(),
  };
  let reading = Reading {
    child,
    exit,
    capture,
    report,
    phase: ChildPhase::Running,
    started,
    budget,
  };
  let drained = iterate(reading, |mut current| {
    Ok(match current.pass(try_wait) {
      Ok(Drain::More) => Step::Again(current),
      Ok(Drain::Finished(status)) => Step::Halt(Ok(Output {
        status,
        stdout: current.capture.stdout,
        stderr: current.capture.stderr,
      })),
      Err(fault) => Step::Halt(Err(fault)),
    })
  });

  match drained {
    Ok(captured) => captured,
    Err(fault) => Err(io::Error::other(fault)),
  }
}

enum Drain {
  More,
  Finished(std::process::ExitStatus),
}

impl<P, Report: OutputReport> Reading<'_, P, Report> {
  fn pass(&mut self, try_wait: CheckExit<P>) -> io::Result<Drain> {
    let (status, passes) = match self.phase {
      ChildPhase::Running => {
        let exited = crate::exit_observation(try_wait(self.child))?;

        match exited {
          Some(status) => (status, REMAINING_PASSES),
          None => return self.read_while_running(),
        }
      }
      ChildPhase::Exited { status, passes } => (status, passes),
    };
    self.phase = ChildPhase::Exited {
      status,
      passes: passes.within_limits_subtract(1),
    };
    let progress = self
      .capture
      .drain(self.report, Duration::ZERO, self.budget)?;

    match (progress, passes) {
      (Progress::Pending, _) => Ok(Drain::Finished(status)),
      (Progress::Read, 0) => Err(io::Error::other(
        "the child exited with too much queued output to drain",
      )),
      (Progress::Read, _) => Ok(Drain::More),
    }
  }

  fn read_while_running(&mut self) -> io::Result<Drain> {
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(self.started);
    let remaining = self.budget.time.within_limits_subtract(elapsed);

    match remaining {
      Duration::ZERO => {
        return Err(io::Error::new(
          io::ErrorKind::TimedOut,
          "the command exceeded its deadline",
        ));
      }
      _remaining => {}
    }

    match (&self.capture.printing, &self.capture.complaints) {
      (None, None) => {
        wait_for_exit(self.exit.as_ref(), remaining)?;
      }
      (Some(_), _) | (None, Some(_)) => {
        let _progress = self
          .capture
          .drain(self.report, remaining.min(PIPE_POLL), self.budget)?;
      }
    }

    Ok(Drain::More)
  }
}

enum Progress {
  Pending,
  Read,
}

struct ReadWait {
  stdout: Option<Duration>,
  stderr: Option<Duration>,
}

impl Capture {
  fn available(&self, wait: Duration) -> io::Result<ReadWait> {
    let ready = match (&self.printing, &self.complaints) {
      (Some(output), Some(errors)) => LocalPipes::run(output.ready_with(errors, wait)),
      (Some(_), None) => {
        return Ok(ReadWait {
          stdout: Some(wait),
          stderr: None,
        });
      }
      (None, Some(_)) => {
        return Ok(ReadWait {
          stdout: None,
          stderr: Some(wait),
        });
      }
      (None, None) => {
        return Ok(ReadWait {
          stdout: None,
          stderr: None,
        });
      }
    };
    let [stdout, stderr] = match ready {
      Ok(readable) => readable,
      Err(fault) => match pipe_fault(&fault) {
        Ok(PipeFault::NotReady) => {
          return Ok(ReadWait {
            stdout: None,
            stderr: None,
          });
        }
        Ok(PipeFault::Failed) => return Err(fault),
      },
    };
    let ready_now = |readable| match readable {
      PipeReady::Readable => Some(Duration::ZERO),
      PipeReady::Pending => None,
    };

    Ok(ReadWait {
      stdout: ready_now(stdout),
      stderr: ready_now(stderr),
    })
  }

  fn drain(
    &mut self,
    report: &mut impl OutputReport,
    wait: Duration,
    budget: CaptureBudget,
  ) -> io::Result<Progress> {
    let available = self.available(wait)?;
    let mut buffer = [0u8; 8192];
    let mut progress = Progress::Pending;

    match available.stdout {
      Some(ready) => {
        let pending = read_pipe(&mut self.printing, &mut buffer, ready)?;

        match pending {
          Some(bytes) => {
            Self::append(&mut self.stdout, bytes, budget.stdout_bytes, "stdout")?;
            report.wrote(bytes)?;
            progress = Progress::Read;
          }
          None => {}
        }
      }
      None => {}
    }

    match available.stderr {
      Some(ready) => {
        let pending = read_pipe(&mut self.complaints, &mut buffer, ready)?;

        match pending {
          Some(bytes) => {
            Self::append(&mut self.stderr, bytes, budget.stderr_bytes, "stderr")?;
            progress = Progress::Read;
          }
          None => {}
        }
      }
      None => {}
    }

    Ok(progress)
  }

  fn append(
    output: &mut Vec<u8>,
    bytes: &[u8],
    limit: u64,
    stream: &'static str,
  ) -> io::Result<()> {
    let Ok(stored) = console_core_number_conversion::fixed_index(output.len());
    let Ok(incoming) = console_core_number_conversion::fixed_index(bytes.len());

    match stored.within_limits_add(incoming).cmp(&limit) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
        output.extend_from_slice(bytes);

        Ok(())
      }
      std::cmp::Ordering::Greater => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the program exceeded the {limit}-byte limit for {stream}"),
      )),
    }
  }
}

enum PipeFault {
  NotReady,
  Failed,
}

impl From<bool> for PipeFault {
  fn from(retryable: bool) -> Self {
    match retryable {
      true => Self::NotReady,
      false => Self::Failed,
    }
  }
}

fn pipe_fault(fault: &io::Error) -> Result<PipeFault, Never> {
  Ok(PipeFault::from(matches!(
    fault.kind(),
    io::ErrorKind::TimedOut | io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
  )))
}

fn read_pipe<'a>(
  pipe: &mut Option<TimedReadPipe>,
  buffer: &'a mut [u8],
  wait: Duration,
) -> io::Result<Option<&'a [u8]>> {
  let source = match pipe.as_ref() {
    Some(ready) => ready,
    None => return Ok(None),
  };
  let read = match LocalPipes::run(source.read_some(buffer, wait)) {
    Ok(length) => length,
    Err(fault) => {
      let Ok(outcome) = pipe_fault(&fault);

      return match outcome {
        PipeFault::NotReady => Ok(None),
        PipeFault::Failed => Err(fault),
      };
    }
  };

  match read {
    0 => {
      *pipe = None;

      Ok(None)
    }
    _ => {
      let Ok(length) = console_core_number_conversion::index(read);

      buffer
        .get(..length)
        .map(Some)
        .ok_or_else(|| io::Error::other("invalid pipe read length"))
    }
  }
}

pub fn wait_child(child: &mut Child, time: Duration) -> io::Result<ExitStatus> {
  let Ok(started) = monotonic_now();
  let Ok(exit) = exit_descriptor(child);
  let waited = iterate(child, |pending| {
    match crate::exit_observation(pending.try_wait()) {
      Ok(Some(status)) => return Ok(Step::Halt(Ok(status))),
      Err(fault) => return Ok(Step::Halt(Err(fault))),
      Ok(None) => {}
    }

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
    let remaining = time.within_limits_subtract(elapsed);

    match remaining {
      Duration::ZERO => Ok(Step::Halt(Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "the child exceeded its deadline",
      )))),
      _remaining => Ok(match wait_for_exit(exit.as_ref(), remaining) {
        Ok(()) => Step::Again(pending),
        Err(fault) => Step::Halt(Err(fault)),
      }),
    }
  });

  match waited {
    Ok(status) => status,
    Err(fault) => Err(io::Error::other(fault)),
  }
}

pub(crate) fn monotonic_now() -> Result<Instant, Never> {
  SystemMonotonicClock::observe()
}

#[doc = "Wait on the child after pipe EOF so a pending exit need not cost a polling interval."]
fn exit_descriptor(child: &Child) -> Result<Option<OwnedFd>, Never> {
  cfg_select! {
    target_os = "linux" => {
      use rustix::process::{Pid, PidfdFlags, pidfd_open};
      let process = match i32::try_from(child.id()) {
        Ok(raw) => Pid::from_raw(raw),
        Err(_outside_pid_range) => None,
      };
      Ok(process.and_then(|pid| match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(descriptor) => Some(descriptor),
        Err(fault) => {
          console_core_logging::debug!("waiting for a child without a pidfd: {fault}");
          None
        }
      }))
    }
    _ => {
      let _ = child;
      Ok(None)
    }
  }
}

fn wait_for_exit(exit: Option<&OwnedFd>, remaining: Duration) -> io::Result<()> {
  let (mut descriptor, time) = match exit {
    Some(fd) => (Some(PollFd::new(fd, PollFlags::IN)), remaining),
    None => (None, remaining.min(EXIT_POLL)),
  };
  let timeout = Timespec::try_from(time).map_err(io::Error::other)?;

  match poll(descriptor.as_mut_slice(), Some(&timeout)) {
    Ok(_) | Err(Errno::INTR) => Ok(()),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

pub fn kill_and_reap(child: &mut Child) -> Result<(), Never> {
  match child.kill() {
    Ok(()) => match wait_child(child, KILLED_CHILD_TIMEOUT) {
      Ok(_status) => {}
      Err(fault) => console_core_logging::warn!("could not reap child {}: {fault}", child.id()),
    },
    Err(fault) => match child.try_wait() {
      Ok(Some(_ended)) => return Ok(()),
      Ok(None) => console_core_logging::warn!("could not stop child {}: {fault}", child.id()),
      Err(check) => console_core_logging::warn!(
        "could not stop child {}: {fault}; checking: {check}",
        child.id()
      ),
    },
  }

  Ok(())
}
