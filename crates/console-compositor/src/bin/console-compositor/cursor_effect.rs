//! Detect fast changes of direction and animate the cursor on a separate worker.
//! A shake travels farther than its net displacement over recent motion.
//! The machine receives timed observations and requests a frame or a scale
//! update. Its driver waits for motion or the next requested frame, and the
//! scoped writer keeps only the newest scale waiting for the compositor. Each
//! spring segment starts with the current scale and velocity so a new gesture
//! can redirect the animation smoothly.

use console_core_atomic_writes::LocalFiles;
use console_core_places::LocalPlaces;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::process::Command;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::time::Duration;

use console_concurrency::LatestValue;
use console_core_effect::{Cause, Clock, Exit, LiveClock, acquire_release};
use console_core_iteration::{Step, iterate};
use console_core_motion::{Position, Sample, Spring, Velocity};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::{Errno, fcntl_dupfd_cloexec};
use rustix::net::{RecvFlags, SendFlags, Shutdown, recv, send, shutdown, sockopt};

const FRAME: Duration = Duration::from_millis(8);
const HOLD: Duration = Duration::from_millis(125);
const GROWTH_RESPONSE: Duration = Duration::from_millis(27);
const RETURN_RESPONSE: Duration = Duration::from_millis(34);
const DECAY: Duration = Duration::from_millis(35);
const SEND_TIMEOUT: Duration = Duration::from_millis(150);
const MAXIMUM: Scale = Scale(2.5);
const NORMAL: Scale = Scale(1.0);
const MIN_DISTANCE: LogicalPixels = LogicalPixels(50.0);
const MAX_DISPLACEMENT_FRACTION: f64 = 0.6;
const REST_POSITION: Position = Position(0.003);
const REST_VELOCITY: Velocity = Velocity(0.10);

const PLUGIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/console-cursor.so"));

pub(super) fn prepare(command: &mut Command) -> io::Result<()> {
  command
    .env_remove("CONSOLE_CURSOR_PLUGIN")
    .env_remove("CONSOLE_CURSOR_WORKER");

  match PLUGIN.is_empty().then_some(()) {
    Some(()) => Ok(()),
    None => {
      let Ok(runtime) = LocalPlaces::run(console_core_places::runtime());
      let directory = runtime.ok_or(io::ErrorKind::NotFound)?;
      let plugin = directory.join("console-cursor").join("console-cursor.so");
      let worker = std::env::current_exe()?;
      LocalFiles::run(console_core_atomic_writes::whole_with_folders(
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

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the multiplier is a dimensionless ratio"
  )
)]
struct Scale(f64);

impl Scale {
  fn at(Position(position): Position) -> Result<Self, Never> {
    Ok(Self(position.clamp(NORMAL.0, MAXIMUM.0)))
  }
}

#[derive(Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the protocol measures motion in logical pixels"
  )
)]
struct LogicalPixels(f64);

#[derive(Clone, Copy)]
struct Motion {
  horizontal: LogicalPixels,
  vertical: LogicalPixels,
  distance: LogicalPixels,
}

impl Motion {
  const STILL: Self = Self {
    horizontal: LogicalPixels(0.0),
    vertical: LogicalPixels(0.0),
    distance: LogicalPixels(0.0),
  };

  fn read(packet: &[u8; 24]) -> io::Result<Self> {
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

    match (horizontal.is_finite()
      && vertical.is_finite()
      && distance.is_finite()
      && distance > 0.0)
      .then_some(())
    {
      Some(()) => Ok(Self {
        horizontal: LogicalPixels(horizontal),
        vertical: LogicalPixels(vertical),
        distance: LogicalPixels(distance),
      }),
      None => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid cursor motion",
      )),
    }
  }
}

#[derive(Clone, Copy)]
enum Phase {
  Still,
  Moving(Animation),
}

#[derive(Clone, Copy)]
struct Animation {
  growth: Spring,
  started: Duration,
  quiet: Duration,
}

impl Animation {
  fn grow(initial: Sample, now: Duration) -> Result<Self, Never> {
    Ok(Self {
      growth: Spring {
        initial,
        target: Position(MAXIMUM.0),
        response: GROWTH_RESPONSE,
      },
      started: now,
      quiet: now.saturating_add(HOLD),
    })
  }

  fn continued(self, now: Duration) -> Result<Self, Never> {
    match (now <= self.quiet).then_some(()) {
      Some(()) => Ok(Self {
        quiet: now.saturating_add(HOLD),
        ..self
      }),
      None => {
        let Ok(current) = self.sample(now);

        Self::grow(current, now)
      }
    }
  }

  fn sample(self, now: Duration) -> Result<Sample, Never> {
    let until_quiet = now.min(self.quiet).saturating_sub(self.started);
    let Ok(expanding) = self.growth.sample(until_quiet);

    match now.saturating_sub(self.quiet) {
      Duration::ZERO => Ok(expanding),
      since_quiet => {
        let returning = Spring {
          initial: expanding,
          target: Position(NORMAL.0),
          response: RETURN_RESPONSE,
        };

        returning.sample(since_quiet)
      }
    }
  }
}

#[derive(Clone, Copy)]
struct State {
  phase: Phase,
  recent: Motion,
  last_motion: Duration,
}

impl State {
  fn moved(&mut self, now: Duration, motion: Motion) -> Result<Option<Effect>, Never> {
    let age = now.saturating_sub(self.last_motion).div_duration_f64(DECAY);
    let remaining = (-age).exp();
    self.recent = Motion {
      horizontal: LogicalPixels(self.recent.horizontal.0 * remaining + motion.horizontal.0),
      vertical: LogicalPixels(self.recent.vertical.0 * remaining + motion.vertical.0),
      distance: LogicalPixels(self.recent.distance.0 * remaining + motion.distance.0),
    };
    self.last_motion = now;
    let displacement = self.recent.horizontal.0.hypot(self.recent.vertical.0);
    let shaking = self.recent.distance.0 >= MIN_DISTANCE.0
      && displacement <= self.recent.distance.0 * MAX_DISPLACEMENT_FRACTION;

    Ok(match (self.phase, shaking.then_some(())) {
      (_, None) => None,
      (Phase::Still, Some(())) => {
        let initial = Sample {
          position: Position(NORMAL.0),
          velocity: Velocity(0.0),
        };
        let Ok(animation) = Animation::grow(initial, now);
        self.phase = Phase::Moving(animation);

        Some(Effect::ScheduleFrame(now.saturating_add(FRAME)))
      }
      (Phase::Moving(animation), Some(())) => {
        let Ok(continued) = animation.continued(now);
        self.phase = Phase::Moving(continued);

        None
      }
    })
  }

  fn frame(&mut self, now: Duration) -> Result<Option<Effect>, Never> {
    match self.phase {
      Phase::Still => Ok(None),
      Phase::Moving(animation) => {
        let Ok(sample) = animation.sample(now);
        let at_rest = now >= animation.quiet
          && (sample.position.0 - NORMAL.0).abs() <= REST_POSITION.0
          && sample.velocity.0.abs() <= REST_VELOCITY.0;

        Ok(Some(match at_rest.then_some(()) {
          Some(()) => {
            self.phase = Phase::Still;
            Effect::Draw {
              scale: NORMAL,
              next: None,
            }
          }
          None => {
            let Ok(scale) = Scale::at(sample.position);
            Effect::Draw {
              scale,
              next: Some(now.saturating_add(FRAME)),
            }
          }
        }))
      }
    }
  }
}

enum Request {
  Moved(Duration, Motion),
  Frame(Duration),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Effect {
  ScheduleFrame(Duration),
  Draw {
    scale: Scale,
    next: Option<Duration>,
  },
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::ScheduleFrame(_) => &[Service::Clock],
      Self::Draw { next: Some(_), .. } => &[Service::Clock, Service::Compositor],
      Self::Draw { next: None, .. } => &[Service::Compositor],
    })
  }
}

struct Cursor;

impl SingleEffectMachine for Cursor {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<State>) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State {
        phase: Phase::Still,
        recent: Motion::STILL,
        last_motion: Duration::ZERO,
      },
      effect: None,
    })
  }

  fn handle(
    mut state: State,
    request: Request,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    let Ok(effect) = match request {
      Request::Moved(now, motion) => state.moved(now, motion),
      Request::Frame(now) => state.frame(now),
    };
    Ok(SingleTransition { state, effect })
  }
}

enum Input {
  Motion(Motion),
  Frame,
  Closed,
  Interrupted,
}

fn input(socket: impl AsFd, until_frame: Option<Duration>) -> io::Result<Input> {
  let mut watched = [PollFd::new(&socket, PollFlags::IN)];
  let timeout = until_frame.map(|remaining| Timespec {
    tv_sec: 0,
    tv_nsec: i64::from(remaining.min(FRAME).subsec_nanos()),
  });

  match poll(&mut watched, timeout.as_ref()) {
    Ok(0) => return Ok(Input::Frame),
    Ok(_) => {}
    Err(Errno::INTR) => return Ok(Input::Interrupted),
    Err(fault) => return Err(io::Error::from(fault)),
  }

  let mut packet = [0; 24];

  match recv(socket, &mut packet, RecvFlags::TRUNC) {
    Ok((0, _)) => Ok(Input::Closed),
    Ok((24, 24)) => Motion::read(&packet).map(Input::Motion),
    Ok(_) => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "incomplete cursor motion",
    )),
    Err(Errno::INTR) => Ok(Input::Interrupted),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

enum Output {
  Sent,
  Closed,
}

fn publish(socket: impl AsFd, Scale(scale): Scale) -> io::Result<Output> {
  match send(socket, &scale.to_le_bytes(), SendFlags::NOSIGNAL) {
    Ok(8) => Ok(Output::Sent),
    Ok(_) => Err(io::Error::new(
      io::ErrorKind::WriteZero,
      "incomplete cursor scale",
    )),
    Err(Errno::PIPE | Errno::CONNRESET) => Ok(Output::Closed),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

struct ScaleSocket(OwnedFd);

impl Drop for ScaleSocket {
  fn drop(&mut self) {
    match shutdown(&self.0, Shutdown::Both) {
      Ok(()) => {}
      Err(Errno::NOTCONN) => {
        console_core_logging::debug!("console-cursor: writer was already disconnected")
      }
      Err(fault) => {
        console_core_logging::warn!("console-cursor: shutting down its writer: {fault}")
      }
    }
  }
}

struct Frames {
  writer: LatestValue<Scale>,
  faults: Receiver<io::Error>,
}

impl Frames {
  fn start(socket: impl AsFd) -> io::Result<Self> {
    let output = fcntl_dupfd_cloexec(socket, 3)?;
    sockopt::set_socket_timeout(&output, sockopt::Timeout::Send, Some(SEND_TIMEOUT))?;
    let mut connection = Some(ScaleSocket(output));
    let (report, faults) = sync_channel(1);
    let writer = console_concurrency::HostWorkers::run(LatestValue::start(
      "console-cursor-writer".to_owned(),
      move |scale| {
        let outbound = match &connection {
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

        connection = None;

        Ok(())
      },
    ))?;

    Ok(Self { writer, faults })
  }

  fn submit(&mut self, scale: Scale) -> io::Result<()> {
    self
      .writer
      .submit(scale)
      .map_err(|_closed| io::Error::other("cursor writer stopped"))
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

struct Drive {
  state: State,
  frame: Option<Duration>,
}

impl Drive {
  fn advance(
    self,
    socket: &impl AsFd,
    clock: &impl Clock,
    frames: &mut Frames,
  ) -> Result<Step<Self, io::Result<()>>, Never> {
    let Ok(before) = clock.elapsed();
    let remaining = self.frame.map(|due| due.saturating_sub(before));
    let received = match remaining {
      Some(Duration::ZERO) => Ok(Input::Frame),
      Some(until) => input(socket, Some(until)),
      None => input(socket, None),
    };
    let Ok(now) = clock.elapsed();
    let (request, scheduled) = match received {
      Ok(Input::Closed) => return Ok(Step::Halt(Ok(()))),
      Ok(Input::Interrupted) => return Ok(Step::Again(self)),
      Ok(Input::Motion(motion)) => (Request::Moved(now, motion), self.frame),
      Ok(Input::Frame) => (Request::Frame(now), None),
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    };
    let Ok(next) = Cursor::handle(self.state, request);
    let driver = Self {
      state: next.state,
      frame: scheduled,
    };

    driver.perform(frames, next.effect)
  }

  fn perform(
    mut self,
    frames: &mut Frames,
    effect: Option<Effect>,
  ) -> Result<Step<Self, io::Result<()>>, Never> {
    Ok(match effect {
      None => Step::Again(self),
      Some(Effect::ScheduleFrame(at)) => {
        self.frame = Some(at);

        Step::Again(self)
      }
      Some(Effect::Draw { scale, next }) => match frames.submit(scale) {
        Ok(()) => {
          self.frame = next;

          Step::Again(self)
        }
        Err(fault) => Step::Halt(Err(fault)),
      },
    })
  }
}

fn drive(socket: &impl AsFd, frames: &mut Frames) -> io::Result<()> {
  let Ok(clock) = LiveClock::started();
  let Ok(initial) = Cursor::initialize(&(), None);
  let start = Drive {
    state: initial.state,
    frame: None,
  };
  let exit = iterate((start, frames), |(driver, output)| {
    let Ok(step) = driver.advance(socket, &clock, output);

    Ok(match step {
      Step::Again(next) => Step::Again((next, output)),
      Step::Halt(result) => Step::Halt(result),
    })
  })
  .map_err(io::Error::other)?;

  exit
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

#[cfg(test)]
mod tests {
  use super::*;

  fn observe(
    state: State,
    ms: u64,
    horizontal: LogicalPixels,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    let motion = Motion {
      horizontal,
      vertical: LogicalPixels(0.0),
      distance: LogicalPixels(horizontal.0.abs()),
    };

    Cursor::handle(state, Request::Moved(Duration::from_millis(ms), motion))
  }

  #[test]
  fn ordinary_motion_stays_at_normal_size() {
    let Ok(initial) = Cursor::initialize(&(), None);
    let normal = (0_u64..50).fold(initial.state, |state, sample| {
      let Ok(moved) = observe(state, sample.saturating_mul(10), LogicalPixels(4.0));
      assert_eq!(moved.effect, None);

      moved.state
    });
    let Ok(idle) = Cursor::handle(normal, Request::Frame(Duration::from_millis(500)));
    assert_eq!(idle.effect, None);
  }

  #[test]
  fn a_fast_sweep_stays_at_normal_size() {
    let Ok(initial) = Cursor::initialize(&(), None);
    let Ok(first) = observe(initial.state, 1, LogicalPixels(100.0));
    let Ok(next) = observe(first.state, 10, LogicalPixels(100.0));
    assert_eq!(first.effect, None);
    assert_eq!(next.effect, None);
    assert!(matches!(next.state.phase, Phase::Still));
  }

  #[test]
  fn rapid_motion_requests_frames_and_stops_when_the_spring_settles() {
    let Ok(initial) = Cursor::initialize(&(), None);
    let Ok(first) = observe(initial.state, 1, LogicalPixels(36.0));
    let Ok(fast) = observe(first.state, 10, LogicalPixels(-36.0));
    assert_eq!(
      fast.effect,
      Some(Effect::ScheduleFrame(Duration::from_millis(18)))
    );

    let Ok(frame) = Cursor::handle(fast.state, Request::Frame(Duration::from_millis(18)));
    assert!(matches!(
      frame.effect,
      Some(Effect::Draw { scale, next: Some(due) })
        if (1.0..1.07).contains(&scale.0) && due == Duration::from_millis(26)
    ));
    let Ok(late) = Cursor::handle(frame.state, Request::Frame(Duration::from_millis(150)));
    assert!(matches!(
      late.effect,
      Some(Effect::Draw { scale, next: Some(_) }) if (2.2..=2.5).contains(&scale.0)
    ));

    let Ok(settled) = Cursor::handle(late.state, Request::Frame(Duration::from_millis(450)));
    assert_eq!(
      settled.effect,
      Some(Effect::Draw {
        scale: NORMAL,
        next: None
      })
    );
    assert!(matches!(settled.state.phase, Phase::Still));
  }

  #[test]
  fn moving_quickly_during_the_return_keeps_the_scale_and_velocity() -> Result<(), &'static str> {
    let Ok(initial) = Cursor::initialize(&(), None);
    let Ok(leading) = observe(initial.state, 10, LogicalPixels(60.0));
    let Ok(first) = observe(leading.state, 20, LogicalPixels(-60.0));
    let Ok(changing) = observe(first.state, 190, LogicalPixels(60.0));
    let Ok(repeated) = observe(changing.state, 200, LogicalPixels(-60.0));
    let (previous, redirected) = match (first.state.phase, repeated.state.phase) {
      (Phase::Moving(previous), Phase::Moving(redirected)) => (previous, redirected),
      (Phase::Still, _) | (_, Phase::Still) => return Err("the cursor was at rest"),
    };
    let instant = Duration::from_millis(200);
    let Ok(returning) = previous.sample(instant);
    assert!(returning.velocity.0 < 0.0);
    assert_eq!(redirected.sample(instant), Ok(returning));
    assert_eq!(repeated.effect, None);

    Ok(())
  }
}
