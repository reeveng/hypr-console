//! Collect a child’s output and status within a deadline and stream budgets.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_time::{Duration, DurationArithmetic};
use std::io;
use std::os::fd::OwnedFd;
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Output, Stdio};
use console_waiting::clock::Instant;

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
    ChildDescriptors {
      exit,
      stdout,
      stderr,
    },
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
  let (stdout, stderr) = streams;
  let descriptors = ChildDescriptors {
    exit: None,
    stdout,
    stderr,
  };
  collect_with_exit(child, descriptors, try_wait, budget, report)
}

struct ChildDescriptors {
  exit: Option<OwnedFd>,
  stdout: Option<ChildStdout>,
  stderr: Option<ChildStderr>,
}

fn collect_with_exit<P>(
  child: &mut P,
  descriptors: ChildDescriptors,
  try_wait: CheckExit<P>,
  budget: CaptureBudget,
  report: &mut impl OutputReport,
) -> io::Result<Output> {
  let Ok(started) = monotonic_now();
  let capture = Capture::open(descriptors.stdout, descriptors.stderr)?;
  let reading = Reading {
    child,
    exit: descriptors.exit,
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

  drained.map_err(io::Error::other)?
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
    self.drain_exited(status, passes)
  }

  fn drain_exited(&mut self, status: ExitStatus, passes: u32) -> io::Result<Drain> {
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
    let remaining = time_left(
      self.started,
      self.budget.time,
      "the command exceeded its deadline",
    )?;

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

#[derive(Default)]
struct ReadWait {
  stdout: Option<Duration>,
  stderr: Option<Duration>,
}

impl ReadWait {
  fn pair(ready: [PipeReady; 2]) -> Result<Self, Never> {
    let [stdout, stderr] = ready.map(|state| match state {
      PipeReady::Readable => Some(Duration::ZERO),
      PipeReady::Pending => None,
    });
    Ok(Self { stdout, stderr })
  }
}

impl Capture {
  fn open(stdout: Option<ChildStdout>, stderr: Option<ChildStderr>) -> io::Result<Self> {
    let printing = stdout
      .map(|pipe| LocalPipes::run(TimedReadPipe::new(OwnedFd::from(pipe))))
      .transpose()?;
    let complaints = stderr
      .map(|pipe| LocalPipes::run(TimedReadPipe::new(OwnedFd::from(pipe))))
      .transpose()?;
    Ok(Self {
      printing,
      complaints,
      stdout: Vec::new(),
      stderr: Vec::new(),
    })
  }

  fn available(&self, wait: Duration) -> io::Result<ReadWait> {
    match (&self.printing, &self.complaints) {
      (Some(output), Some(errors)) => {
        let ready = pipe_observation(LocalPipes::run(output.ready_with(errors, wait)))?;
        Ok(ready.map_or_else(ReadWait::default, |pair| {
          let Ok(waits) = ReadWait::pair(pair);
          waits
        }))
      }
      (stdout, stderr) => Ok(ReadWait {
        stdout: stdout.as_ref().map(|_| wait),
        stderr: stderr.as_ref().map(|_| wait),
      }),
    }
  }

  fn drain(
    &mut self,
    report: &mut impl OutputReport,
    wait: Duration,
    budget: CaptureBudget,
  ) -> io::Result<Progress> {
    let available = self.available(wait)?;
    let mut buffer = [0u8; 8192];
    let stdout = self.read_stdout(available.stdout, &mut buffer, budget.stdout_bytes, report)?;
    let stderr = self.read_stderr(available.stderr, &mut buffer, budget.stderr_bytes)?;

    Ok(match (stdout, stderr) {
      (Progress::Pending, Progress::Pending) => Progress::Pending,
      (Progress::Read, _) | (_, Progress::Read) => Progress::Read,
    })
  }

  fn read_stdout(
    &mut self,
    wait: Option<Duration>,
    buffer: &mut [u8],
    limit: u64,
    report: &mut impl OutputReport,
  ) -> io::Result<Progress> {
    let pending = read_pipe(&mut self.printing, buffer, wait)?;

    match pending {
      Some(bytes) => {
        Self::append(&mut self.stdout, bytes, limit, "stdout")?;
        report.wrote(bytes)?;
        Ok(Progress::Read)
      }
      None => Ok(Progress::Pending),
    }
  }

  fn read_stderr(
    &mut self,
    wait: Option<Duration>,
    buffer: &mut [u8],
    limit: u64,
  ) -> io::Result<Progress> {
    let pending = read_pipe(&mut self.complaints, buffer, wait)?;

    match pending {
      Some(bytes) => {
        Self::append(&mut self.stderr, bytes, limit, "stderr")?;
        Ok(Progress::Read)
      }
      None => Ok(Progress::Pending),
    }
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

fn pipe_observation<T>(result: io::Result<T>) -> io::Result<Option<T>> {
  match result {
    Ok(value) => Ok(Some(value)),
    Err(fault) => {
      let Ok(outcome) = pipe_fault(&fault);

      match outcome {
        PipeFault::NotReady => Ok(None),
        PipeFault::Failed => Err(fault),
      }
    }
  }
}

fn read_pipe<'a>(
  pipe: &mut Option<TimedReadPipe>,
  buffer: &'a mut [u8],
  wait: Option<Duration>,
) -> io::Result<Option<&'a [u8]>> {
  let (source, duration) = match pipe.as_ref().zip(wait) {
    Some(ready) => ready,
    None => return Ok(None),
  };
  let read = pipe_observation(LocalPipes::run(source.read_some(buffer, duration)))?;
  received_bytes(pipe, buffer, read)
}

fn received_bytes<'a>(
  pipe: &mut Option<TimedReadPipe>,
  buffer: &'a [u8],
  read: Option<u32>,
) -> io::Result<Option<&'a [u8]>> {
  match read {
    None => Ok(None),
    Some(0) => {
      *pipe = None;

      Ok(None)
    }
    Some(count) => {
      let Ok(length) = console_core_number_conversion::index(count);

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
    Ok(match observe_child(pending, exit.as_ref(), started, time) {
      Ok(Some(status)) => Step::Halt(Ok(status)),
      Ok(None) => Step::Again(pending),
      Err(fault) => Step::Halt(Err(fault)),
    })
  });

  waited.map_err(io::Error::other)?
}

fn observe_child(
  child: &mut Child,
  exit: Option<&OwnedFd>,
  started: Instant,
  time: Duration,
) -> io::Result<Option<ExitStatus>> {
  let observed = crate::exit_observation(child.try_wait())?;

  match observed {
    Some(status) => Ok(Some(status)),
    None => {
      let remaining = time_left(started, time, "the child exceeded its deadline")?;
      wait_for_exit(exit, remaining)?;
      Ok(None)
    }
  }
}

fn time_left(started: Instant, time: Duration, message: &'static str) -> io::Result<Duration> {
  let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);

  match time.within_limits_subtract(elapsed) {
    Duration::ZERO => Err(io::Error::new(io::ErrorKind::TimedOut, message)),
    remaining => Ok(remaining),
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
    Err(fault) => return check_after_failed_kill(child, fault),
  }

  Ok(())
}

fn check_after_failed_kill(child: &mut Child, fault: io::Error) -> Result<(), Never> {
  match child.try_wait() {
    Ok(Some(_ended)) => return Ok(()),
    Ok(None) => console_core_logging::warn!("could not stop child {}: {fault}", child.id()),
    Err(check) => console_core_logging::warn!(
      "could not stop child {}: {fault}; checking: {check}",
      child.id()
    ),
  }

  Ok(())
}
