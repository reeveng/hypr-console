//! A renderer reads stdout while draining stderr from the same child.
//! The idle limit bounds pipe backpressure without capping active renders.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_core_time::ElapsedTime;
use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;
use console_operating_system_waiting::clock::Instant;

use console_core_iteration::{Step, iterate};
use console_core_number_conversion::index;
use console_operating_system_processes::pipe::{
  LocalPipes, PipeReady, PipeService, TimedPipe, TimedReadPipe,
};
use console_core_time::{MonotonicClock, monotonic_time};
use console_operating_system::program_lifetime::BoundToParent;
use console_operating_system::{Effect, run_shared};
use console_operating_system_waiting::clock::SystemMonotonicClock;

const WAIT: Duration = Duration::from_secs(30);
const DIAGNOSTIC_BYTES: u32 = 16_384;

pub(crate) struct Output {
  stdout: Option<TimedReadPipe>,
  stderr: Option<TimedReadPipe>,
  diagnostics: Vec<u8>,
}

pub(crate) trait RenderPipes {
  type Pipes: PipeService;
  type Clock: MonotonicClock<Instant = Instant>;

  fn pipes(&mut self) -> &mut Self::Pipes;

  fn clock(&self) -> &Self::Clock;
}

pub(crate) struct LocalRenderPipes(LocalPipes);

impl LocalRenderPipes {
  pub(crate) fn run<Value, Error>(
    effect: impl Effect<Value, Error, Self>,
  ) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub(crate) fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self(LocalPipes))
  }
}

impl RenderPipes for LocalRenderPipes {
  type Pipes = LocalPipes;
  type Clock = SystemMonotonicClock;

  fn pipes(&mut self) -> &mut Self::Pipes {
    &mut self.0
  }

  fn clock(&self) -> &Self::Clock {
    &SystemMonotonicClock
  }
}

impl Output {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn take<Dependency: PipeService>(
    child: &mut BoundToParent,
  ) -> impl Effect<Self, crate::Unpainted, Dependency> {
    move |pipes: &mut Dependency| Self::take_pipes(child, pipes)
  }

  fn take_pipes(
    child: &mut BoundToParent,
    pipes: &mut impl PipeService,
  ) -> Result<Self, crate::Unpainted> {
    let Ok(stdout) = child.take_stdout();
    let Ok(stderr) = child.take_stderr();
    let out = stdout.ok_or(crate::Unpainted::NoPipeOut)?;
    let errors = stderr.ok_or(crate::Unpainted::NoPipeOut)?;
    let stdout_pipe = TimedReadPipe::new(OwnedFd::from(out))
      .run(pipes)
      .map_err(crate::Unpainted::Stopped)?;
    let stderr_pipe = TimedReadPipe::new(OwnedFd::from(errors))
      .run(pipes)
      .map_err(crate::Unpainted::Stopped)?;

    Ok(Self {
      stdout: Some(stdout_pipe),
      stderr: Some(stderr_pipe),
      diagnostics: Vec::new(),
    })
  }

  pub(crate) fn details(&self) -> Result<String, console_core_never::Never> {
    crate::diagnostic(&self.diagnostics)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn read<'buffer, Dependency: RenderPipes>(
    &'buffer mut self,
    target: &'buffer mut [u8],
  ) -> impl Effect<u32, io::Error, Dependency> + 'buffer {
    move |services: &mut Dependency| self.read_output(target, services)
  }

  fn read_output(
    &mut self,
    target: &mut [u8],
    services: &mut impl RenderPipes,
  ) -> io::Result<u32> {
    let Ok(began) = run_shared(monotonic_time(), services.clock());
    let reading = iterate((self, target, services, began), read_step);

    match reading {
      Ok(read) => read,
      Err(endless) => Err(io::Error::other(endless)),
    }
  }

  fn next(
    &mut self,
    target: &mut [u8],
    wait: Duration,
    pipes: &mut impl PipeService,
  ) -> io::Result<Option<u32>> {
    let ready = both_ready(self, wait, pipes)?;

    match ready {
      Ready::Finished => Ok(Some(0)),
      Ready::Waiting { stdout, stderr } => read_ready(
        self,
        target,
        pipes,
        Poll {
          stdout,
          stderr,
          wait,
        },
      ),
    }
  }

  fn drain(&mut self, wait: Duration, pipes: &mut impl PipeService) -> io::Result<()> {
    let mut buffer = [0; 4096];
    let count = read_from(&mut self.stderr, &mut buffer, wait, pipes)?;
    let Ok(limit) = index(DIAGNOSTIC_BYTES);
    let Ok(length) = index(count);

    match buffer.get(..length.min(limit.within_limits_subtract(self.diagnostics.len()))) {
      Some(bytes) => self.diagnostics.extend_from_slice(bytes),
      None => {}
    }

    Ok(())
  }
}

fn read_from(
  pipe: &mut Option<TimedReadPipe>,
  target: &mut [u8],
  wait: Duration,
  pipes: &mut impl PipeService,
) -> io::Result<u32> {
  let outlet = pipe
    .as_ref()
    .ok_or(io::Error::from(ErrorKind::BrokenPipe))?;
  let count = outlet.read_some(target, wait).run(pipes)?;

  match count {
    0 => *pipe = None,
    _ => {}
  }

  Ok(count)
}

pub(crate) enum FrameRead {
  Whole,
  Eof,
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn read_frame<'buffer, Dependency: RenderPipes>(
  output: &'buffer mut Output,
  frame: &'buffer mut [u8],
) -> impl Effect<FrameRead, io::Error, Dependency> + 'buffer {
  move |services: &mut Dependency| read_pixels(output, frame, services)
}

fn read_pixels(
  output: &mut Output,
  frame: &mut [u8],
  services: &mut impl RenderPipes,
) -> io::Result<FrameRead> {
  let state = iterate((output, frame, services), pixel_step);

  match state {
    Ok(read) => read,
    Err(endless) => Err(io::Error::other(endless)),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn write_frame<'buffer, Dependency: PipeService>(
  input: &'buffer TimedPipe,
  frame: &'buffer [u8],
) -> impl Effect<(), io::Error, Dependency> + 'buffer {
  move |pipes: &mut Dependency| write_pixels(input, frame, pipes)
}

fn write_pixels(input: &TimedPipe, frame: &[u8], pipes: &mut impl PipeService) -> io::Result<()> {
  let written = iterate((input, frame, pipes), write_step);

  match written {
    Ok(done) => done,
    Err(endless) => Err(io::Error::other(endless)),
  }
}

fn read_step<'a, S: RenderPipes>(
  state: (&'a mut Output, &'a mut [u8], &'a mut S, Instant),
) -> Result<
  Step<(&'a mut Output, &'a mut [u8], &'a mut S, Instant), io::Result<u32>>,
  console_core_never::Never,
> {
  let (output, bytes, services, began) = state;
  let Ok(now) = run_shared(monotonic_time(), services.clock());
  let remaining = WAIT.within_limits_subtract(now.time_since_or_zero(began));

  match remaining {
    Duration::ZERO => Ok(Step::Halt(Err(io::Error::from(ErrorKind::TimedOut)))),
    time => read_arrived(output, bytes, services, began, time),
  }
}

fn read_arrived<'a, S: RenderPipes>(
  output: &'a mut Output,
  bytes: &'a mut [u8],
  services: &'a mut S,
  began: Instant,
  time: Duration,
) -> Result<
  Step<(&'a mut Output, &'a mut [u8], &'a mut S, Instant), io::Result<u32>>,
  console_core_never::Never,
> {
  Ok(match output.next(bytes, time, services.pipes()) {
    Ok(Some(count)) => Step::Halt(Ok(count)),
    Ok(None) => Step::Again((output, bytes, services, began)),
    Err(fault) => read_interrupted(output, bytes, services, began, fault)?,
  })
}

fn read_interrupted<'a, S: RenderPipes>(
  output: &'a mut Output,
  bytes: &'a mut [u8],
  services: &'a mut S,
  began: Instant,
  fault: io::Error,
) -> Result<
  Step<(&'a mut Output, &'a mut [u8], &'a mut S, Instant), io::Result<u32>>,
  console_core_never::Never,
> {
  Ok(match fault.kind().cmp(&ErrorKind::Interrupted) {
    std::cmp::Ordering::Equal => Step::Again((output, bytes, services, began)),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Step::Halt(Err(fault)),
  })
}

enum Ready {
  Finished,
  Waiting {
    stdout: PipeReady,
    stderr: PipeReady,
  },
}

struct Poll {
  stdout: PipeReady,
  stderr: PipeReady,
  wait: Duration,
}

fn both_ready(
  output: &Output,
  wait: Duration,
  pipes: &mut impl PipeService,
) -> io::Result<Ready> {
  match (&output.stdout, &output.stderr) {
    (Some(stdout), Some(stderr)) => {
      let [stdout_ready, stderr_ready] = stdout.ready_with(stderr, wait).run(pipes)?;

      Ok(Ready::Waiting {
        stdout: stdout_ready,
        stderr: stderr_ready,
      })
    }
    (Some(_), None) => Ok(Ready::Waiting {
      stdout: PipeReady::Readable,
      stderr: PipeReady::Pending,
    }),
    (None, Some(_)) => Ok(Ready::Waiting {
      stdout: PipeReady::Pending,
      stderr: PipeReady::Readable,
    }),
    (None, None) => Ok(Ready::Finished),
  }
}

fn read_ready(
  output: &mut Output,
  target: &mut [u8],
  pipes: &mut impl PipeService,
  poll: Poll,
) -> io::Result<Option<u32>> {
  note_stderr(output, poll.stderr, poll.wait, pipes)?;

  take_stdout(output, poll.stdout, target, poll.wait, pipes)
}

fn note_stderr(
  output: &mut Output,
  stderr: PipeReady,
  wait: Duration,
  pipes: &mut impl PipeService,
) -> io::Result<()> {
  match stderr {
    PipeReady::Readable => output.drain(wait, pipes),
    PipeReady::Pending => Ok(()),
  }
}

fn take_stdout(
  output: &mut Output,
  stdout: PipeReady,
  target: &mut [u8],
  wait: Duration,
  pipes: &mut impl PipeService,
) -> io::Result<Option<u32>> {
  match stdout {
    PipeReady::Readable => counted(output, target, wait, pipes),
    PipeReady::Pending => Ok(None),
  }
}

fn counted(
  output: &mut Output,
  target: &mut [u8],
  wait: Duration,
  pipes: &mut impl PipeService,
) -> io::Result<Option<u32>> {
  let count = read_from(&mut output.stdout, target, wait, pipes)?;

  Ok((count != 0).then_some(count))
}

fn pixel_step<'a, S: RenderPipes>(
  state: (&'a mut Output, &'a mut [u8], &'a mut S),
) -> Result<
  Step<(&'a mut Output, &'a mut [u8], &'a mut S), io::Result<FrameRead>>,
  console_core_never::Never,
> {
  let (out, remaining, services) = state;
  let count = match out.read(remaining).run(services) {
    Ok(0) => return Ok(Step::Halt(Ok(FrameRead::Eof))),
    Ok(count) => count,
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  };

  advance_pixels(out, remaining, services, count)
}

fn advance_pixels<'a, S: RenderPipes>(
  out: &'a mut Output,
  remaining: &'a mut [u8],
  services: &'a mut S,
  count: u32,
) -> Result<
  Step<(&'a mut Output, &'a mut [u8], &'a mut S), io::Result<FrameRead>>,
  console_core_never::Never,
> {
  let Ok(written) = index(count);
  Ok(match remaining.get_mut(written..) {
    Some([]) => Step::Halt(Ok(FrameRead::Whole)),
    Some(next) => Step::Again((out, next, services)),
    None => Step::Halt(Err(io::Error::from(ErrorKind::InvalidData))),
  })
}

fn write_step<'a, S: PipeService>(
  state: (&'a TimedPipe, &'a [u8], &'a mut S),
) -> Result<Step<(&'a TimedPipe, &'a [u8], &'a mut S), io::Result<()>>, console_core_never::Never>
{
  let (input, remaining, pipes) = state;
  let count = match input.write_some(remaining, WAIT).run(pipes) {
    Ok(0) => return Ok(Step::Halt(Err(io::Error::from(ErrorKind::WriteZero)))),
    Ok(count) => count,
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  };

  advance_write(input, remaining, pipes, count)
}

fn advance_write<'a, S: PipeService>(
  input: &'a TimedPipe,
  remaining: &'a [u8],
  pipes: &'a mut S,
  count: u32,
) -> Result<Step<(&'a TimedPipe, &'a [u8], &'a mut S), io::Result<()>>, console_core_never::Never>
{
  let Ok(sent) = index(count);
  Ok(match remaining.get(sent..) {
    Some([]) => Step::Halt(Ok(())),
    Some(rest) => Step::Again((input, rest, pipes)),
    None => Step::Halt(Err(io::Error::from(ErrorKind::InvalidData))),
  })
}

#[cfg(test)]
mod tests {
  use std::process::Stdio;

  use console_device_external_programs::{ExternalCommand as _, Program};
  use console_operating_system::program_lifetime::alongside;

  use super::*;

  #[test]
  fn a_child_can_fill_its_diagnostic_pipe_before_sending_the_frame()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(mut command) = Program::Sh.command();
    command
      .args(["-c", "head -c 131072 /dev/zero >&2; printf RGB"])
      .stdout(Stdio::piped())
      .stderr(Stdio::piped());
    let mut child = console_operating_system::Effect::run(alongside(), &mut command)?;
    let mut output = LocalPipes::run(Output::take(&mut child))?;
    let mut frame = [0; 3];

    let complete = LocalRenderPipes::run(read_frame(&mut output, &mut frame))?;
    assert!(matches!(complete, FrameRead::Whole));
    assert_eq!(&frame, b"RGB");

    let ended = LocalRenderPipes::run(read_frame(&mut output, &mut frame))?;
    assert!(matches!(ended, FrameRead::Eof));
    assert_eq!(
      u32::try_from(output.diagnostics.len()),
      Ok(DIAGNOSTIC_BYTES)
    );
    let status = console_operating_system_waiting::clock::LiveClock::run(child.wait())?;
    assert!(status.success());

    Ok(())
  }
}
