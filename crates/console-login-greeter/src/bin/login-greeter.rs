//! The half of the greeter that touches the machine: the palette, the
//! display, the pad, the touchscreen and the two pipes to the login window.
//!
//! It waits on the pad and on its stdin together, and draws again only when
//! what it decided changed -- once for everything that woke it, not once per
//! event, because a finger dragged across the dots arrives as a run of moves
//! and a whole frame drawn for each of them is a line that trails the finger. It stops when the window says welcome, and fails
//! when the window goes away, because a greeter nobody is listening to is a
//! screen that lies about being able to let anybody in.
//!
//! The wait ends when the minute turns as well, because the bar over the ring
//! has a clock on it and a battery that runs down whether anybody presses
//! anything or not. A finger put down on the bar is the bar's, and it is asked
//! of the bar that is on the screen, which is the one drawn last.

use console_core_computer_concepts::Equality;
use console_operating_system_palette::LocalPalette;
use console_palette::spent;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::process::ExitCode;

use console_core_arguments::{Command, Operands, Presence, read};
use console_core_color::palette::{Wearing, WearingError};
use console_core_geometry::{Point, Size};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_state_machine::{Machine, Transition};
use console_draw_painting::Cannot;
use console_input_event_devices::touches::ScreenTouch;
use console_login_greeter::bar;
use console_login_greeter::display::{Display, Mapping, Unshown};
use console_login_greeter::greeting::{
  Greeter, GreeterEffect, GreeterEvent, GreeterState, Status,
};
use console_login_greeter::picture::{RenderedFrame, Worn, in_the_room, on_the_bar, painted};
use console_login_greeter::turn::{changed, drawn_at, laid_into, on_the_picture};
use console_login_pattern::Touch;
use console_login_window::protocol::{
  Buffered, FromGreeter, REPLY_BYTES, Reader, ToGreeter, line_from_greeter, to_greeter,
};
use console_login_window::way_in::FELL;
use console_operating_system::input::LocalInput;
use console_operating_system::input::devices::{Devices, Ready};
use console_program_contract::{Effect, Event, Exit};
use console_status_bar::clock::{self, Standing};
use console_status_bar::lock_screen::LockScreenBarEvent;
use console_status_bar::showing::{self, Rendered};

struct Running<'a> {
  devices: Devices,
  display: Display,
  frames: Frames,
  state: GreeterState,
  standing: Standing,
  from_window: Reader<io::StdinLock<'a>>,
}

struct Frames {
  shown: Vec<u8>,
  drawing: Vec<u8>,
  bar: Rendered,
}

enum Handled {
  Going(GreeterState),
  Stopped(Result<(), GreeterError>),
}

enum GreeterError {
  Palette(WearingError),
  Display(Unshown),
  Watching(io::Error),
  Waiting(io::Error),
  WindowGone,
  Receiving(io::Error),
  Sending(io::Error),
  Drawing(Cannot),
  DisplayLayout(console_core_pixel_buffers::RowLayoutError),
  Stopped(String),
}

impl std::fmt::Display for GreeterError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      GreeterError::Palette(why) => write!(to, "{why}"),
      GreeterError::Display(why) => write!(to, "{why}"),
      GreeterError::Watching(why) => write!(to, "cannot watch the pad: {why}"),
      GreeterError::Waiting(why) => write!(to, "cannot wait for a press: {why}"),
      GreeterError::WindowGone => write!(to, "the login window went away"),
      GreeterError::Receiving(why) => write!(to, "cannot hear the login window: {why}"),
      GreeterError::Sending(why) => write!(to, "the login window did not hear: {why}"),
      GreeterError::Drawing(why) => write!(to, "{why}"),
      GreeterError::DisplayLayout(why) => {
        write!(to, "cannot copy the login frame to the panel ({why:?})")
      }
      GreeterError::Stopped(why) => write!(to, "{why}"),
    }
  }
}

const COMMAND: Command = Command {
  name: "login-greeter",
  about: "the pattern screen the login window puts up before a desktop",
  flags: &[FELL],
  operands: Operands::None,
};

struct Host<B> {
  palette: LocalPalette,
  input: LocalInput,
  clock: clock::LocalClock,
  bar: B,
  display: fn() -> Result<Display, Unshown>,
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  let line = match read(&COMMAND, &words) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };
  let Ok(fell) = line.presence(FELL);

  let opening = match fell {
    Presence::Present => Status::Fell,
    Presence::Absent => Status::Waiting,
  };
  use console_operating_system::Effect;

  let host = Host {
    palette: LocalPalette,
    input: LocalInput,
    clock: clock::LocalClock,
    bar: bar::LocalBar,
    display: Display::open,
  };
  let ended = run(&opening).provide_service(host).run(&mut ());

  match ended {
    Ok(()) => ExitCode::SUCCESS,
    Err(why) => {
      eprintln!("login-greeter: {why}");

      ExitCode::FAILURE
    }
  }
}

fn worn(palette: &mut LocalPalette) -> Result<(Wearing, showing::Wearing), WearingError> {
  let spent = console_operating_system::Effect::run(spent(), palette)?;
  let ring = Wearing::out_of(&spent)?;
  let bar = showing::Wearing::out_of(&spent)?;

  Ok((ring, bar))
}

#[must_use = "this effect does nothing until it is run"]
fn run<B: bar::GreeterBar>(
  opening: &Status,
) -> impl console_operating_system::Effect<(), GreeterError, Host<B>> {
  move |host: &mut Host<B>| {
    let (ring, bar) = worn(&mut host.palette).map_err(GreeterError::Palette)?;
    let worn = Worn {
      ring: &ring,
      bar: &bar,
    };
    let mut display = (host.display)().map_err(GreeterError::Display)?;
    let devices = console_operating_system::Effect::run(Devices::open(), &mut host.input)
      .map_err(GreeterError::Watching)?;
    let Ok(Transition {
      state: initial,
      effects: _,
    }) = Greeter::initial_transition(opening, None);
    let Ok(standing) =
      console_operating_system::Effect::run(clock::current(), &mut host.clock);
    let Ok(read_out) =
      console_operating_system::Effect::run(bar::read_all(), &mut host.bar);
    let stdin = io::stdin();
    let from_window = Reader::new(stdin.lock(), REPLY_BYTES).map_err(GreeterError::Receiving)?;

    let opening_events = handled(
      &mut host.bar,
      initial,
      read_out.into_iter().map(Event::Custom).collect(),
    )?;
    let state = match opening_events {
      Handled::Going(ready) => ready,
      Handled::Stopped(stopped) => return stopped,
    };

    let nothing_drawn = Rendered {
      shapes: Vec::new(),
      room: Size {
        width: 0,
        height: 0,
      },
      touching: Vec::new(),
    };
    let frames = draw(
      &mut display,
      Frames {
        shown: Vec::new(),
        drawing: Vec::new(),
        bar: nothing_drawn,
      },
      &state,
      worn,
    )?;

    send(&FromGreeter::Ready).map_err(GreeterError::Sending)?;
    let running = Running {
      devices,
      display,
      frames,
      state,
      standing,
      from_window,
    };

    drive(running, host, worn, stdin.as_fd())
  }
}

fn drive(
  running: Running<'_>,
  host: &mut Host<impl bar::GreeterBar>,
  worn: Worn<'_>,
  stdin: BorrowedFd<'_>,
) -> Result<(), GreeterError> {
  let greeted = iterate((running, host), |(current, services)| {
      let Ok(step) = advance(current, worn, stdin, services);
      Ok(match step {
        Step::Again(next) => Step::Again((next, services)),
        Step::Halt(outcome) => Step::Halt(outcome),
      })
    });

    match greeted {
      Ok(outcome) => outcome,
      Err(Endless) => Ok(()),
    }
}

fn advance<'a>(
  running: Running<'a>,
  worn: Worn<'_>,
  stdin: BorrowedFd<'_>,
  host: &mut Host<impl bar::GreeterBar>,
) -> Result<Step<Running<'a>, Result<(), GreeterError>>, Never> {
  let Running {
    mut devices,
    mut display,
    mut frames,
    state,
    standing,
    mut from_window,
  } = running;
  let Ok(patience) =
    console_operating_system::Effect::run(clock::until_the_minute_turns(), &mut host.clock);
  let Ok(buffered) = from_window.buffered();
  let wait = match buffered {
    Buffered::Ready => console_core_time::Duration::ZERO,
    Buffered::Empty => patience,
  };
  let woke = match console_operating_system::Effect::run(
    Devices::wait(Some(stdin), Some(wait)),
    &mut devices,
  ) {
    Ok(woke) => woke,
    Err(why) => return Ok(Step::Halt(Err(GreeterError::Waiting(why)))),
  };
  let Ok(panel) = display.size();
  let mut queue: Vec<Event<GreeterEvent>> = woke
    .presses
    .into_iter()
    .map(|press| Event::Custom(GreeterEvent::Pressed(press)))
    .collect();

  queue.extend(woke.touches.into_iter().map(|touch| {
    let Ok(heard) = to_event(panel, &frames.bar, touch);

    Event::Custom(heard)
  }));

  match (woke.also, buffered) {
    (Ready::Yes, _) | (_, Buffered::Ready) => match lines(&mut from_window) {
      Ok(lines) => queue.extend(
        lines
          .into_iter()
          .map(|line| Event::Custom(GreeterEvent::Received(line))),
      ),
      Err(why) => return Ok(Step::Halt(Err(why))),
    },
    (Ready::No, Buffered::Empty) => {}
  }

  let Ok((next_standing, readings)) =
    console_operating_system::Effect::run(bar::again(standing), &mut host.bar);

  queue.extend(readings.into_iter().map(Event::Custom));

  let shown = state.clone();

  let next = match handled(&mut host.bar, state, queue) {
    Ok(Handled::Going(updated)) => updated,
    Ok(Handled::Stopped(stopped)) => return Ok(Step::Halt(stopped)),
    Err(why) => return Ok(Step::Halt(Err(why))),
  };

  match Equality::from(next == shown) {
    Equality::Equal => {}
    Equality::Unequal => match draw(&mut display, frames, &next, worn) {
      Ok(drawn) => frames = drawn,
      Err(why) => return Ok(Step::Halt(Err(why))),
    },
  }

  Ok(Step::Again(Running {
    devices,
    display,
    frames,
    state: next,
    standing: next_standing,
    from_window,
  }))
}

fn send(message: &FromGreeter) -> io::Result<()> {
  let Ok(line) = line_from_greeter(message);
  let mut out = io::stdout().lock();
  out.write_all(line.as_bytes())?;
  out.flush()
}

fn handled(
  provider: &mut impl bar::GreeterBar,
  state: GreeterState,
  events: Vec<Event<GreeterEvent>>,
) -> Result<Handled, GreeterError> {
  let unanswered = state.clone();
  let ended = iterate((state, events, provider), |(state_2, events_2, service)| {
    let mut state_3 = state_2;
    let mut later = Vec::new();

    for event in events_2 {
      let Ok(Transition {
        state: next,
        effects,
      }) = Greeter::transition(state_3, event);

      state_3 = next;

      for effect in effects {
        match effect {
          Effect::Custom(GreeterEffect::Send(message)) => {
            match send(&message) {
              Ok(()) => {}
              Err(why) => return Ok(Step::Halt(Err(GreeterError::Sending(why)))),
            }
          }
          Effect::Custom(GreeterEffect::Bar(asked)) => {
            let Ok(heard) =
              console_operating_system::Effect::run(bar::carried(asked), service);

            later.extend(heard.into_iter().map(Event::Custom));
          }
          Effect::Stop(Exit::Success) => return Ok(Step::Halt(Ok(Handled::Stopped(Ok(()))))),
          Effect::Stop(Exit::Failure(why)) => {
            return Ok(Step::Halt(Ok(Handled::Stopped(Err(
              GreeterError::Stopped(why),
            )))));
          }
          Effect::Run(_)
          | Effect::Stream(_)
          | Effect::Fork(_)
          | Effect::Interrupt(_)
          | Effect::Prompt(_)
          | Effect::Spawn(_)
          | Effect::Subscribe(_)
          | Effect::Unsubscribe(_)
          | Effect::Write(_)
          | Effect::Notify(_)
          | Effect::Print(_) => {}
        }
      }
    }

    Ok(match later.len() {
      0 => Step::Halt(Ok(Handled::Going(state_3))),
      1.. => Step::Again((state_3, later, service)),
    })
  });

  match ended {
    Ok(ended_2) => ended_2,
    Err(Endless) => Ok(Handled::Going(unanswered)),
  }
}

fn to_event(panel: Size<u32>, bar: &Rendered, touch: ScreenTouch) -> Result<GreeterEvent, Never> {
  let Ok(canvas) = drawn_at(panel);
  let room = |share: Point<f64>| {
    let Ok(on_the_picture) = on_the_picture(panel, share);
    let Ok(room) = in_the_room(canvas, on_the_picture);

    room
  };

  Ok(match touch {
    ScreenTouch::Down(share) => {
      let Ok(on_the_picture) = on_the_picture(panel, share);
      let Ok(point) = on_the_bar(canvas, on_the_picture);
      let Ok(tapped) = bar.on(point);

      match tapped {
        Some(action) => GreeterEvent::Bar(LockScreenBarEvent::Tapped(action)),
        None => GreeterEvent::Touched(Touch::Down(room(share))),
      }
    }
    ScreenTouch::Moved(share) => GreeterEvent::Touched(Touch::Moved(room(share))),
    ScreenTouch::Up => GreeterEvent::Touched(Touch::Up),
  })
}

fn lines(from_window: &mut Reader<io::StdinLock<'_>>) -> Result<Vec<ToGreeter>, GreeterError> {
  let mut received = Vec::new();

  for _part in 0..32 {
    match from_window.read() {
      Ok(Some(line)) => {
        let Ok(message) = to_greeter(&line);
        received.extend(message);
      }
      Ok(None) => {}
      Err(fault) => {
        return Err(match fault.kind().cmp(&io::ErrorKind::UnexpectedEof) {
          ::core::cmp::Ordering::Equal => GreeterError::WindowGone,
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
            GreeterError::Receiving(fault)
          }
        });
      }
    }

    let Ok(buffered) = from_window.buffered();

    match buffered {
      Buffered::Empty => break,
      Buffered::Ready => {}
    }
  }

  Ok(received)
}

fn draw(
  display: &mut Display,
  frames: Frames,
  state: &GreeterState,
  worn: Worn<'_>,
) -> Result<Frames, GreeterError> {
  let Ok(panel) = display.size();
  let Ok(canvas) = drawn_at(panel);
  let Frames {
    shown,
    drawing,
    bar: _,
  } = frames;
  let Ok(painted) = painted(drawing, state, worn, canvas);
  let RenderedFrame { pixels, bar } = painted.map_err(GreeterError::Drawing)?;
  let Ok(band) = changed(&shown, &pixels, canvas);

  match band {
    Some(rows) => {
      let Ok(Mapping { bytes, pitch }) = display.mapped();
      laid_into(&pixels, panel, rows, bytes, pitch).map_err(GreeterError::DisplayLayout)?;
    }
    None => {}
  }

  Ok(Frames {
    shown: pixels,
    drawing: shown,
    bar,
  })
}
