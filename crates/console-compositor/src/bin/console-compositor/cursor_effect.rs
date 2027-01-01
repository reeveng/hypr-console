//! Detect fast changes of direction and animate the cursor on a separate worker.
//! A shake travels farther than its net displacement over recent motion.
//! The machine receives timed observations and requests a frame or a scale
//! update. Its driver waits for motion or the next requested frame, and the
//! scoped writer keeps only the newest scale waiting for the compositor. Each
//! spring segment starts with the current scale and velocity so a new gesture
//! can redirect the animation smoothly.

use console_operating_system_atomic_writes::LocalFiles;
use console_device_internal_programs::{InternalPrograms, LocalInternalPrograms};
use console_device_locations::LocalPlaces;
use console_core_time::Duration;
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::process::Command;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

use console_compositor_cursor::{CursorEffect, LogicalPixels, Motion, Scale};
use console_operating_system_workers::LatestValue;
use console_core_effect_hosted::{Cause, Clock, Exit, LiveClock, acquire_release};
use console_core_geometry::Point;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};

const SEND_TIMEOUT: Duration = Duration::from_millis(150);

const PLUGIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/console-cursor.so"));

pub(super) fn prepare(command: &mut Command) -> io::Result<()> {
  command
    .env_remove("CONSOLE_CURSOR_PLUGIN")
    .env_remove("CONSOLE_CURSOR_WORKER");

  match PLUGIN {
    [] => Ok(()),
    [_, ..] => {
      let Ok(runtime) = LocalPlaces::run(console_device_locations::runtime());
      let directory = runtime.ok_or(io::ErrorKind::NotFound)?;
      let plugin = directory.join("console-cursor").join("console-cursor.so");
      let worker = LocalInternalPrograms.current_executable()?;
      LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
        &plugin, PLUGIN,
      ))
      .map_err(io::Error::other)?;
      command
        .env("CONSOLE_CURSOR_PLUGIN", plugin)
        .env("CONSOLE_CURSOR_WORKER", worker);

      Ok(())
    }
  }
}

fn read_motion(packet: &[u8; 24]) -> io::Result<Motion> {
  let (horizontal, vertical, distance) = match packet.as_chunks::<8>() {
    ([horizontal, vertical, distance], []) => (
      f64::from_le_bytes(*horizontal),
      f64::from_le_bytes(*vertical),
      f64::from_le_bytes(*distance),
    ),
    _ => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "incomplete cursor motion",
      ));
    }
  };

  let Ok(motion) = Motion::measured(
    Point {
      x: horizontal,
      y: vertical,
    },
    LogicalPixels(distance),
  );
  motion.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid cursor motion"))
}

enum Input {
  Motion(Motion),
  Frame,
  Closed,
  Interrupted,
}

fn input(socket: impl AsFd, until_frame: Option<Duration>) -> io::Result<Input> {
  let Ok(ready) = polled_input(&socket, until_frame);
  let ready_2 = ready?;

  match ready_2 {
    InputReady::Frame => Ok(Input::Frame),
    InputReady::Interrupted => Ok(Input::Interrupted),
    InputReady::Readable => received_input(socket),
  }
}

enum InputReady {
  Frame,
  Interrupted,
  Readable,
}

fn polled_input(
  socket: &impl AsFd,
  until_frame: Option<Duration>,
) -> Result<io::Result<InputReady>, Never> {
  let mut watched = [WatchSource::from((socket, Conditions::READABLE))];

  Ok(
    match classify_io(wait_sources(&mut watched, until_frame.as_ref())) {
      Ok(0) => Ok(InputReady::Frame),
      Ok(_) => Ok(InputReady::Readable),
      Err((IoCondition::Interrupted, _interrupted)) => Ok(InputReady::Interrupted),
      Err((_condition, fault)) => Err(io::Error::from(fault)),
    },
  )
}

fn received_input(socket: impl AsFd) -> io::Result<Input> {
  let mut packet = [0; 24];

  match classify_io(console_operating_system::sockets::receive_packet(
    socket,
    &mut packet,
  )) {
    Ok((0, _)) => Ok(Input::Closed),
    Ok((24, 24)) => read_motion(&packet).map(Input::Motion),
    Ok(_) => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "incomplete cursor motion",
    )),
    Err((IoCondition::Interrupted, _interrupted)) => Ok(Input::Interrupted),

    Err((_condition, fault)) => Err(io::Error::from(fault)),
  }
}

enum Output {
  Sent,
  Closed,
}

fn publish(socket: impl AsFd, Scale(scale): Scale) -> io::Result<Output> {
  let sent = console_operating_system::sockets::send_packet(socket, &scale.to_le_bytes());

  match sent.map_err(|fault| (fault.kind(), fault)) {
    Ok(8) => Ok(Output::Sent),
    Ok(_) => Err(io::Error::new(
      io::ErrorKind::WriteZero,
      "incomplete cursor scale",
    )),
    Err((io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset, _disconnected)) => {
      Ok(Output::Closed)
    }
    Err((_kind, fault)) => Err(fault),
  }
}

struct ScaleSocket(OwnedFd);

impl Drop for ScaleSocket {
  fn drop(&mut self) {
    match console_operating_system::sockets::disconnect(&self.0) {
      Ok(()) => {}
      Err(fault) => match console_core_computer_concepts::Equality::from(
        fault.kind() == std::io::ErrorKind::NotConnected,
      ) {
        console_core_computer_concepts::Equality::Equal => {
          console_core_logging::debug!("console-cursor: writer was already disconnected")
        }
        console_core_computer_concepts::Equality::Unequal => {
          console_core_logging::warn!("console-cursor: shutting down its writer: {fault}")
        }
      },
    }
  }
}

struct Frames {
  writer: LatestValue<Scale>,
  faults: Receiver<io::Error>,
}

impl Frames {
  fn start(socket: impl AsFd) -> io::Result<Self> {
    let output = console_operating_system::sockets::bounded_sender(socket, SEND_TIMEOUT)?;
    let mut connection = Some(ScaleSocket(output));
    let (report, faults) = sync_channel(1);
    let writer = console_operating_system_workers::HostWorkers::run(LatestValue::start(
      "console-cursor-writer".to_owned(),
      move |scale| written_scale(&mut connection, &report, scale),
    ))?;

    Ok(Self { writer, faults })
  }

  fn draw(&mut self, cursor: &mut CursorEffect, now: Duration, motion: Motion) -> io::Result<()> {
    let Ok(draw) = cursor.advance(now, motion);

    match draw {
      Some(scale) => self
        .writer
        .submit(scale)
        .map_err(|_closed| io::Error::other("cursor writer stopped")),
      None => Ok(()),
    }
  }

  fn close(self) -> io::Result<()> {
    self
      .writer
      .close()
      .map_err(|_defect| io::Error::other("cursor writer failed"))?;

    match self.faults.try_recv() {
      Ok(fault) => Err(fault),
      Err(TryRecvError::Empty | TryRecvError::Disconnected) => Ok(()),
    }
  }
}

fn written_scale(
  connection: &mut Option<ScaleSocket>,
  report: &std::sync::mpsc::SyncSender<io::Error>,
  scale: Scale,
) -> Result<(), Never> {
  let outbound = match connection {
    Some(connected) => &connected.0,
    None => return Ok(()),
  };

  match publish(outbound, scale) {
    Ok(Output::Sent) => return Ok(()),
    Ok(Output::Closed) => {}
    Err(fault) => {
      let _reader_may_have_closed = report.try_send(fault);
    }
  }

  *connection = None;

  Ok(())
}

fn remaining_input(
  socket: &impl AsFd,
  remaining: Option<Duration>,
) -> Result<io::Result<Input>, Never> {
  Ok(match remaining {
    Some(Duration::ZERO) => Ok(Input::Frame),
    Some(until) => input(socket, Some(until)),
    None => input(socket, None),
  })
}

fn received_motion(input: io::Result<Input>) -> Result<Step<Motion, io::Result<()>>, Never> {
  Ok(match input {
    Ok(Input::Closed) => Step::Halt(Ok(())),
    Ok(Input::Motion(motion)) => Step::Again(motion),
    Ok(Input::Frame | Input::Interrupted) => Step::Again(Motion::default()),
    Err(fault) => Step::Halt(Err(fault)),
  })
}

fn drive(socket: &impl AsFd, frames: &mut Frames) -> io::Result<()> {
  let Ok(clock) = LiveClock::started();
  iterate((CursorEffect::default(), frames), |(mut cursor, output)| {
    let Ok(before) = clock.elapsed();
    let Ok(remaining) = cursor.remaining(before);
    let Ok(received) = remaining_input(socket, remaining);
    let Ok(step) = received_motion(received);
    let motion = match step {
      Step::Halt(result) => return Ok(Step::Halt(result)),
      Step::Again(motion) => motion,
    };
    let Ok(now) = clock.elapsed();

    Ok(match output.draw(&mut cursor, now, motion) {
      Ok(()) => Step::Again((cursor, output)),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })
  .map_err(io::Error::other)?
}

pub(super) fn run(mut socket: impl AsFd) -> io::Result<()> {
  let Ok(writer) = acquire_release(
    |input: &mut _| Frames::start(&*input),
    |frames: Frames, _exit: &Exit<(), io::Error>| frames.close(),
  );

  match writer.scoped(&mut socket, |input, frames| match drive(input, frames) {
    Ok(()) => Exit::Success(()),
    Err(fault) => Exit::Failure(Cause::Fail(fault)),
  }) {
    Exit::Success(()) => Ok(()),
    Exit::Failure(Cause::Fail(fault)) => Err(fault),
    Exit::Failure(cause) => Err(io::Error::other(cause.to_string())),
  }
}
