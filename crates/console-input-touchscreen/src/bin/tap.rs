//! Put a finger down on the screen, at a place on the picture.  For the checks.
//! Everything else this desktop can be asked to do can be asked with a button
//! -- InputPlumber publishes the pad and a check presses it over D-Bus -- and a
//! touch is the one thing nothing could send, so it was the one thing no check
//! ever asked. That is not a small gap: a surface can be on the screen, at the
//! right size, on the right layer, drawing the right thing, and answer no
//! finger at all, and every question that is not a finger answers yes.  Which
//! is what happened to the bar. The home screen asked the compositor for the
//! keyboard exclusively, an exclusive layer is handed every touch on the screen
//! wherever it lands, and so every tap on the bar went to the home screen.
//! Nothing was broken about the bar and nothing about the bar could be asked to
//! find that out.  It makes a touchscreen of its own rather than driving the
//! real one, because the real one is glass and there is no one holding the
//! machine. The ranges are the panel's own, which is what the real digitizer
//! reports in, so the compositor turns what this says exactly as it turns what
//! that says -- `console_device_screen::Screen::on_the_panel` is the arithmetic, and
//! it is the same arithmetic either way round. The screen it turns by is the
//! one the compositor is showing, never the one `hyprland.lua` seeds: a device
//! turned upright at another size once had every tap on the bar's left end
//! land on the bell at its right, and every pull from the top edge drawn
//! sideways across the middle.  The device used to be made here
//! by hand: /dev/uinput opened as a file, the ioctl request numbers derived at
//! compile time, `input_event` packed into twenty-four bytes and written. All
//! of that was already in the tree. `console_input_gamepad::uinput` builds the
//! emulator's pad through `console-input-event-devices`, the daemon publishes
//! its wheel through it, and so does this. Two answers to how this machine
//! makes an input device is one more than it can keep true:
//! a kernel that changed what a multi-touch device has to declare would be
//! found by one of them and not the other. This is the one that was written
//! twice, so this is the one that stopped.
//!     console-tap ACROSS DOWN
//!
//! Where ACROSS and DOWN are a place on the picture, in the size the desktop
//! is laid out in -- the numbers `hyprctl layers` answers in, and the numbers
//! anything drawing a surface thinks in.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use std::process::ExitCode;

use console_input_event_devices::{
  AbsoluteAxisCode, BusType, EventType, InputEvent, KeyCode, PropType,
};
use console_operating_system::input::LocalInput;
use console_operating_system::input::{AbsInfo, InputId, Setup, Unmade, VirtualDevice};

use console_core_arguments::{
  Command, Flag, Operands, Presence, Reason, Takes, ValidationError, run_main,
};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_device_screen::{LocalCompositor, here};
use console_operating_system_waiting::Effect;
use console_operating_system_waiting::clock::{Clock, LiveClock};

const DOWN_FOR: console_core_time::Duration = console_core_time::Duration::from_millis(120);

const NOTICED: console_core_time::Duration = console_core_time::Duration::from_millis(1200);

const BETWEEN: console_core_time::Duration = console_core_time::Duration::from_millis(30);

const SWIPE: Flag = Flag {
  spelling: "--swipe",
  takes: Takes::None,
  about: "draw one finger from the first place to the second rather than tapping each",
};

const COMMAND: Command = Command {
  name: "console-tap",
  about: "put a finger down on the screen at each place on the picture",
  flags: &[SWIPE],
  operands: Operands::Any("ACROSS DOWN"),
};

const PLACE: [&str; 2] = ["ACROSS", "DOWN"];

const STEPS: i64 = 12;

const STEP: console_core_time::Duration = console_core_time::Duration::from_millis(16);

#[derive(Debug, PartialEq, Eq)]
enum Gesture {
  Taps {
    first: Point<u32>,
    rest: Vec<Point<u32>>,
  },
  Swipe {
    from: Point<u32>,
    to: Point<u32>,
  },
}

fn main() -> ExitCode {
  let said: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = run_main(&COMMAND, &said, asked, |gesture| {
    LiveClock::run(run(gesture))
  });

  code
}

#[derive(Debug)]
enum Untouched {
  Unasked(console_compositor::HyprctlError),
  NoScreen,
  OffScreen(Point<u32>, Size<u32>),
  Unbuilt(Unmade),
  Unwritten(std::io::Error),
}

impl std::fmt::Display for Untouched {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Untouched::Unasked(fault) => write!(
        to,
        "the compositor was not asked where the screen is: {fault}"
      ),
      Untouched::NoScreen => write!(to, "the compositor answered with no screen to touch"),
      Untouched::OffScreen(at, room) => write!(
        to,
        "({}, {}) is not on a {}x{} screen",
        at.x, at.y, room.width, room.height
      ),
      Untouched::Unbuilt(fault) => write!(to, "the touchscreen would not be made: {fault}"),
      Untouched::Unwritten(fault) => write!(to, "writing the touch: {fault}"),
    }
  }
}

impl std::error::Error for Untouched {}

impl From<console_compositor::HyprctlError> for Untouched {
  fn from(fault: console_compositor::HyprctlError) -> Self {
    Untouched::Unasked(fault)
  }
}

fn asked(said: &[String]) -> Result<Gesture, ValidationError> {
  let line = console_core_arguments::read(&COMMAND, said)?;
  let Ok(words) = line.operands();
  let Ok(swiping) = line.presence(SWIPE);
  let numbers: Result<Vec<u32>, Reason> = words
    .chunks(2)
    .flat_map(|pair| pair.iter().zip(PLACE))
    .map(|(word, of)| {
      word
        .parse::<u32>()
        .map_err(|_not_a_number| Reason::InvalidValue {
          of,
          value: word.clone(),
        })
    })
    .collect();
  let decided = numbers.and_then(|values| Gesture::parse(swiping, &values));

  decided.map_err(|reason| {
    let Ok(refusal) = line.refusal(reason);

    refusal
  })
}

impl Gesture {
  fn parse(swipe: Presence, values: &[u32]) -> Result<Self, Reason> {
    let (pairs, leftover) = values.as_chunks::<2>();

    match leftover {
      [] => {}
      [_, ..] => {
        return Err(Reason::MissingOperands(
          PLACE.iter().skip(1).copied().collect(),
        ));
      }
    }

    let mut places = pairs.iter().map(|[across, down]| Point {
      x: *across,
      y: *down,
    });
    let first = places
      .next()
      .ok_or_else(|| Reason::MissingOperands(PLACE.to_vec()))?;

    match swipe {
      Presence::Present => Self::swipe(first, places),
      Presence::Absent => Ok(Self::Taps {
        first,
        rest: places.collect(),
      }),
    }
  }

  fn swipe(from: Point<u32>, mut rest: impl Iterator<Item = Point<u32>>) -> Result<Self, Reason> {
    let to = rest
      .next()
      .ok_or_else(|| Reason::MissingOperands(PLACE.to_vec()))?;

    match rest.next() {
      Some(extra) => Err(Reason::ExtraArgument(format!("{} {}", extra.x, extra.y))),
      None => Ok(Self::Swipe { from, to }),
    }
  }

  fn project(self, screen: &console_device_screen::Screen) -> Result<Self, Untouched> {
    let convert = |point| on_the_panel(point, screen);

    match self {
      Self::Swipe { from, to } => {
        let start = convert(from)?;
        let end = convert(to)?;
        Ok(Self::Swipe {
          from: start,
          to: end,
        })
      }
      Self::Taps { first, rest } => {
        let start = convert(first)?;
        rest
          .into_iter()
          .map(convert)
          .collect::<Result<Vec<_>, _>>()
          .map(|others| Self::Taps {
            first: start,
            rest: others,
          })
      }
    }
  }

  fn perform(self, finger: &mut Touch, clock: &mut impl Clock) -> Result<(), Untouched> {
    match self {
      Self::Swipe { from, to } => finger.swept(from, to, clock),
      Self::Taps { first, rest } => {
        for spot in std::iter::once(first).chain(rest) {
          finger.at(spot, clock)?;
          let Ok(()) = clock.pause(BETWEEN);
        }

        Ok(())
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn run<Dependency: Clock>(gesture: Gesture) -> impl Effect<(), Untouched, Dependency> {
  move |clock: &mut Dependency| {
    let shown = LocalCompositor::run(here())?;
    let screen = shown.ok_or(Untouched::NoScreen)?;
    let spots = gesture.project(&screen)?;
    let mut finger = Touch::new(screen.mode)?;
    let Ok(()) = clock.pause(NOTICED);
    spots.perform(&mut finger, clock)?;
    let Ok(()) = clock.pause(DOWN_FOR);
    Ok(())
  }
}

fn on_the_panel(
  at: Point<u32>,
  screen: &console_device_screen::Screen,
) -> Result<Point<u32>, Untouched> {
  let Ok(room) = screen.logical();

  let position = console_device_screen::logical_position(at, room)
    .map_err(|outside| Untouched::OffScreen(outside.at, outside.room))?;
  let Ok(spot) = screen.on_the_panel(position);
  Ok(spot)
}

const HELD: i32 = 1;
const LIFTED: i32 = -1;

const SLOTS: i32 = 9;

const IDS: i32 = 65535;

const TOUCHING: i32 = 1;
const GONE: i32 = 0;

struct Touch {
  device: VirtualDevice,
}

impl Touch {
  fn new(mode: Size<u32>) -> Result<Touch, Untouched> {
    let Ok(wide) = fitted(mode.width);
    let Ok(tall) = fitted(mode.height);
    let reaching = |maximum: i32| AbsInfo {
      maximum,
      ..AbsInfo::default()
    };
    let setup = Setup {
      name: "console-tap".to_string(),
      id: InputId {
        bus: BusType::BUS_USB,
        vendor: 1,
        product: 1,
        version: 1,
      },
      keys: vec![KeyCode::BTN_TOUCH],
      properties: vec![PropType::DIRECT],
      absolute_axes: vec![
        (AbsoluteAxisCode::ABS_X, reaching(wide)),
        (AbsoluteAxisCode::ABS_Y, reaching(tall)),
        (AbsoluteAxisCode::ABS_MT_POSITION_X, reaching(wide)),
        (AbsoluteAxisCode::ABS_MT_POSITION_Y, reaching(tall)),
        (AbsoluteAxisCode::ABS_MT_SLOT, reaching(SLOTS)),
        (AbsoluteAxisCode::ABS_MT_TRACKING_ID, reaching(IDS)),
      ],
      ..Setup::default()
    };
    let device = LocalInput::run(VirtualDevice::create(&setup)).map_err(Untouched::Unbuilt)?;

    Ok(Touch { device })
  }

  fn at(&mut self, spot: Point<u32>, clock: &mut impl Clock) -> Result<(), Untouched> {
    let Ok(across) = fitted::<u32, i32>(spot.x);
    let Ok(down) = fitted::<u32, i32>(spot.y);

    let Ok(slot) = axis_event(AbsoluteAxisCode::ABS_MT_SLOT, 0);
    let Ok(held) = axis_event(AbsoluteAxisCode::ABS_MT_TRACKING_ID, HELD);
    let Ok(finger_across) = axis_event(AbsoluteAxisCode::ABS_MT_POSITION_X, across);
    let Ok(finger_down) = axis_event(AbsoluteAxisCode::ABS_MT_POSITION_Y, down);
    let Ok(pointer_across) = axis_event(AbsoluteAxisCode::ABS_X, across);
    let Ok(pointer_down) = axis_event(AbsoluteAxisCode::ABS_Y, down);
    let Ok(touching) = touch_event(TOUCHING);

    self.say(&[
      slot,
      held,
      finger_across,
      finger_down,
      pointer_across,
      pointer_down,
      touching,
    ])?;

    let Ok(()) = clock.pause(DOWN_FOR);

    let Ok(lifted) = axis_event(AbsoluteAxisCode::ABS_MT_TRACKING_ID, LIFTED);
    let Ok(gone) = touch_event(GONE);

    self.say(&[lifted, gone])?;

    Ok(())
  }

  fn swept(
    &mut self,
    from: Point<u32>,
    to: Point<u32>,
    clock: &mut impl Clock,
  ) -> Result<(), Untouched> {
    let Ok(from_across) = fitted::<u32, i64>(from.x);
    let Ok(from_down) = fitted::<u32, i64>(from.y);
    let Ok(to_across) = fitted::<u32, i64>(to.x);
    let Ok(to_down) = fitted::<u32, i64>(to.y);
    let Ok(start_x) = fitted::<i64, i32>(from_across);
    let Ok(start_y) = fitted::<i64, i32>(from_down);

    let Ok(slot) = axis_event(AbsoluteAxisCode::ABS_MT_SLOT, 0);
    let Ok(held) = axis_event(AbsoluteAxisCode::ABS_MT_TRACKING_ID, HELD);
    let Ok(first_finger_x) = axis_event(AbsoluteAxisCode::ABS_MT_POSITION_X, start_x);
    let Ok(first_finger_y) = axis_event(AbsoluteAxisCode::ABS_MT_POSITION_Y, start_y);
    let Ok(first_pointer_x) = axis_event(AbsoluteAxisCode::ABS_X, start_x);
    let Ok(first_pointer_y) = axis_event(AbsoluteAxisCode::ABS_Y, start_y);
    let Ok(touching) = touch_event(TOUCHING);

    self.say(&[
      slot,
      held,
      first_finger_x,
      first_finger_y,
      first_pointer_x,
      first_pointer_y,
      touching,
    ])?;

    for step in 1..=STEPS {
      let along = |start: i64, end: i64| {
        start.within_limits_add(
          end
            .within_limits_subtract(start)
            .within_limits_multiply(step)
            .within_limits_divide(STEPS),
        )
      };
      let Ok(across) = fitted::<i64, i32>(along(from_across, to_across));
      let Ok(down) = fitted::<i64, i32>(along(from_down, to_down));

      let Ok(()) = clock.pause(STEP);

      let Ok(finger_across) = axis_event(AbsoluteAxisCode::ABS_MT_POSITION_X, across);
      let Ok(finger_down) = axis_event(AbsoluteAxisCode::ABS_MT_POSITION_Y, down);
      let Ok(pointer_across) = axis_event(AbsoluteAxisCode::ABS_X, across);
      let Ok(pointer_down) = axis_event(AbsoluteAxisCode::ABS_Y, down);

      self.say(&[finger_across, finger_down, pointer_across, pointer_down])?;
    }

    let Ok(lifted) = axis_event(AbsoluteAxisCode::ABS_MT_TRACKING_ID, LIFTED);
    let Ok(gone) = touch_event(GONE);

    self.say(&[lifted, gone])?;

    Ok(())
  }

  fn say(&mut self, frame: &[InputEvent]) -> Result<(), Untouched> {
    console_operating_system::Effect::run(VirtualDevice::emit(frame), &mut self.device)
      .map_err(Untouched::Unwritten)
  }
}

fn axis_event(axis: AbsoluteAxisCode, to: i32) -> Result<InputEvent, Never> {
  Ok(InputEvent {
    kind: EventType::ABSOLUTE,
    code: axis.0,
    value: to,
  })
}

fn touch_event(how: i32) -> Result<InputEvent, Never> {
  Ok(InputEvent {
    kind: EventType::KEY,
    code: KeyCode::BTN_TOUCH.0,
    value: how,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_swipe_requires_exactly_two_complete_points() {
    let points = [1, 2, 3, 4];
    let from = Point { x: 1, y: 2 };
    let to = Point { x: 3, y: 4 };
    assert!(matches!(
      Gesture::parse(Presence::Present, &[1, 2]),
      Err(Reason::MissingOperands(_))
    ));
    assert!(matches!(
      Gesture::parse(Presence::Present, &[1, 2, 3]),
      Err(Reason::MissingOperands(_))
    ));
    assert!(matches!(
      Gesture::parse(Presence::Present, &[1, 2, 3, 4, 5, 6]),
      Err(Reason::ExtraArgument(_))
    ));
    assert_eq!(
      Gesture::parse(Presence::Present, &points),
      Ok(Gesture::Swipe { from, to })
    );
    assert_eq!(
      Gesture::parse(Presence::Absent, &points),
      Ok(Gesture::Taps {
        first: from,
        rest: vec![to]
      })
    );
  }
}
