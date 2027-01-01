//! Put the pointer somewhere on the screen, at a place on the picture.
//!
//!     console-point [--in NAMESPACE] ACROSS DOWN [--click] [--scroll NOTCHES] [--drag ACROSS DOWN ...]
//!  Where ACROSS and DOWN are a place on the picture, in the size the desktop
//! is laid out in -- the numbers `hyprctl layers` answers in and the numbers
//! anything drawing a surface thinks in. How big that is, is asked of the
//! compositor rather than read out of the tree: the density is a setting
//! someone can change while the desktop is running, and a place measured
//! against the size the screen used to be lands somewhere else entirely.
//! `--in` says the place is inside a surface instead, measured from its corner:
//! `--in settings-panel 40 60` is forty across and sixty down from wherever the
//! compositor has put that panel, once it has put it anywhere: a surface that
//! is not up yet is waited for rather than guessed at, which is what the
//! seconds of sleep in front of every press in the nested desktop used to be. The corner is asked for here, in the session
//! being pointed at, at the moment of the press -- which is the whole reason it
//! is a word on this command line rather than arithmetic in a check. A check
//! that measured the corner first would be pointing at where the panel was, and
//! a check that guessed it would be pressing a place no one drew. Both of those
//! go green just as readily as the right answer does.  The two questions are
//! asked of the same walk `console_device_visibility` already makes for "is this up", so
//! a surface this can be measured against is exactly a surface the rest of the
//! desktop agrees is on the screen.  It asks the compositor for a pointer of
//! its own rather than making one out of uinput, and `console_input_pointer`
//! says why. What that buys is the nested desktop: the emulator is a compositor
//! inside a window on this machine, a uinput mouse would move the laptop's
//! pointer and never the one in the picture, and a pointer asked for over the
//! socket is inside the picture where the checks are looking. So the same
//! command presses the device and presses the emulator, and a check that could
//! only be written for one of them can now be written for both.  The pointer
//! stays where it is put. The virtual pointer goes when this program does, and
//! the compositor keeps the cursor where the last motion left it, so a
//! screenshot taken seconds later still has the pointer standing on whatever
//! this stood it on.

use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::process::ExitCode;

use console_compositor::LocalCompositor;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_input_pointer::{
  COMMAND, Measured, PointerAction, Request, Unsaid, Where, approach, from_the_corner,
  on_the_screen, request,
};
use console_operating_system::wayland::pointer::{self, Button};
use console_operating_system_waiting::clock::{Clock, LiveClock};
use console_operating_system_waiting::{Effect, Schedule, until_some};

const LOGICAL_PIXELS_PER_NOTCH: u32 = 15;

const STEP: Duration = Duration::from_millis(60);

const PRESSED: Duration = Duration::from_millis(80);

const HELD: Duration = Duration::from_millis(400);

const APPEARING: Duration = Duration::from_secs(10);

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let asked = match console_core_arguments::read(&COMMAND, &words).and_then(|line| request(&line))
  {
    Ok(asked) => asked,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };

  match LiveClock::run(run(asked)) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("console-point: {fault}");

      ExitCode::FAILURE
    }
  }
}

console_core_failures::failure! {
  #[derive(Debug)]
  enum Unpointed {
    Unsaid(fault: Unsaid) => "{fault}",
    Undeclared(fault: console_device_screen::Undeclared) => "{fault}",
    Onscreen(fault: console_device_visibility::Error) => "{fault}",
    NotUp(namespace: String) =>
      "nothing called {namespace} is on the screen, so there is no corner to measure from",
    PastTheSurface(at: Point<u32>, room: Size<u32>, namespace: String) =>
      ("({}, {}) is past the {}x{} of {namespace}", at.x, at.y, room.width, room.height),
    OffTheScreen(at: Point<u32>, room: Size<u32>) =>
      ("({}, {}) is not on a {}x{} screen", at.x, at.y, room.width, room.height),
    Wayland(fault: pointer::Error) => "{fault}",
  }
}

impl std::error::Error for Unpointed {}

impl From<Unsaid> for Unpointed {
  fn from(fault: Unsaid) -> Self {
    Unpointed::Unsaid(fault)
  }
}

impl From<console_device_screen::Undeclared> for Unpointed {
  fn from(fault: console_device_screen::Undeclared) -> Self {
    Unpointed::Undeclared(fault)
  }
}

impl From<console_device_visibility::Error> for Unpointed {
  fn from(fault: console_device_visibility::Error) -> Self {
    Unpointed::Onscreen(fault)
  }
}

impl From<pointer::Error> for Unpointed {
  fn from(fault: pointer::Error) -> Self {
    Self::Wayland(fault)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn run<Dependency: Clock>(asked: Request) -> impl Effect<(), Unpointed, Dependency> {
  move |clock: &mut Dependency| point(asked, clock)
}

fn point(asked: Request, clock: &mut impl Clock) -> Result<(), Unpointed> {
  let at = to_screen_point(asked.at, &asked.measured)?;

  let pointer = Pointer::new(clock)?;
  pointer.position(at, clock)?;
  pointer.perform(asked.does, &asked.measured, clock)?;
  let Ok(()) = clock.pause(HELD);
  Ok(())
}

fn to_screen_point(at: Point<u32>, measured: &Measured) -> Result<Point<u32>, Unpointed> {
  match measured {
    Measured::FromTheScreen => Ok(at),
    Measured::FromTheCorner(namespace) => in_the_surface(at, namespace),
  }
}

fn in_the_surface(at: Point<u32>, namespace: &str) -> Result<Point<u32>, Unpointed> {
  let Ok(patience) = Schedule::of(APPEARING);
  let Ok(_up) = console_operating_system_waiting::clock::LiveClock::run(until_some(patience, || {
    Ok(match LocalCompositor::run(console_device_visibility::screens()) {
      Ok(screens) => {
        let Ok(drawn) = console_device_visibility::layer_state(&screens, namespace);

        drawn
      }
      Err(_not_answering_yet) => None,
    })
  }));

  let standing = in_the_surface_standing(namespace)?;

  let Ok(wide) = fitted::<i64, u32>(standing.width);
  let Ok(tall) = fitted::<i64, u32>(standing.height);
  let Ok(inside) = on_the_screen(
    at,
    Size {
      width: wide,
      height: tall,
    },
  );

  match inside {
    Where::OnTheScreen => {}
    Where::OffIt => {
      return Err(Unpointed::PastTheSurface(
        at,
        Size {
          width: wide,
          height: tall,
        },
        namespace.to_string(),
      ));
    }
  }

  from_the_corner(
    at,
    Point {
      x: standing.x,
      y: standing.y,
    },
  )
  .map_err(Unpointed::Unsaid)
}

fn in_the_surface_standing(namespace: &str) -> Result<console_compositor::Frame, Unpointed> {
  let screens = LocalCompositor::run(console_device_visibility::screens())?;
  let Ok(drawn) = console_device_visibility::layer_state(&screens, namespace);

  drawn.ok_or_else(|| Unpointed::NotUp(namespace.to_string()))
}

struct Pointer {
  device: pointer::Pointer,
  room: Size<u32>,
  since: Duration,
}

impl Pointer {
  fn new(clock: &impl Clock) -> Result<Pointer, Unpointed> {
    let device =
      console_operating_system::wayland::LocalWayland::run(pointer::Pointer::connect())?;
    let Ok(logical_size) = device.logical_size();
    let room = match logical_size {
      Some(room) => room,
      None => {
        let screen = console_device_screen::from_hyprland_config()?;
        let Ok(logical) = screen.logical();

        logical
      }
    };

    let Ok(since) = clock.elapsed();
    Ok(Pointer {
      device,
      room,
      since,
    })
  }

  fn now(&self, clock: &impl Clock) -> Result<u32, Never> {
    let Ok(elapsed) = clock.elapsed();
    fitted(elapsed.within_limits_subtract(self.since).as_millis())
  }

  fn position(&self, at: Point<u32>, clock: &mut impl Clock) -> Result<(), Unpointed> {
    let Ok(standing) = on_the_screen(at, self.room);

    match standing {
      Where::OnTheScreen => {}
      Where::OffIt => return Err(Unpointed::OffTheScreen(at, self.room)),
    }

    let Ok(from) = approach(at, self.room);
    self.to(from, clock)?;
    let Ok(()) = clock.pause(STEP);
    self.to(at, clock)
  }

  fn perform(
    &self,
    action: PointerAction,
    measured: &Measured,
    clock: &mut impl Clock,
  ) -> Result<(), Unpointed> {
    match action {
      PointerAction::None => Ok(()),
      PointerAction::Click => self.click(clock),
      PointerAction::Scroll(notches) => self.scroll(notches, clock),
      PointerAction::Drag(through) => {
        let places = through
          .into_iter()
          .map(|place| to_screen_point(place, measured))
          .collect::<Result<Vec<_>, _>>()?;
        self.drag(&places, clock)
      }
    }
  }

  fn to(&self, at: Point<u32>, clock: &impl Clock) -> Result<(), Unpointed> {
    let Ok(now) = self.now(clock);

    self.device.move_to(now, at, self.room)?;
    Ok(())
  }

  fn click(&self, clock: &mut impl Clock) -> Result<(), Unpointed> {
    self.button(Button::Pressed, clock)?;
    let Ok(()) = clock.pause(PRESSED);

    self.button(Button::Released, clock)
  }

  fn button(&self, state: Button, clock: &impl Clock) -> Result<(), Unpointed> {
    let Ok(now) = self.now(clock);

    self.device.button(now, state)?;
    Ok(())
  }

  fn drag(&self, through: &[Point<u32>], clock: &mut impl Clock) -> Result<(), Unpointed> {
    self.button(Button::Pressed, clock)?;

    for place in through {
      let Ok(()) = clock.pause(STEP);

      self.to(*place, clock)?;
    }

    let Ok(()) = clock.pause(PRESSED);

    self.button(Button::Released, clock)
  }

  fn scroll(&self, notches: i32, clock: &impl Clock) -> Result<(), Unpointed> {
    let Ok(now) = self.now(clock);
    self.device.scroll(
      now,
      pointer::ScrollMotion {
        steps: notches,
        logical_pixels_per_step: LOGICAL_PIXELS_PER_NOTCH,
      },
    )?;
    Ok(())
  }
}
