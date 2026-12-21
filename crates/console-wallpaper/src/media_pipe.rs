//! A renderer reads stdout while draining stderr from the same child.
//! The idle limit bounds pipe backpressure without capping active renders.

use console_core_time::Duration;
use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;
use std::time::Instant;

use console_core_iteration::{Step, iterate};
use console_core_number_conversion::index;
use console_core_processes::pipe::{
  LocalPipes, PipeReady, PipeService, TimedPipe, TimedReadPipe,
};
use console_core_time::{MonotonicClock, monotonic_time};
use console_operating_system_linux::{Effect, run_shared};
use console_operating_system_process_supervision_local::BoundToParent;
use console_waiting::clock::SystemMonotonicClock;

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
    effect.run(&mut Self(LocalPipes))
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
    let reading = iterate((self, target, services), |(output, bytes, services_2)| {
      let Ok(now) = run_shared(monotonic_time(), services_2.clock());
      let remaining = WAIT.saturating_sub(now.saturating_duration_since(began));

      Ok(match remaining {
        Duration::ZERO => Step::Halt(Err(io::Error::from(ErrorKind::TimedOut))),
        time => match output.next(bytes, time, services_2.pipes()) {
          Ok(Some(count)) => Step::Halt(Ok(count)),
          Ok(None) => Step::Again((output, bytes, services_2)),
          Err(fault) => match fault.kind().cmp(&ErrorKind::Interrupted) {
            std::cmp::Ordering::Equal => Step::Again((output, bytes, services_2)),
            std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Step::Halt(Err(fault)),
          },
        },
      })
    });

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
    let [stdout_ready, stderr_ready] = match (&self.stdout, &self.stderr) {
      (Some(stdout), Some(stderr)) => stdout.ready_with(stderr, wait).run(pipes)?,
      (Some(_), None) => [PipeReady::Readable, PipeReady::Pending],
      (None, Some(_)) => [PipeReady::Pending, PipeReady::Readable],
      (None, None) => return Ok(Some(0)),
    };

    match stderr_ready {
      PipeReady::Readable => self.drain(wait, pipes)?,
      PipeReady::Pending => {}
    }

    match stdout_ready {
      PipeReady::Readable => {
        let count = read_from(&mut self.stdout, target, wait, pipes)?;
        Ok((count != 0).then_some(count))
      }
      PipeReady::Pending => Ok(None),
    }
  }

  fn drain(&mut self, wait: Duration, pipes: &mut impl PipeService) -> io::Result<()> {
    let mut buffer = [0; 4096];
    let count = read_from(&mut self.stderr, &mut buffer, wait, pipes)?;
    let Ok(limit) = index(DIAGNOSTIC_BYTES);
    let Ok(length) = index(count);

    match buffer.get(..length.min(limit.saturating_sub(self.diagnostics.len()))) {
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
  let state = iterate((output, frame, services), |(out, remaining, services_2)| {
    let count = match out.read(remaining).run(services_2) {
      Ok(0) => return Ok(Step::Halt(Ok(FrameRead::Eof))),
      Ok(count) => count,
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    };
    let Ok(written) = index(count);

    Ok(match remaining.get_mut(written..) {
      Some([]) => Step::Halt(Ok(FrameRead::Whole)),
      Some(next) => Step::Again((out, next, services_2)),
      None => Step::Halt(Err(io::Error::from(ErrorKind::InvalidData))),
    })
  });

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
  let written = iterate((frame, pipes), |(remaining, pipes_2)| {
    let count = match input.write_some(remaining, WAIT).run(pipes_2) {
      Ok(0) => return Ok(Step::Halt(Err(io::Error::from(ErrorKind::WriteZero)))),
      Ok(count) => count,
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    };
    let Ok(sent) = index(count);

    Ok(match remaining.get(sent..) {
      Some([]) => Step::Halt(Ok(())),
      Some(rest) => Step::Again((rest, pipes_2)),
      None => Step::Halt(Err(io::Error::from(ErrorKind::InvalidData))),
    })
  });

  match written {
    Ok(done) => done,
    Err(endless) => Err(io::Error::other(endless)),
  }
}

#[cfg(test)]
mod tests {
  use std::process::Stdio;

  use console_core_external_programs::Program;
  use console_operating_system_process_supervision_local::alongside;

  use super::*;

  #[test]
  fn a_child_can_fill_its_diagnostic_pipe_before_sending_the_frame()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(mut command) = Program::Sh.command();
    command
      .args(["-c", "head -c 131072 /dev/zero >&2; printf RGB"])
      .stdout(Stdio::piped())
      .stderr(Stdio::piped());
    let mut child = console_operating_system_linux::Effect::run(alongside(), &mut command)?;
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
    let status = console_waiting::clock::LiveClock::run(child.wait())?;
    assert!(status.success());

    Ok(())
  }
}
