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
use console_device_palette::{spent, spent_with};
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::process::ExitCode;

use console_core_arguments::{Command, Operands, Presence, read};
use console_core_color::palette::{ThemeSettings, Wearing, WearingError};
use console_core_geometry::{Point, Size};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_state_machine::{MultiEffectMachine, Transition};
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
use console_login_window::way_in::{FELL, THEME};
use console_operating_system::input::LocalInput;
use console_operating_system::input::devices::{Devices, Ready};
use console_program_contract::Exit;
use console_application_status_bar::clock::{self, Standing};
use console_application_status_bar::lock_screen::LockScreenBarEvent;
use console_application_status_bar::showing::{self, Rendered};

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
  Stopped,
}

console_core_failures::failure! {
  enum GreeterError {
    Palette(why: WearingError) => "{why}",
    Display(why: Unshown) => "{why}",
    Watching(why: io::Error) => "cannot watch the pad: {why}",
    Waiting(why: io::Error) => "cannot wait for a press: {why}",
    WindowGone => "the login window went away",
    Receiving(why: io::Error) => "cannot hear the login window: {why}",
    Sending(why: io::Error) => "the login window did not hear: {why}",
    Drawing(why: Cannot) => "{why}",
    DisplayLayout(why: console_core_pixel_buffers::RowLayoutError) =>
      "cannot copy the login frame to the panel ({why:?})",
    Stopped(why: String) => "{why}",
  }
}

const COMMAND: Command = Command {
  name: "login-greeter",
  about: "the pattern screen the login window puts up before a desktop",
  flags: &[FELL, THEME],
  operands: Operands::None,
};

struct Host<B> {
  palette: LocalPalette,
  theme: Option<ThemeSettings>,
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
  let Ok(written) = line.value(THEME);
  let Ok(theme) = written.map(ThemeSettings::read).transpose();

  let Ok(opening) = main_opening(fell);
  use console_operating_system::Effect;

  let host = Host {
    palette: LocalPalette,
    theme,
    input: LocalInput,
    clock: clock::LocalClock,
    bar: bar::LocalBar,
    display: Display::open,
  };
  let ended = run(&opening).provide(host).run(&mut ());

  match ended {
    Ok(()) => ExitCode::SUCCESS,
    Err(why) => {
      eprintln!("login-greeter: {why}");

      ExitCode::FAILURE
    }
  }
}

fn main_opening(fell: Presence) -> Result<Status, Never> {
  Ok(match fell {
    Presence::Present => Status::Fell,
    Presence::Absent => Status::Waiting,
  })
}

fn worn(
  palette: &mut impl console_device_palette::Sources,
  theme: Option<&ThemeSettings>,
) -> Result<(Wearing, showing::Wearing), WearingError> {
  let selected = match theme {
    Some(settings) => console_operating_system::Effect::run(spent_with(settings), palette),
    None => console_operating_system::Effect::run(spent(), palette),
  };
  let spent = selected?;
  let ring = Wearing::out_of(&spent)?;
  let bar = showing::Wearing::out_of(&spent)?;

  Ok((ring, bar))
}

#[must_use = "this effect does nothing until it is run"]
fn run<B: bar::GreeterBar>(
  opening: &Status,
) -> impl console_operating_system::Effect<(), GreeterError, Host<B>> {
  move |host: &mut Host<B>| {
    let (ring, bar) =
      worn(&mut host.palette, host.theme.as_ref()).map_err(GreeterError::Palette)?;
    let worn = Worn {
      ring: &ring,
      bar: &bar,
    };
    start(host, opening, worn)
  }
}

fn start(
  host: &mut Host<impl bar::GreeterBar>,
  opening: &Status,
  worn: Worn<'_>,
) -> Result<(), GreeterError> {
  let stdin = io::stdin();
  let (mut display, devices, from_window) = open_devices(host, &stdin)?;
  let Ok(standing) = console_operating_system::Effect::run(clock::current(), &mut host.clock);

  let opened = opening_state(&mut host.bar, opening)?;
  let state = match opened {
    Handled::Going(ready) => ready,
    Handled::Stopped => return Ok(()),
  };

  let frames = first_frame(&mut display, &state, worn)?;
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

fn opening_state(
  provider: &mut impl bar::GreeterBar,
  opening: &Status,
) -> Result<Handled, GreeterError> {
  let Ok(Transition { state, effects: _ }) = Greeter::initial_transition(opening, None);
  let Ok(read_out) = console_operating_system::Effect::run(bar::read_all(), provider);
  handled(provider, state, read_out)
}

fn open_devices(
  host: &mut Host<impl bar::GreeterBar>,
  stdin: &io::Stdin,
) -> Result<(Display, Devices, Reader<io::StdinLock<'static>>), GreeterError> {
  let display = (host.display)().map_err(GreeterError::Display)?;
  let devices = console_operating_system::Effect::run(Devices::open(), &mut host.input)
    .map_err(GreeterError::Watching)?;
  let from_window = Reader::new(stdin.lock(), REPLY_BYTES).map_err(GreeterError::Receiving)?;
  Ok((display, devices, from_window))
}

fn first_frame(
  display: &mut Display,
  state: &GreeterState,
  worn: Worn<'_>,
) -> Result<Frames, GreeterError> {
  let empty = Frames {
    shown: Vec::new(),
    drawing: Vec::new(),
    bar: Rendered {
      shapes: Vec::new(),
      room: Size {
        width: 0,
        height: 0,
      },
      touching: Vec::new(),
    },
  };
  let frames = draw(display, empty, state, worn)?;
  send(&FromGreeter::Ready).map_err(GreeterError::Sending)?;
  Ok(frames)
}

fn drive(
  running: Running<'_>,
  host: &mut Host<impl bar::GreeterBar>,
  worn: Worn<'_>,
  stdin: BorrowedFd<'_>,
) -> Result<(), GreeterError> {
  let greeted = iterate((running, host), |(current, services)| {
    Ok(match current.advance(worn, stdin, services) {
      Ok(Step::Again(next)) => Step::Again((next, services)),
      Ok(Step::Halt(())) => Step::Halt(Ok(())),
      Err(fault) => Step::Halt(Err(fault)),
    })
  });

  match greeted {
    Ok(outcome) => outcome,
    Err(Endless) => Ok(()),
  }
}

impl Running<'_> {
  fn advance(
    mut self,
    worn: Worn<'_>,
    stdin: BorrowedFd<'_>,
    host: &mut Host<impl bar::GreeterBar>,
  ) -> Result<Step<Self, ()>, GreeterError> {
    let events = self.events(stdin, host)?;
    let shown = self.state.clone();
    let outcome = handled(&mut host.bar, self.state, events)?;
    let state = match outcome {
      Handled::Going(updated) => updated,
      Handled::Stopped => return Ok(Step::Halt(())),
    };
    let next = Self { state, ..self };
    next.repaint_if_changed(&shown, worn).map(Step::Again)
  }

  fn repaint_if_changed(
    mut self,
    shown: &GreeterState,
    worn: Worn<'_>,
  ) -> Result<Self, GreeterError> {
    match Equality::from(&self.state == shown) {
      Equality::Equal => {}
      Equality::Unequal => {
        let frames = draw(&mut self.display, self.frames, &self.state, worn)?;
        self.frames = frames;
      }
    }

    Ok(self)
  }

  fn events(
    &mut self,
    stdin: BorrowedFd<'_>,
    host: &mut Host<impl bar::GreeterBar>,
  ) -> Result<Vec<GreeterEvent>, GreeterError> {
    let Ok(patience) =
      console_operating_system::Effect::run(clock::until_the_minute_turns(), &mut host.clock);
    let Ok(buffered) = self.from_window.buffered();
    let wait = match buffered {
      Buffered::Ready => console_core_time::Duration::ZERO,
      Buffered::Empty => patience,
    };
    let woke = console_operating_system::Effect::run(
      Devices::wait(Some(stdin), Some(wait)),
      &mut self.devices,
    )
    .map_err(GreeterError::Waiting)?;
    let Ok(panel) = self.display.size();
    let mut queue: Vec<GreeterEvent> = woke
      .presses
      .into_iter()
      .map(|press| GreeterEvent::Pressed(press))
      .collect();
    queue.extend(woke.touches.into_iter().map(|touch| {
      let Ok(heard) = to_event(panel, &self.frames.bar, touch);
      heard
    }));

    let replies = self.replies(woke.also, buffered)?;
    queue.extend(replies.into_iter().map(|line| GreeterEvent::Received(line)));
    let Ok((standing, readings)) =
      console_operating_system::Effect::run(bar::again(self.standing), &mut host.bar);
    self.standing = standing;
    queue.extend(readings);
    Ok(queue)
  }

  fn replies(
    &mut self,
    ready: Ready,
    buffered: Buffered,
  ) -> Result<Vec<ToGreeter>, GreeterError> {
    match (ready, buffered) {
      (Ready::Yes, _) | (_, Buffered::Ready) => lines(&mut self.from_window),
      (Ready::No, Buffered::Empty) => Ok(Vec::new()),
    }
  }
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
  events: Vec<GreeterEvent>,
) -> Result<Handled, GreeterError> {
  let unanswered = state.clone();
  let ended = iterate((state, events, provider), |(current, pending, service)| {
    Ok(match handle_batch(service, current, pending) {
      Ok(Step::Again((next, later))) => Step::Again((next, later, service)),
      Ok(Step::Halt(outcome)) => Step::Halt(Ok(outcome)),
      Err(fault) => Step::Halt(Err(fault)),
    })
  });

  match ended {
    Ok(outcome) => outcome,
    Err(Endless) => Ok(Handled::Going(unanswered)),
  }
}

fn handle_batch(
  provider: &mut impl bar::GreeterBar,
  mut state: GreeterState,
  events: Vec<GreeterEvent>,
) -> Result<Step<(GreeterState, Vec<GreeterEvent>), Handled>, GreeterError> {
  let mut later = Vec::new();

  for event in events {
    let Ok(transition) = Greeter::transition(state, event);
    state = transition.state;
    let progress = carry_effects(provider, transition.effects, &mut later)?;

    match progress {
      Step::Again(()) => {}
      Step::Halt(()) => return Ok(Step::Halt(Handled::Stopped)),
    }
  }

  next_batch(state, later)
}

fn next_batch(
  state: GreeterState,
  later: Vec<GreeterEvent>,
) -> Result<Step<(GreeterState, Vec<GreeterEvent>), Handled>, GreeterError> {
  Ok(match later.len() {
    0 => Step::Halt(Handled::Going(state)),
    1.. => Step::Again((state, later)),
  })
}

fn carry_effects(
  provider: &mut impl bar::GreeterBar,
  effects: Vec<GreeterEffect>,
  later: &mut Vec<GreeterEvent>,
) -> Result<Step<(), ()>, GreeterError> {
  for effect in effects {
    match effect {
      GreeterEffect::Stop(exit) => return stopped(exit),
      GreeterEffect::Send(message) => send(&message).map_err(GreeterError::Sending)?,
      GreeterEffect::Bar(asked) => {
        let Ok(heard) = console_operating_system::Effect::run(bar::carried(asked), provider);
        later.extend(heard);
      }
    }
  }

  Ok(Step::Again(()))
}

fn stopped(exit: Exit) -> Result<Step<(), ()>, GreeterError> {
  match exit {
    Exit::Success => Ok(Step::Halt(())),
    Exit::Failure(why) => Err(GreeterError::Stopped(why)),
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
    let buffered = lines_for_part(from_window, &mut received)?;

    match buffered {
      Buffered::Empty => break,
      Buffered::Ready => {}
    }
  }

  Ok(received)
}

fn lines_for_part(
  from_window: &mut Reader<io::StdinLock<'_>>,
  received: &mut Vec<ToGreeter>,
) -> Result<Buffered, GreeterError> {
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
  Ok(buffered)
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

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_color::palette::Appearance;
  use console_device_palette::{Installation, Sources};

  #[test]
  fn a_stop_ends_the_batch_before_later_effects_run() {
    let effects = vec![
      GreeterEffect::Stop(Exit::Success),
      GreeterEffect::Stop(Exit::Failure("too late".to_owned())),
    ];
    let progress = carry_effects(&mut bar::LocalBar, effects, &mut Vec::new());
    assert!(matches!(progress, Ok(Step::Halt(()))));

    let failure = vec![GreeterEffect::Stop(Exit::Failure("closed".to_owned()))];
    assert!(matches!(
      carry_effects(&mut bar::LocalBar, failure, &mut Vec::new()),
      Err(GreeterError::Stopped(why)) if why == "closed"
    ));
  }

  struct GreeterAccount;

  impl Sources for GreeterAccount {
    fn installed(&mut self, _: Installation) -> Result<Option<String>, WearingError> {
      Ok(Some(
        include_str!("../../../../files/usr/local/lib/console/palette.sh").to_owned(),
      ))
    }

    fn configured(&mut self) -> Result<Option<ThemeSettings>, Never> {
      Ok(None)
    }

    fn save(&mut self, _: &ThemeSettings) -> io::Result<()> {
      Err(io::Error::from(io::ErrorKind::PermissionDenied))
    }

    fn desktop(&mut self) -> Result<Appearance, Never> {
      Ok(Appearance::default())
    }
  }

  #[test]
  fn the_login_ring_and_bar_use_the_persons_theme_and_overrides()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(saved) = ThemeSettings::read("Forest\npink=123456\n");
    let Ok(serialized) = saved.serialize();
    let words = [
      THEME.spelling.to_owned(),
      serialized,
      FELL.spelling.to_owned(),
    ];
    let line = read(&COMMAND, &words).map_err(|_| "invalid greeter arguments")?;
    let Ok(written) = line.value(THEME);
    let Ok(theme) = written.map(ThemeSettings::read).transpose();
    let (ring, bar) = worn(&mut GreeterAccount, theme.as_ref())?;
    let (default, _) = worn(&mut GreeterAccount, None)?;
    let expected = console_device_palette::bundled_with(&saved)?;
    assert_ne!(ring.night, default.night);
    let expected_ring = Wearing::out_of(&expected)?;
    assert_eq!(ring, expected_ring);
    assert_eq!(bar.night, ring.night);
    assert_eq!(bar.pink, ring.pink);
    Ok(())
  }
}
