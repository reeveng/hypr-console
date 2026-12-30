//! The screen a locked session is drawn behind.
//!
//!     lock-screen
//!     lock-screen idle
//!
//! What is decided is `console_lock_screen` and the greeter it drives; this is
//! the lock the compositor holds and the surface the ring is drawn on. It is
//! `ext-session-lock-v1` rather than a surface over everything, because a
//! surface over everything is still a desktop underneath: a bound key reaches
//! it, a notification comes up beside it, and a program that dies takes the
//! lock away with it. Held this way the compositor shows nothing else until
//! the lock is let go, and a lock screen that falls leaves the session locked.
//!
//! It is started by `console-lock.service`, and systemd is told the start is
//! done once the compositor says the session is locked. When locking is off,
//! that is said at once. When the requested lock has no usable credential,
//! it fails before taking the compositor lock. An unreadable saved pattern
//! still locks and the screen offers any other configured method.
//!
//! The bar over the ring is drawn on the same surface, because nothing else
//! comes up over a held lock: the clock, the sound and the battery, read when
//! the lock is taken and again as the minute turns, and the row that puts the
//! machine to sleep or stops it. What a press on it asks for is run here, as
//! the person whose session is locked.

use console_palette::spent;
use std::process::ExitCode;

use console_compositor::native::Protection;
use console_core_color::palette::{Wearing, WearingError};
use console_core_computer_concepts::Equality;
use console_core_geometry::Point;
use console_core_geometry::Size;
use console_core_internal_programs::LOCK_RECOVER;
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_shapes::{Edge, Panel, Round, Shape};
use console_core_state_machine::{MultiEffectMachine, Transition, portable::Effect};
use console_core_time::MonotonicClock;
use console_draw_painting::{Rendered, painter};
use console_draw_surface::{
  Closed, Lock, PhysicalKeyPress, PointerEvent, Surface, SurfaceError, Unlocked,
};
use console_lock_screen::{LockScreen, Method, PATTERN_UNAVAILABLE, respond};
use console_login_greeter::bar;
use console_login_greeter::greeting::{
  Greeter, GreeterEffect, GreeterEvent, GreeterState, Status,
};
use console_login_greeter::picture::{Worn, over_a_session};
use console_login_greeter::session::{heard, press};
use console_login_window::Availability;
use console_login_window::stored_pattern::{Hash, PatternAttempts, StoredPattern};
use console_program_contract::Exit;
use console_status_bar::clock::{self, Standing};
use console_status_bar::showing;

const WHO: &str = "lock-screen";
const NO_UNLOCK_METHOD: u8 = 78;

#[path = "lock-screen/host.rs"]
mod host;
#[path = "lock-screen/idle_daemon/mod.rs"]
mod idle_daemon;
#[path = "lock-screen/preparation.rs"]
mod preparation;
#[path = "lock-screen/unlock.rs"]
mod unlock;

use host::{LocalHost, RecoverySocket, Services};
use unlock::{Confirmation, InputDisposition, Unlock};

const UNLOCK: &str = "Unlock";

enum LockScreenError {
  NoUnlockMethod,
  Denied,
  Palette(WearingError),
  Surface(SurfaceError),
  Ready(std::io::Error),
}

impl std::fmt::Display for LockScreenError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      LockScreenError::NoUnlockMethod => write!(to, "there is no available unlock method"),
      LockScreenError::Denied => write!(to, "the compositor did not hold the session lock"),
      LockScreenError::Palette(why) => write!(to, "{why}"),
      LockScreenError::Surface(why) => write!(to, "no lock to hold: {why}"),
      LockScreenError::Ready(why) => {
        write!(to, "cannot tell systemd the session is locked: {why}")
      }
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Notified {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Welcomed {
  Yes,
  No,
}

enum Request {
  Lock,
  Recover,
}

enum PatternState {
  Present,
  Absent,
  Invalid,
}

fn main() -> ExitCode {
  const RECOVER: &str = LOCK_RECOVER.spelling;
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();
  let options = arguments.split_first();
  let command = options.map(|(mode, rest)| (mode.to_str(), rest));
  let request = match command {
    None => Request::Lock,
    Some((Some(RECOVER), [])) => Request::Recover,
    Some((Some("idle"), [])) => {
      let Ok(status) = run_idle();
      return status;
    }
    Some(_) => {
      eprintln!("Usage: {WHO} [idle]");
      return ExitCode::FAILURE;
    }
  };
  let _installed = install_journal();
  let Ok(status) = show_lock::<LocalHost>(request)
    .provide_default()
    .run(&mut ());
  status
}

fn run_idle() -> Result<ExitCode, Never> {
  let result = install_journal()
    .map_err(|_installed| {
      Box::<dyn std::error::Error>::from(std::io::Error::other(
        "a log destination is already installed",
      ))
    })
    .and_then(|()| {
      idle_daemon::run::<idle_daemon::LocalServices>()
        .provide_default()
        .run(&mut ())
    });

  Ok(match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("{WHO}: {fault}");
      ExitCode::FAILURE
    }
  })
}

fn install_journal() -> Result<(), console_core_logging::AlreadyInstalled> {
  static JOURNAL: console_core_logging::LogDestination = console_core_logging::LogDestination {
    minimum: console_core_logging::Severity::Info,
    write: |record| eprintln!("{}", record.message),
  };

  console_core_logging::LocalLogging::run(console_core_logging::install(&JOURNAL))
}

#[must_use = "this effect does nothing until it is run"]
fn show_lock<Dependency: Services>(request: Request) -> impl Effect<ExitCode, Never, Dependency> {
  move |services: &mut Dependency| {
    Ok(match lock_session(request, services) {
      Ok(()) => ExitCode::SUCCESS,
      Err(why) => {
        eprintln!("{WHO}: {why}");

        match why {
          LockScreenError::NoUnlockMethod => ExitCode::from(NO_UNLOCK_METHOD),
          LockScreenError::Denied
          | LockScreenError::Palette(_)
          | LockScreenError::Surface(_)
          | LockScreenError::Ready(_) => ExitCode::FAILURE,
        }
      }
    })
  }
}

#[doc = "During recovery, claim the inherited Wayland descriptor before starting helpers. The connector marks it close-on-exec."]
fn lock_session(request: Request, services: &mut impl Services) -> Result<(), LockScreenError> {
  match request {
    Request::Lock => {
      let Ok(protection) = services.protection();

      match protection {
        Some(Protection::Locked) => ready(services),
        Some(Protection::Securing | Protection::Unlocked) | None => prepare(None, services),
      }
    }
    Request::Recover => recover(services),
  }
}

fn recover(services: &mut impl Services) -> Result<(), LockScreenError> {
  let Ok(socket) = services.recovery_socket();

  match socket {
    RecoverySocket::Inherited => {
      let recovered = connect(None, services)?;

      prepare(Some(recovered), services)
    }
    RecoverySocket::Absent => Err(LockScreenError::Denied),
  }
}

fn ready(services: &mut impl Services) -> Result<(), LockScreenError> {
  console_readiness::ready()
    .run(services.manager())
    .map_err(LockScreenError::Ready)
}

fn prepare(
  inherited: Option<Surface>,
  services: &mut impl Services,
) -> Result<(), LockScreenError> {
  let Ok(stored) = console_lock_screen::session_pattern().run(services.preferences());
  let Ok(preferred) = console_lock_screen::preferred().run(services.preferences());
  let Ok(chosen) =
    console_lock_screen::for_method(&stored, preferred).run(services.preferences());

  match (chosen, &inherited) {
    (LockScreen::Off, None) => {
      return ready(services);
    }
    (LockScreen::On, _) | (LockScreen::Off, Some(_)) => {}
  }

  let Ok((hash, opening, pattern, pattern_state)) = lock_session_stored(&stored);
  let Ok(unlock) = Unlock::prepare(preferred, pattern).run(services);
  let Ok(first) = unlock.first_method();

  match (first, pattern_state) {
    (None, PatternState::Absent) => Err(LockScreenError::NoUnlockMethod),
    (Some(_), _) | (None, PatternState::Present | PatternState::Invalid) => {
      lock(inherited, hash, opening, unlock, services)
    }
  }
}

fn lock_session_stored(
  stored: &Result<StoredPattern, console_login_window::stored_pattern::PatternStoreError>,
) -> Result<(Option<&Hash>, Status, Availability, PatternState), Never> {
  Ok(match stored {
    Ok(StoredPattern::Hash(hash)) => (
      Some(hash),
      Status::Waiting,
      Availability::Available,
      PatternState::Present,
    ),
    Ok(StoredPattern::Absent) => (
      None,
      Status::Waiting,
      Availability::Unavailable,
      PatternState::Absent,
    ),
    Err(fault) => {
      eprintln!("{WHO}: {fault}");
      (
        None,
        Status::Message(PATTERN_UNAVAILABLE.to_owned()),
        Availability::Unavailable,
        PatternState::Invalid,
      )
    }
  })
}

fn worn(
  palette: &mut impl console_palette::Sources,
) -> Result<(Wearing, showing::Wearing), WearingError> {
  let spent = spent().run(palette)?;
  let ring = Wearing::out_of(&spent)?;
  let bar = showing::Wearing::out_of(&spent)?;

  Ok((ring, bar))
}

fn lock(
  inherited: Option<Surface>,
  hash: Option<&Hash>,
  opening: Status,
  unlock: Unlock,
  services: &mut impl Services,
) -> Result<(), LockScreenError> {
  let surface = acquire(inherited, services)?;
  let (ring, bar) = worn(services.palette()).map_err(LockScreenError::Palette)?;
  let worn_2 = Worn {
    ring: &ring,
    bar: &bar,
  };
  let Ok(Transition { state, effects: _ }) = Greeter::initial_transition(&opening, None);
  let Ok(standing) = clock::current().run(services.clock());
  let Ok(read_out) = bar::read_all().run(services.bar());
  let Ok(greeting) = answered(
    Answering {
      state,
      welcomed: Welcomed::No,
      attempts: PatternAttempts::default(),
    },
    read_out,
    hash,
  )
  .run(services);
  let nothing_drawn = showing::Rendered {
    shapes: Vec::new(),
    room: Size {
      width: 0,
      height: 0,
    },
    touching: Vec::new(),
  };
  let locked = LockBehavior {
    surface,
    greeting,
    standing,
    rendered: Rendered::default(),
    bar: nothing_drawn,
    notified: Notified::No,
    unlock,
  };

  drive(locked, worn_2, hash, services)
}

fn drive(
  session: LockBehavior,
  worn: Worn<'_>,
  hash: Option<&Hash>,
  services: &mut impl Services,
) -> Result<(), LockScreenError> {
  let ended = iterate((session, services), |(locked, host)| {
    Ok(match round(locked, worn, hash, host) {
      Ok(Step::Again(next)) => Step::Again((next, host)),
      Ok(Step::Halt(())) => Step::Halt(Ok(())),
      Err(fault) => Step::Halt(Err(fault)),
    })
  });

  match ended {
    Ok(ended_2) => ended_2,
    Err(Endless) => Ok(()),
  }
}

fn connect(
  inherited: Option<Surface>,
  services: &mut impl Services,
) -> Result<Surface, LockScreenError> {
  match inherited {
    Some(surface) => Ok(surface),
    None => Surface::connect()
      .run(services.wayland())
      .map_err(LockScreenError::Surface),
  }
}

fn acquire(
  inherited: Option<Surface>,
  services: &mut impl Services,
) -> Result<Surface, LockScreenError> {
  let mut surface = connect(inherited, services)?;
  let locking = surface.perform(Surface::lock(WHO));
  let lock = locking.map_err(LockScreenError::Surface)?;

  match lock {
    Lock::Denied => Err(LockScreenError::Denied),
    Lock::Waiting | Lock::Acquired => Ok(surface),
  }
}

struct LockBehavior {
  surface: Surface,
  greeting: Answering,
  standing: Standing,
  rendered: Rendered,
  bar: showing::Rendered,
  notified: Notified,
  unlock: Unlock,
}

fn round(
  locked: LockBehavior,
  worn: Worn<'_>,
  hash: Option<&Hash>,
  services: &mut impl Services,
) -> Result<Step<LockBehavior, ()>, LockScreenError> {
  let mut session = locked;
  let Ok(bar) = draw(
    &mut session.surface,
    Drawing {
      state: &session.greeting.state,
      worn,
      rendered: &mut session.rendered,
      bar: session.bar,
      unlock: &session.unlock,
    },
  );
  session.bar = bar;

  let unlocked = session.advance_lock(services)?;

  match unlocked {
    Unlocked::Yes => return Ok(Step::Halt(())),
    Unlocked::NotYet => {}
  }

  session.wait(services)?;
  let Ok(mut events) = session.input(services);
  let Ok((standing, read_out)) = bar::again(session.standing).run(services.bar());
  events.extend(read_out);
  let Ok(greeting) = answered(session.greeting, events, hash).run(services);

  Ok(Step::Again(LockBehavior {
    greeting,
    standing,
    ..session
  }))
}

impl LockBehavior {
  fn advance_lock(&mut self, services: &mut impl Services) -> Result<Unlocked, LockScreenError> {
    let Ok(lock) = self.surface.locked();

    match lock {
      Lock::Denied => return Err(LockScreenError::Denied),
      Lock::Waiting => return Ok(Unlocked::NotYet),
      Lock::Acquired => {}
    }

    self.notify(services)?;
    self.release_if_welcomed()
  }

  fn release_if_welcomed(&mut self) -> Result<Unlocked, LockScreenError> {
    match self.greeting.welcomed {
      Welcomed::Yes => self
        .surface
        .perform(Surface::unlock())
        .map_err(LockScreenError::Surface),
      Welcomed::No => Ok(Unlocked::NotYet),
    }
  }

  fn notify(&mut self, services: &mut impl Services) -> Result<(), LockScreenError> {
    match self.notified {
      Notified::No => {
        ready(services)?;
        self.notified = Notified::Yes;
        let Ok(()) = self.unlock.acquired();
      }
      Notified::Yes => {}
    }

    Ok(())
  }

  fn wait(&mut self, services: &mut impl Services) -> Result<(), LockScreenError> {
    let Ok(patience) = clock::until_the_minute_turns().run(services.clock());
    let Ok(descriptors) = self.unlock.descriptors();
    let waited = self
      .surface
      .perform(Surface::wait(&descriptors, Some(patience)));

    waited.map_err(LockScreenError::Surface)?;

    let Ok(closed) = self.surface.closed();

    match closed {
      Closed::Yes => Err(LockScreenError::Denied),
      Closed::No => Ok(()),
    }
  }

  fn input(&mut self, services: &mut impl Services) -> Result<Vec<GreeterEvent>, Never> {
    let Ok(keys) = self.surface.physical_key_presses();
    let Ok(pointer) = self.surface.pointer_events();
    let Ok(held) = self.surface.locked();
    let mut events = Vec::new();

    match (self.notified, held) {
      (Notified::Yes, Lock::Acquired) => {
        let Ok(method) = self.unlock.method();
        let Ok(()) = self.keys(keys, &mut events, services);
        let Ok(()) = self.pointer(pointer, &mut events, services);
        let Ok(()) = self.confirm(method, &mut events);
      }
      (Notified::No, _) | (Notified::Yes, Lock::Waiting | Lock::Denied) => {}
    }

    Ok(events)
  }

  fn keys(
    &mut self,
    keys: Vec<PhysicalKeyPress>,
    events: &mut Vec<GreeterEvent>,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    for key in keys {
      let Ok(disposition) = match Equality::from(self.greeting.state.bar.focus.is_some()) {
        Equality::Equal => Ok(InputDisposition::ForwardToGreeter),
        Equality::Unequal => self.unlock.key(key, services.credentials()),
      };

      match disposition {
        InputDisposition::ForwardToGreeter => {
          let Ok(pressed) = press(key.translated);
          events.extend(pressed.map(GreeterEvent::Pressed));
        }
        InputDisposition::Handled => {}
      }
    }

    Ok(())
  }

  fn pointer(
    &mut self,
    pointer: Vec<PointerEvent>,
    events: &mut Vec<GreeterEvent>,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    let Ok(logical) = self.surface.logical();

    for event in pointer {
      let Ok(heard) = heard(event, logical, &self.bar);
      let Ok(disposition) = match heard {
        Some(GreeterEvent::Bar(_)) => Ok(InputDisposition::ForwardToGreeter),
        Some(GreeterEvent::Touched(_) | GreeterEvent::Pressed(_) | GreeterEvent::Received(_))
        | None => self.unlock.pointer(event, logical, services.credentials()),
      };

      match disposition {
        InputDisposition::ForwardToGreeter => events.extend(heard),
        InputDisposition::Handled => {}
      }
    }

    Ok(())
  }

  fn confirm(&mut self, method: Method, events: &mut Vec<GreeterEvent>) -> Result<(), Never> {
    let Ok(selected) = self.unlock.method();

    match Equality::from(method == selected) {
      Equality::Unequal => {
        let greeting = &mut self.greeting.state.greeting;
        let Ok(pattern) = greeting.pattern.cleared();
        greeting.pattern = pattern;
        events.retain(|event| matches!(event, GreeterEvent::Bar(_)));
      }
      Equality::Equal => {}
    }

    let Ok(confirmation) = self.unlock.verified();

    match confirmation {
      Confirmation::Accepted => self.greeting.welcomed = Welcomed::Yes,
      Confirmation::AwaitingInput => {}
    }

    Ok(())
  }
}

#[derive(Clone)]
struct Answering {
  state: GreeterState,
  welcomed: Welcomed,
  attempts: PatternAttempts,
}

#[must_use = "this effect does nothing until it is run"]
fn answered<Dependency: Services>(
  answering: Answering,
  events: Vec<GreeterEvent>,
  hash: Option<&Hash>,
) -> impl Effect<Answering, Never, Dependency> {
  move |services: &mut Dependency| answered_with(answering, events, hash, services)
}

fn answered_with(
  answering: Answering,
  events: Vec<GreeterEvent>,
  hash: Option<&Hash>,
  services: &mut impl Services,
) -> Result<Answering, Never> {
  let unanswered = answering.clone();
  let ended = iterate(
    (answering, events, services),
    |(answering_2, events_2, host)| {
      let Ok(step) = answering_round(answering_2, events_2, hash, host);

      Ok(match step {
        Step::Again((next, replies)) => Step::Again((next, replies, host)),
        Step::Halt(answer) => Step::Halt(answer),
      })
    },
  );

  Ok(match ended {
    Ok(answered) => answered,
    Err(Endless) => unanswered,
  })
}

type AnsweringRound = Step<(Answering, Vec<GreeterEvent>), Answering>;

fn answering_round(
  answering: Answering,
  events: Vec<GreeterEvent>,
  hash: Option<&Hash>,
  services: &mut impl Services,
) -> Result<AnsweringRound, Never> {
  let (answering_2, replies, _host) = events.into_iter().fold(
    (answering, Vec::new(), services),
    |(
      Answering {
        state,
        welcomed,
        attempts,
      },
      mut replies,
      host,
    ),
     event| {
      let Ok(Transition {
        state: state_2,
        effects,
      }) = Greeter::transition(state, event);

      let mut next = Answering {
        state: state_2,
        welcomed,
        attempts,
      };

      for effect in effects {
        let Ok(()) = next.carry(effect, hash, &mut replies, host);
      }

      (next, replies, host)
    },
  );

  answering_round_with_replies(answering_2, replies)
}

impl Answering {
  fn carry(
    &mut self,
    effect: GreeterEffect,
    hash: Option<&Hash>,
    replies: &mut Vec<GreeterEvent>,
    host: &mut impl Services,
  ) -> Result<(), Never> {
    match effect {
      GreeterEffect::Send(said) => {
        let Ok(now) = host.monotonic().now();
        let Ok(reply) = respond(&said, hash, &mut self.attempts, now);

        replies.extend(reply.map(GreeterEvent::Received));
      }
      GreeterEffect::Bar(asked) => {
        let Ok(heard) = bar::carried(asked).run(host.bar());

        replies.extend(heard);
      }
      GreeterEffect::Stop(Exit::Success) => self.welcomed = Welcomed::Yes,
      GreeterEffect::Stop(Exit::Failure(_)) => {}
    }

    Ok(())
  }
}

fn answering_round_with_replies(
  answering_2: Answering,
  replies: Vec<GreeterEvent>,
) -> Result<AnsweringRound, Never> {
  Ok(match replies.as_slice() {
    [] => Step::Halt(answering_2),
    [_first, ..] => Step::Again((answering_2, replies)),
  })
}

struct Drawing<'a> {
  state: &'a GreeterState,
  worn: Worn<'a>,
  rendered: &'a mut Rendered,
  bar: showing::Rendered,
  unlock: &'a Unlock,
}

fn draw(surface: &mut Surface, drawing: Drawing<'_>) -> Result<showing::Rendered, Never> {
  let Drawing {
    state,
    worn,
    rendered,
    bar,
    unlock,
  } = drawing;
  let Ok(logical) = surface.logical();
  let logical_3 = match logical {
    Some(logical_2) => logical_2,
    None => return Ok(bar),
  };
  let Ok((shapes, bar_2)) = lock_shapes(state, worn, logical_3, unlock);
  let Ok(()) = redraw(surface, rendered, logical_3, shapes);

  Ok(bar_2)
}

fn redraw(
  surface: &mut Surface,
  rendered: &mut Rendered,
  logical: Size<u32>,
  shapes: Vec<Shape>,
) -> Result<(), Never> {
  let Ok(wanted) = rendered.wanted(shapes);

  match wanted {
    Some(shapes_2) => {
      let Ok(painting) = painter(logical, shapes_2, "lock-screen");

      match surface.perform(Surface::redraw(painting)) {
        Ok(()) => {}
        Err(fault) => {
          let Ok(()) = rendered.forget();

          eprintln!("lock-screen: {fault}");
        }
      }
    }
    None => {}
  }

  Ok(())
}

fn lock_shapes(
  state: &GreeterState,
  worn: Worn<'_>,
  logical: Size<u32>,
  unlock: &Unlock,
) -> Result<(Vec<Shape>, showing::Rendered), Never> {
  let Ok(method) = unlock.method();
  let (mut shapes, bar_2) = match method {
    Method::Pattern => {
      let Ok((shapes, bar_3)) = over_a_session(state, worn, logical, UNLOCK);
      (shapes, bar_3)
    }
    Method::Fingerprint | Method::Password => {
      let Ok(bar_4) = state.bar.pictured(worn.bar, logical);
      let shapes = vec![Shape::Panel(Panel {
        at: Point { x: 0, y: 0 },
        size: logical,
        round: Round(0),
        fill: worn.ring.ground,
        edge: Edge::None,
      })];
      (shapes, bar_4)
    }
  };
  let Ok(()) = unlock.paint(logical, worn.ring, &mut shapes);

  match method {
    Method::Fingerprint | Method::Password => {
      shapes.extend(bar_2.shapes.iter().cloned());
    }
    Method::Pattern => {}
  }

  Ok((shapes, bar_2))
}
