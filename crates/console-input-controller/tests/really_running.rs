//! The same daemon, against devices the kernel really made.
//!
//! The test VM supplies its own writable /dev/uinput. These checks fail when
//! the daemon cannot find the emulated devices or publish its virtual pointer.

use console_core_arithmetic::WithinLimitsAdd;
mod live;
mod workspace;

use console_core_time::Duration;
use console_operating_system::input::{Device, LocalInput, run_shared};

use console_core_geometry::Point;
use console_input_event_devices::{AbsoluteAxisCode, EventType, KeyCode, RelativeAxisCode};
use console_input_gamepad::go::DragSeconds;

use live::{Failure, READS, required};

#[test]
#[ignore = "run just test e2e-live in a disposable NixOS VM"]
fn the_daemon_finds_all_three_devices() -> Result<(), Failure> {
  let running = required()?;
  let Ok(said) = running.said();

  for wanted in READS {
    assert!(
      said.contains(wanted),
      "it did not say it had found the {wanted}: {said}"
    );
  }

  Ok(())
}

#[test]
#[ignore = "run just test e2e-live in a disposable NixOS VM"]
fn the_right_stick_really_turns_a_wheel() -> Result<(), Failure> {
  let mut running = required()?;

  let Ok(go) = running.go();
  go.thumbstick("right-stick", Point { x: 0.0, y: -1.0 })?;
  let turned = running.total(
    (EventType::RELATIVE, RelativeAxisCode::REL_WHEEL.0),
    Duration::from_secs(1),
  )?;

  let Ok(steered) = running.go();
  steered.center("right-stick")?;

  assert!(turned > 0, "the wheel did not turn");

  Ok(())
}

#[test]
#[ignore = "run just test e2e-live in a disposable NixOS VM"]
fn a_finger_on_the_pad_really_moves_a_pointer() -> Result<(), Failure> {
  let mut running = required()?;
  let Ok(go) = running.go();
  let Ok(()) = go.drag(
    Point { x: 200, y: 300 },
    Point { x: 500, y: 300 },
    6,
    DragSeconds(0.12),
  );
  let events = running.events(Duration::from_millis(400))?;
  let mut across = 0_i32;

  for event in events {
    match event.kind {
      EventType::RELATIVE => match RelativeAxisCode(event.code) {
        RelativeAxisCode::REL_X => across = across.within_limits_add(event.value),
        RelativeAxisCode::REL_Y => {}
        axis => {
          return Err(Failure::from(format!(
            "a drag unexpectedly changed {axis:?}"
          )));
        }
      },
      EventType(_) => {}
    }
  }

  assert!(across > 0, "the pointer did not move");

  Ok(())
}

#[test]
#[ignore = "run just test e2e-live in a disposable NixOS VM"]
fn a_tap_is_really_a_click() -> Result<(), Failure> {
  let mut running = required()?;
  let Ok(go) = running.go();
  let Ok(()) = go.tap(Point { x: 500, y: 500 });
  let events = running.events(Duration::from_millis(400))?;
  let clicked: Vec<(u16, i32)> = events
    .iter()
    .flat_map(|event| match event.kind {
      EventType::KEY => Some((event.code, event.value)),
      EventType(_) => None,
    })
    .collect();

  assert_eq!(
    clicked,
    [(KeyCode::BTN_LEFT.0, 1), (KeyCode::BTN_LEFT.0, 0)]
  );

  Ok(())
}

#[test]
#[ignore = "run just test e2e-live in a disposable NixOS VM"]
fn a_shoulder_really_reaches_the_compositor() -> Result<(), Failure> {
  let mut running = required()?;

  let Ok(go) = running.go();
  go.press("r1")?;
  let ran = running.ran()?;

  assert_eq!(
    ran,
    [["hyprctl", "dispatch", r#"hl.dsp.focus({workspace = "+1"})"#]]
  );

  Ok(())
}

#[test]
#[ignore = "run just test e2e-live in a disposable NixOS VM"]
fn a_paddle_really_opens_the_menu() -> Result<(), Failure> {
  let mut running = required()?;

  let Ok(go) = running.go();
  go.press("left-paddle-top")?;
  let names = running.names()?;

  assert_eq!(names, ["launcher"]);

  Ok(())
}

#[test]
#[ignore = "run just test e2e-live in a disposable NixOS VM"]
fn the_emulator_publishes_what_the_capture_says() -> Result<(), Failure> {
  let running = required()?;
  let Ok(every) = LocalInput::run(Device::every());
  let pad = every
    .into_iter()
    .find_map(|device| match device.name.as_deref() {
      Some("Microsoft X-Box One Elite 2 pad") => Some(device),
      Some(_) | None => None,
    })
    .ok_or("a pad")?;
  let axes = run_shared(Device::absolute(), &pad)?;
  let stick = axes
    .into_iter()
    .find_map(|(code, axis)| match code {
      AbsoluteAxisCode::ABS_RX => Some(axis),
      AbsoluteAxisCode(_) => None,
    })
    .ok_or("a right stick")?;

  assert_eq!((stick.minimum, stick.maximum), (-32768, 32767));
  assert_eq!(
    pad.physical_path, None,
    "a pad with a physical location is a real one"
  );

  drop(running);

  Ok(())
}
