//! Detect fast changes of direction and animate the cursor on a separate worker.
//! A shake travels farther than its net displacement over recent motion.
//! The machine receives timed observations and requests a frame or a scale
//! update. Its driver waits for motion or the next requested frame, and the
//! scoped writer keeps only the newest scale waiting for the compositor. Each
//! spring segment starts with the current scale and velocity so a new gesture
//! can redirect the animation smoothly.

use console_core_atomic_writes::LocalFiles;
use console_core_internal_programs::{InternalPrograms, LocalInternalPrograms};
use console_core_places::LocalPlaces;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::cmp::Ordering;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::process::Command;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

use console_concurrency::LatestValue;
use console_core_effect::{Cause, Clock, Exit, LiveClock, acquire_release};
use console_core_iteration::{Step, iterate};
use console_core_motion::{Position, Sample, Spring, Velocity};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};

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

  match PLUGIN {
    [] => Ok(()),
    [_, ..] => {
      let Ok(runtime) = LocalPlaces::run(console_core_places::runtime());
      let directory = runtime.ok_or(io::ErrorKind::NotFound)?;
      let plugin = directory.join("console-cursor").join("console-cursor.so");
      let worker = LocalInternalPrograms.current_executable()?;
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

    ([
      horizontal.is_finite(),
      vertical.is_finite(),
      distance.is_finite(),
      distance > 0.0,
    ]
    .into_iter()
    .all(core::convert::identity))
    .then_some(Self {
      horizontal: LogicalPixels(horizontal),
      vertical: LogicalPixels(vertical),
      distance: LogicalPixels(distance),
    })
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid cursor motion"))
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
      quiet: now.within_limits_add(HOLD),
    })
  }

  fn continued(self, now: Duration) -> Result<Self, Never> {
    match now.cmp(&self.quiet) {
      Ordering::Less | Ordering::Equal => Ok(Self {
        quiet: now.within_limits_add(HOLD),
        ..self
      }),
      Ordering::Greater => {
        let Ok(current) = self.sample(now);

        Self::grow(current, now)
      }
    }
  }

  fn sample(self, now: Duration) -> Result<Sample, Never> {
    let until_quiet = now.min(self.quiet).within_limits_subtract(self.started);
    let Ok(expanding) = self.growth.sample(until_quiet);

    match now.within_limits_subtract(self.quiet) {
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
    let age = now
      .within_limits_subtract(self.last_motion)
      .div_duration_f64(DECAY);
    let remaining = (-age).exp();
    self.recent = Motion {
      horizontal: LogicalPixels(self.recent.horizontal.0 * remaining + motion.horizontal.0),
      vertical: LogicalPixels(self.recent.vertical.0 * remaining + motion.vertical.0),
      distance: LogicalPixels(self.recent.distance.0 * remaining + motion.distance.0),
    };
    self.last_motion = now;
    let displacement = self.recent.horizontal.0.hypot(self.recent.vertical.0);
    let shaking = (
      self.recent.distance.0 >= MIN_DISTANCE.0,
      displacement <= self.recent.distance.0 * MAX_DISPLACEMENT_FRACTION,
    ) == (true, true);

    Ok(match (self.phase, shaking.then_some(())) {
      (_, None) => None,
      (Phase::Still, Some(())) => {
        let initial = Sample {
          position: Position(NORMAL.0),
          velocity: Velocity(0.0),
        };
        let Ok(animation) = Animation::grow(initial, now);
        self.phase = Phase::Moving(animation);

        Some(Effect::ScheduleFrame(now.within_limits_add(FRAME)))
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
        let Ok((phase, effect)) = moving_frame(animation, now);
        self.phase = phase;

        Ok(Some(effect))
      }
    }
  }
}

fn moving_frame(animation: Animation, now: Duration) -> Result<(Phase, Effect), Never> {
  let Ok(sample) = animation.sample(now);
  let settled = [
    now >= animation.quiet,
    (sample.position.0 - NORMAL.0).abs() <= REST_POSITION.0,
    sample.velocity.0.abs() <= REST_VELOCITY.0,
  ]
  .into_iter()
  .all(core::convert::identity);
  let finished = settled.then_some(Effect::Draw {
    scale: NORMAL,
    next: None,
  });

  Ok(match finished {
    Some(draw) => (Phase::Still, draw),
    None => {
      let Ok(scale) = Scale::at(sample.position);

      (
        Phase::Moving(animation),
        Effect::Draw {
          scale,
          next: Some(now.within_limits_add(FRAME)),
        },
      )
    }
  })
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

#[doc = "Owner = cursor animation owner"]
#[doc = "Lifetime = 1 motion update or frame turn"]
#[doc = "Cost = 1 redraw or scheduled frame"]
#[doc = "Failure = Quiesce when the motion settles"]
#[doc = "Recovery = New motion can schedule another frame"]
#[doc = "Late events = Check the current motion before drawing"]
#[doc = "Authorize Initialize by cursor host -> none"]
#[doc = "Authorize Frame by animation clock -> Draw"]
#[doc = "Authorize Moved by pointer input -> ScheduleFrame"]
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
  let timeout = until_frame.map(|remaining| remaining.min(FRAME));

  Ok(
    match classify_io(wait_sources(&mut watched, timeout.as_ref())) {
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
    Ok((24, 24)) => Motion::read(&packet).map(Input::Motion),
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
    let writer = console_concurrency::HostWorkers::run(LatestValue::start(
      "console-cursor-writer".to_owned(),
      move |scale| written_scale(&mut connection, &report, scale),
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

enum Advance {
  Halt(io::Result<()>),
  Again(Drive),
  Handle {
    driver: Drive,
    request: Request,
    scheduled: Option<Duration>,
  },
}

fn received_step(
  driver: Drive,
  received: io::Result<Input>,
  now: Duration,
) -> Result<Advance, Never> {
  Ok(match received {
    Ok(Input::Closed) => Advance::Halt(Ok(())),
    Ok(Input::Interrupted) => Advance::Again(driver),
    Ok(Input::Motion(motion)) => {
      let scheduled = driver.frame;

      Advance::Handle {
        driver,
        request: Request::Moved(now, motion),
        scheduled,
      }
    }
    Ok(Input::Frame) => Advance::Handle {
      driver,
      request: Request::Frame(now),
      scheduled: None,
    },
    Err(fault) => Advance::Halt(Err(fault)),
  })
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
    let remaining = self.frame.map(|due| due.within_limits_subtract(before));
    let Ok(received) = remaining_input(socket, remaining);
    let Ok(now) = clock.elapsed();
    let Ok(step) = received_step(self, received, now);

    match step {
      Advance::Halt(result) => Ok(Step::Halt(result)),
      Advance::Again(driver) => Ok(Step::Again(driver)),
      Advance::Handle {
        driver,
        request,
        scheduled,
      } => driver.handled(frames, request, scheduled),
    }
  }

  fn handled(
    self,
    frames: &mut Frames,
    request: Request,
    scheduled: Option<Duration>,
  ) -> Result<Step<Self, io::Result<()>>, Never> {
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

  iterate((start, frames), |(driver, output)| {
    let Ok(step) = driver.advance(socket, &clock, output);

    Ok(match step {
      Step::Again(next) => Step::Again((next, output)),
      Step::Halt(result) => Step::Halt(result),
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

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsMultiply;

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
      let Ok(moved) = observe(state, sample.within_limits_multiply(10), LogicalPixels(4.0));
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
        if ((1.0..1.07).contains(&scale.0), due) == (true, Duration::from_millis(26))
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
