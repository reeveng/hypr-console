//! An indirect finger contact moves the pointer relative to its first report.
//! Normally use the single pointer axes. During a two-finger click-drag the
//! primary contact can be a stationary thumb, so use the moving slot instead.
//! Start a fresh baseline when the second finger lands. Wait for all fingers
//! to lift after scrolling because the reporting finger can change.

use super::{Capabilities, Change, Control, Report};
use console_compositor_core::input::{Axis, Press, Scroll};
use console_core_arithmetic::{WithinLimitsSubtract, checked_in};
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_schema::{Identity, Schema};
use console_core_time::{Duration, ElapsedTime};
use console_input_event_devices::{AbsoluteAxisCode, EventType, InputEvent, KeyCode, PropType};
use console_operating_system::input::{Device, Effect};
use std::collections::BTreeSet;

const TAP_LIMIT: Duration = Duration::from_millis(250);
const TAP_TRAVEL: f64 = 4.0;
const SETTLE: Duration = Duration::from_millis(45);
const DRAG_INTERVAL: Duration = Duration::from_millis(180);
const PRIMARY: Control = Control::Button(KeyCode::BTN_LEFT.0);

pub(super) fn recognize(
  properties: &[PropType],
  keys: &[KeyCode],
  axes: &[AbsoluteAxisCode],
) -> Result<Option<Capabilities>, Never> {
  let Ok(pointer) = Identity::SCHEMA
    .first_in(properties, &PropType::POINTER)
    .run(&mut ());
  let Ok(direct) = Identity::SCHEMA
    .first_in(properties, &PropType::DIRECT)
    .run(&mut ());
  let Ok(finger) = Identity::SCHEMA
    .first_in(keys, &KeyCode::BTN_TOOL_FINGER)
    .run(&mut ());
  let Ok(touch) = Identity::SCHEMA
    .first_in(keys, &KeyCode::BTN_TOUCH)
    .run(&mut ());
  let Ok(x) = Identity::SCHEMA
    .first_in(axes, &AbsoluteAxisCode::ABS_X)
    .run(&mut ());
  let Ok(y) = Identity::SCHEMA
    .first_in(axes, &AbsoluteAxisCode::ABS_Y)
    .run(&mut ());

  let required = pointer.zip(finger).zip(touch).zip(x).zip(y);

  Ok(match (direct, required) {
    (None, Some(_)) => Some(Capabilities::Touchpad),
    (Some(_), Some(_) | None) | (None, None) => None,
  })
}

#[derive(Clone, Copy)]
pub(super) struct Units(pub(super) Point<f64>);

impl Default for Units {
  fn default() -> Self {
    Self(Point { x: 1.0, y: 1.0 })
  }
}

impl Units {
  #[doc = "Normalize to 16 counts/mm and bound the effect of inaccurate device metadata."]
  fn scale(resolution: i32) -> Result<f64, Never> {
    Ok(match resolution {
      1.. => (16.0 / f64::from(resolution)).clamp(0.125, 4.0),
      _ => 1.0,
    })
  }
}

#[derive(Default)]
pub(super) struct Touchpad {
  pub(super) units: Units,
  at: Point<Option<i32>>,
  contact: Option<Press>,
  tracking: Tracking,
  tap_drag: TapDrag,
  fingers: Option<Fingers>,
  selected: i32,
  /// BTN_TOOL_* reports up to five fingers. Ignore higher slot numbers and
  /// fall back to ABS_X/Y on devices without usable slot motion.
  slots: [Slot; 5],
}

#[derive(Default)]
enum TapDrag {
  #[default]
  Idle,
  Ready(Duration),
  Held,
}

impl TapDrag {
  #[doc = "A physical press takes ownership of a synthetic hold until physical release."]
  fn update(
    &mut self,
    now: Duration,
    contact: Option<Press>,
    fingers: Option<&Fingers>,
    held: &BTreeSet<Control>,
    report: &mut Report,
  ) -> Result<(), Never> {
    let Ok(button) = primary_change(report);

    match button {
      Some(_) => {
        *self = Self::Idle;
        return Ok(());
      }
      None => {}
    }

    match (&*self, contact) {
      (Self::Held, Some(Press::Up)) => {
        report.changes.push(Change {
          control: PRIMARY,
          press: Press::Up,
        });
        *self = Self::Idle;
      }
      (Self::Ready(last), Some(Press::Down)) => {
        let delay = now.time_since_or_zero(*last);
        *self = match (
          checked_in(delay, ..DRAG_INTERVAL),
          held.first(),
          fingers,
          report.changes.as_slice(),
        ) {
          (Ok(_), None, None, []) => {
            report.changes.push(Change {
              control: PRIMARY,
              press: Press::Down,
            });
            Self::Held
          }
          _ => Self::Idle,
        };
      }
      (Self::Idle, _)
      | (Self::Held, None | Some(Press::Down))
      | (Self::Ready(_), None | Some(Press::Up)) => {}
    }

    Ok(())
  }
}

#[derive(Default)]
enum Tracking {
  #[default]
  Idle,
  Single(Stroke),
  Dragging(Stroke),
  Scrolling {
    previous: Point<Option<i32>>,
    axis: Option<Axis>,
  },
  UntilLift,
}

#[derive(Default)]
struct Slot {
  at: Point<Option<i32>>,
  previous: Point<Option<i32>>,
}

impl Slot {
  fn motion(&mut self) -> Result<Point<i32>, Never> {
    let previous = std::mem::replace(&mut self.previous, self.at);
    let Ok(x) = delta(self.at.x, previous.x);
    let Ok(y) = delta(self.at.y, previous.y);
    Ok(Point { x, y })
  }
}

enum Fingers {
  One,
  Two,
  Other,
}

struct Stroke {
  previous: Point<Option<i32>>,
  tap: Option<Duration>,
  units: Units,
}

impl Touchpad {
  pub(super) fn calibrate(&mut self, device: &Device) -> Result<(), Never> {
    let axes = match Device::absolute().run(&mut &*device) {
      Ok(axes) => axes,
      Err(fault) => {
        console_core_logging::debug!("touchpad resolution unavailable: {fault}");
        return Ok(());
      }
    };

    for (axis, info) in axes {
      let Ok(scale) = Units::scale(info.resolution);

      match axis {
        AbsoluteAxisCode::ABS_X => {
          self.units.0.x = scale;
          self.at.x = Some(info.value);
        }
        AbsoluteAxisCode::ABS_Y => {
          self.units.0.y = scale;
          self.at.y = Some(info.value);
        }
        _ => {}
      }
    }
    Ok(())
  }

  pub(super) fn release(&mut self) -> Result<Option<Scroll>, Never> {
    let Ok(stop) = self.stop();
    *self = Self {
      units: self.units,
      ..Self::default()
    };
    Ok(stop)
  }

  pub(super) fn reset_motion_if_inactive(
    &self,
    motion: &mut super::motion::Motion,
  ) -> Result<(), Never> {
    match self.tracking {
      Tracking::Single(_) | Tracking::Dragging(_) => {}
      Tracking::Idle | Tracking::UntilLift | Tracking::Scrolling { .. } => {
        *motion = super::motion::Motion::default();
      }
    }
    Ok(())
  }

  pub(super) fn observe(&mut self, event: InputEvent) -> Result<(), Never> {
    match event.kind {
      EventType::ABSOLUTE => self.position(AbsoluteAxisCode(event.code), event.value),
      EventType::KEY => self.key(KeyCode(event.code), event.value),
      _ => Ok(()),
    }
  }

  fn position(&mut self, axis: AbsoluteAxisCode, value: i32) -> Result<(), Never> {
    match axis {
      AbsoluteAxisCode::ABS_X => self.at.x = Some(value),
      AbsoluteAxisCode::ABS_Y => self.at.y = Some(value),
      AbsoluteAxisCode::ABS_MT_SLOT => self.selected = value,
      AbsoluteAxisCode::ABS_MT_TRACKING_ID
      | AbsoluteAxisCode::ABS_MT_POSITION_X
      | AbsoluteAxisCode::ABS_MT_POSITION_Y => {
        let selected = match u16::try_from(self.selected) {
          Ok(selected) => selected,
          Err(_invalid_slot) => return Ok(()),
        };
        let Ok(position) = console_core_number_conversion::index(selected);
        let slot = match self.slots.get_mut(position) {
          Some(slot) => slot,
          None => return Ok(()),
        };

        match axis {
          AbsoluteAxisCode::ABS_MT_TRACKING_ID => *slot = Slot::default(),
          AbsoluteAxisCode::ABS_MT_POSITION_X => slot.at.x = Some(value),
          AbsoluteAxisCode::ABS_MT_POSITION_Y => slot.at.y = Some(value),
          _ => {}
        }
      }
      _ => {}
    }

    Ok(())
  }

  fn key(&mut self, key: KeyCode, value: i32) -> Result<(), Never> {
    match (key, value) {
      (KeyCode::BTN_TOUCH, 1) => self.contact = Some(Press::Down),
      (KeyCode::BTN_TOUCH, 0) => self.contact = Some(Press::Up),
      (KeyCode::BTN_TOOL_DOUBLETAP, 1) => self.fingers = Some(Fingers::Two),
      (KeyCode::BTN_TOOL_DOUBLETAP, 0) => self.fingers = Some(Fingers::One),
      (
        KeyCode::BTN_TOOL_TRIPLETAP | KeyCode::BTN_TOOL_QUADTAP | KeyCode::BTN_TOOL_QUINTTAP,
        1,
      ) => {
        self.fingers = Some(Fingers::Other);
      }
      _ => {}
    }

    Ok(())
  }

  pub(super) fn finish(
    &mut self,
    now: Duration,
    held: &BTreeSet<Control>,
    report: &mut Report,
  ) -> Result<(), Never> {
    let contact = self.contact.take();
    let Ok(()) = self
      .tap_drag
      .update(now, contact, self.fingers.as_ref(), held, report);

    if let Some(Press::Up) = contact {
      let Ok(stop) = self.stop();
      report.finger = stop;
      let tap_drag = match &self.tracking {
        Tracking::Single(stroke) => {
          let Ok(next) = stroke.finish_tap(now, report);
          next
        }
        Tracking::Idle
        | Tracking::Dragging(_)
        | Tracking::Scrolling { .. }
        | Tracking::UntilLift => TapDrag::Idle,
      };
      *self = Self {
        tap_drag,
        at: self.at,
        units: self.units,
        selected: self.selected,
        ..Self::default()
      };
      return Ok(());
    }

    let Ok(movement) = self.slot_motion();
    let Ok(click) = left_button(held, report);
    let fingers = self.fingers.take();

    match (fingers, &self.tracking, click, contact) {
      (Some(Fingers::Two), Tracking::Single(_) | Tracking::Idle, Press::Down, _)
      | (None, Tracking::Scrolling { .. }, Press::Down, _) => {
        let Ok(stop) = self.stop();
        report.finger = stop;
        self.tracking = Tracking::Dragging(Stroke::drag(self.at, self.units));
        return Ok(());
      }
      (Some(Fingers::One), Tracking::Dragging(_), Press::Down, _) => {
        self.tracking = Tracking::Single(Stroke::drag(self.at, self.units));
        return Ok(());
      }
      (None, Tracking::Dragging(_), Press::Up, _) => self.tracking = Tracking::UntilLift,
      (Some(Fingers::Two), Tracking::Single(_) | Tracking::Idle, Press::Up, _) => {
        self.tracking = Tracking::Scrolling {
          previous: self.at,
          axis: None,
        };
      }
      (Some(_), _, _, _) => {
        let Ok(stop) = self.stop();
        report.finger = stop;
        self.tracking = Tracking::UntilLift;
      }
      (None, Tracking::Idle, _, Some(Press::Down)) => {
        self.tracking = Tracking::Single(Stroke {
          previous: self.at,
          tap: Some(now),
          units: self.units,
        });
      }
      (None, _, _, _) => {}
    }

    match &mut self.tracking {
      Tracking::Single(stroke) => stroke.update(self.at, now, held, report),
      Tracking::Dragging(stroke) => match movement {
        Point { x: 0, y: 0 } => stroke.update(self.at, now, held, report),
        Point { x, y } => {
          stroke.previous = self.at;
          stroke.move_by(x, y, report)
        }
      },
      Tracking::Scrolling { previous, axis } => {
        scroll(self.at, previous, axis, self.units, report)
      }
      Tracking::Idle | Tracking::UntilLift => Ok(()),
    }
  }

  fn slot_motion(&mut self) -> Result<Point<i32>, Never> {
    let mut movement = Point::<i32>::default();
    let mut longest = 0.0;

    for slot in &mut self.slots {
      let Ok(motion) = slot.motion();
      let horizontal = f64::from(motion.x).abs() * self.units.0.x;
      let vertical = f64::from(motion.y).abs() * self.units.0.y;
      let distance = horizontal.max(vertical);

      match checked_in(
        distance,
        (
          std::ops::Bound::Excluded(longest),
          std::ops::Bound::Included(MAX_STEP),
        ),
      ) {
        Ok(step) => {
          movement = motion;
          longest = step;
        }
        Err(_shorter_or_discontinuous) => {}
      }
    }

    Ok(movement)
  }

  pub(super) fn stop(&self) -> Result<Option<Scroll>, Never> {
    Ok(match self.tracking {
      Tracking::Scrolling {
        axis: Some(axis), ..
      } => Some(Scroll::FingerStop(axis)),
      _ => None,
    })
  }
}

fn primary_change(report: &Report) -> Result<Option<Press>, Never> {
  Ok(
    report
      .changes
      .iter()
      .rev()
      .find_map(|change| match change.control {
        PRIMARY => Some(change.press),
        Control::Button(_) | Control::Key(_) => None,
      }),
  )
}

fn left_button(held: &BTreeSet<Control>, report: &Report) -> Result<Press, Never> {
  let Ok(change) = primary_change(report);

  Ok(match (change, held.get(&PRIMARY)) {
    (Some(press), _) => press,
    (None, Some(_)) => Press::Down,
    (None, None) => Press::Up,
  })
}

/// Reject discontinuities when the pad changes the finger supplying ABS_X/Y.
/// Rebase on the new coordinates so the next drag report remains relative.
const MAX_STEP: f64 = 96.0;

fn scroll(
  at: Point<Option<i32>>,
  previous: &mut Point<Option<i32>>,
  axis: &mut Option<Axis>,
  units: Units,
  report: &mut Report,
) -> Result<(), Never> {
  let Ok(x) = delta(at.x, previous.x);
  let Ok(y) = delta(at.y, previous.y);
  let horizontal = f64::from(x) * units.0.x;
  let vertical = f64::from(y) * units.0.y;
  let step = horizontal.abs().max(vertical.abs());
  match (checked_in(step, ..=MAX_STEP), report.changes.as_slice()) {
    (Ok(0.0..=2.0), []) if axis.is_none() => return Ok(()),
    (Ok(_), []) => {}
    (Err(_), _) | (Ok(_), [_, ..]) => {
      *previous = at;
      return Ok(());
    }
  }

  *previous = at;
  let selected = *axis.get_or_insert(match horizontal.abs().total_cmp(&vertical.abs()) {
    std::cmp::Ordering::Greater => Axis::Horizontal,
    std::cmp::Ordering::Equal | std::cmp::Ordering::Less => Axis::Vertical,
  });
  let distance = match selected {
    Axis::Horizontal => horizontal,
    Axis::Vertical => vertical,
  };

  match distance {
    0.0 => {}
    _ => {
      report.finger = Some(Scroll::Finger {
        axis: selected,
        distance,
      })
    }
  }

  Ok(())
}

impl Stroke {
  fn drag(previous: Point<Option<i32>>, units: Units) -> Self {
    Self {
      previous,
      tap: None,
      units,
    }
  }

  #[doc = "Anchor taps so small settling movements do not change the click target."]
  fn update(
    &mut self,
    at: Point<Option<i32>>,
    now: Duration,
    held: &BTreeSet<Control>,
    report: &mut Report,
  ) -> Result<(), Never> {
    let Ok(x) = delta(at.x, self.previous.x);
    let Ok(y) = delta(at.y, self.previous.y);

    let elapsed = self.tap.map(|start| now.time_since_or_zero(start));
    let distance = (f64::from(x) * self.units.0.x).hypot(f64::from(y) * self.units.0.y);
    let settling = elapsed.map(|age| checked_in(age, ..SETTLE));

    match (
      settling,
      held.first(),
      report.changes.as_slice(),
      checked_in(distance, ..TAP_TRAVEL),
    ) {
      (Some(Ok(_)), None, [], Ok(_)) | (Some(Err(_)), None, [], Ok(0.0)) => {
        self.previous.x = self.previous.x.or(at.x);
        self.previous.y = self.previous.y.or(at.y);
        return Ok(());
      }
      _ => {}
    }

    self.tap = None;
    self.previous = at;
    self.move_by(x, y, report)
  }

  fn move_by(&self, x: i32, y: i32, report: &mut Report) -> Result<(), Never> {
    let horizontal = f64::from(x).abs() * self.units.0.x;
    let vertical = f64::from(y).abs() * self.units.0.y;

    match (
      checked_in(horizontal.max(vertical), ..=MAX_STEP),
      report.changes.as_slice(),
    ) {
      (Ok(_), []) => report.motion = Point { x, y },
      (Err(_), _) | (Ok(_), [_, ..]) => {}
    }

    Ok(())
  }

  fn finish_tap(&self, now: Duration, report: &mut Report) -> Result<TapDrag, Never> {
    let tap = self
      .tap
      .map(|start| checked_in(now.time_since_or_zero(start), ..TAP_LIMIT));

    match (tap, report.changes.as_slice()) {
      (Some(Ok(_)), []) => {
        report
          .changes
          .extend([Press::Down, Press::Up].map(|press| Change {
            control: PRIMARY,
            press,
          }));
        Ok(TapDrag::Ready(now))
      }
      (Some(Err(_)) | None, _) | (Some(Ok(_)), [_, ..]) => Ok(TapDrag::Idle),
    }
  }
}

fn delta(current: Option<i32>, previous: Option<i32>) -> Result<i32, Never> {
  Ok(match current.zip(previous) {
    Some((end, start)) => end.within_limits_subtract(start),
    None => 0,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::input::Reports;
  use console_input_event_devices::SynchronizationCode;

  use Sample::{Axis, Key};

  const DOWN: Sample = Key(KeyCode::BTN_TOUCH, 1);
  const UP: Sample = Key(KeyCode::BTN_TOUCH, 0);
  const LEFT: Sample = Key(KeyCode::BTN_LEFT, 1);
  const LOST: InputEvent = InputEvent {
    code: SynchronizationCode::SYN_DROPPED.0,
    ..InputEvent::REPORT
  };

  #[derive(Debug)]
  struct MissingReport;

  #[derive(Clone, Copy)]
  enum Sample {
    Key(KeyCode, i32),
    Axis(AbsoluteAxisCode, i32),
  }

  impl Sample {
    fn event(self) -> Result<InputEvent, Never> {
      let (kind, code, value) = match self {
        Key(key, value) => (EventType::KEY, key.0, value),
        Axis(axis, value) => (EventType::ABSOLUTE, axis.0, value),
      };

      Ok(InputEvent { kind, code, value })
    }
  }

  fn frame(
    reports: &mut Reports,
    milliseconds: u64,
    events: &[Sample],
  ) -> Result<Report, MissingReport> {
    let now = Duration::from_millis(milliseconds);

    for event in events {
      let Ok(sample) = event.event();
      let Ok(partial) = reports.advance(sample, now);
      assert!(matches!(partial, None));
    }

    let Ok(report) = reports.advance(InputEvent::REPORT, now);
    report.ok_or(MissingReport)
  }

  #[test]
  fn only_indirect_finger_devices_with_both_axes_are_touchpads() {
    let axes = [AbsoluteAxisCode::ABS_X, AbsoluteAxisCode::ABS_Y];
    let finger = [
      KeyCode::BTN_TOOL_FINGER,
      KeyCode::BTN_TOUCH,
      KeyCode::BTN_LEFT,
    ];
    let pad = [PropType::POINTER, PropType::BUTTONPAD];
    assert!(matches!(
      recognize(&pad, &finger, &axes),
      Ok(Some(Capabilities::Touchpad))
    ));

    for properties in [
      [].as_slice(),
      &[PropType::DIRECT],
      &[PropType::POINTER, PropType::DIRECT],
    ] {
      assert!(matches!(recognize(properties, &finger, &axes), Ok(None)));
    }

    assert!(matches!(
      recognize(&pad, &[KeyCode::BTN_TOUCH], &axes),
      Ok(None)
    ));
    assert!(matches!(
      recognize(&pad, &finger, &[AbsoluteAxisCode::ABS_X]),
      Ok(None)
    ));
  }

  #[test]
  fn strokes_are_relative_and_never_repeat_slot_motion() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let first = frame(
      &mut pad,
      0,
      &[
        Axis(AbsoluteAxisCode::ABS_X, 400),
        DOWN,
        Axis(AbsoluteAxisCode::ABS_Y, 531),
      ],
    )?;
    assert_eq!(first.motion, Point::default());
    let moved = frame(
      &mut pad,
      10,
      &[
        Axis(AbsoluteAxisCode::ABS_MT_POSITION_X, 430),
        Axis(AbsoluteAxisCode::ABS_X, 430),
        Axis(AbsoluteAxisCode::ABS_Y, 510),
      ],
    )?;
    assert_eq!(moved.motion, Point { x: 30, y: -21 });
    let across = frame(&mut pad, 20, &[Axis(AbsoluteAxisCode::ABS_X, 437)])?;
    assert_eq!(across.motion, Point { x: 7, y: 0 });
    let lifted = frame(&mut pad, 50, &[UP])?;
    assert_eq!(lifted.changes, []);
    Ok(())
  }

  #[test]
  fn fine_adjustments_and_mouse_reports_keep_their_raw_distance() -> Result<(), MissingReport> {
    use console_input_event_devices::RelativeAxisCode;

    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let _start = frame(&mut pad, 0, &[DOWN, Axis(AbsoluteAxisCode::ABS_X, 18)])?;
    let fine = frame(&mut pad, 60, &[Axis(AbsoluteAxisCode::ABS_X, 16)])?;
    assert_eq!(fine.motion, Point { x: -2, y: 0 });
    let Ok(mut mouse) = Reports::new(Capabilities::Pointer);
    let motion = InputEvent {
      kind: EventType::RELATIVE,
      code: RelativeAxisCode::REL_X.0,
      value: 30,
    };
    let Ok(partial) = mouse.advance(motion, Duration::ZERO);
    assert!(matches!(partial, None));
    let moved = frame(&mut mouse, 10, &[])?;
    assert_eq!(moved.motion, Point { x: 30, y: 0 });
    Ok(())
  }

  #[test]
  fn a_fresh_stroke_starts_with_a_new_origin_and_can_tap() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let _start = frame(&mut pad, 0, &[DOWN, Axis(AbsoluteAxisCode::ABS_Y, 531)])?;
    let _lift = frame(&mut pad, 50, &[UP])?;
    let again = frame(&mut pad, 260, &[DOWN, Axis(AbsoluteAxisCode::ABS_Y, 70)])?;
    assert_eq!(again.motion, Point::default());
    let tap = frame(&mut pad, 280, &[UP])?;
    let click = [Press::Down, Press::Up].map(|press| Change {
      control: Control::Button(KeyCode::BTN_LEFT.0),
      press,
    });
    assert_eq!(tap.changes, click);
    assert_eq!(pad.held.first(), None);
    Ok(())
  }

  #[test]
  fn tap_jitter_does_not_move_the_click_or_become_a_drag() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let x = AbsoluteAxisCode::ABS_X;
    let _start = frame(&mut pad, 0, &[DOWN, Axis(x, 100)])?;
    for (ms, at) in [(8, 102), (16, 98), (24, 103), (32, 99)] {
      let sample = frame(&mut pad, ms, &[Axis(x, at)])?;
      assert_eq!(sample.motion, Point::default());
    }
    let tap = frame(&mut pad, 40, &[UP])?;
    assert_eq!(tap.changes.len(), 2);
    Ok(())
  }

  #[test]
  fn a_quick_second_touch_can_drag_and_loss_releases_it_once() -> Result<(), MissingReport> {
    for end in [UP.event(), Ok(LOST)] {
      let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
      let x = AbsoluteAxisCode::ABS_X;
      let _first = frame(&mut pad, 0, &[DOWN])?;
      let tap = frame(&mut pad, 60, &[UP])?;
      assert_eq!(tap.changes.len(), 2);
      let start = frame(&mut pad, 100, &[DOWN, Axis(x, 100)])?;
      assert_eq!(
        start.changes,
        [Change {
          control: PRIMARY,
          press: Press::Down
        }]
      );
      let moved = frame(&mut pad, 110, &[Axis(x, 103)])?;
      assert_eq!(moved.motion, Point { x: 3, y: 0 });
      let Ok(event) = end;
      let Ok(release) = pad.advance(event, Duration::from_millis(125));
      let released = match release {
        Some(lost) => lost,
        None => frame(&mut pad, 125, &[])?,
      };
      assert_eq!(
        released.changes,
        [Change {
          control: PRIMARY,
          press: Press::Up
        }]
      );
      let Ok(again) = pad.release();
      assert_eq!(again.changes, []);
    }
    Ok(())
  }

  #[test]
  fn physical_click_takes_over_a_tap_drag_without_an_extra_click() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let _first = frame(&mut pad, 0, &[DOWN])?;
    let _tap = frame(&mut pad, 50, &[UP])?;
    let _second = frame(&mut pad, 120, &[DOWN])?;
    let press = frame(&mut pad, 140, &[LEFT])?;
    assert_eq!(press.changes, []);
    let lift = frame(&mut pad, 150, &[UP])?;
    assert_eq!(lift.changes, []);
    let release = frame(&mut pad, 170, &[Key(KeyCode::BTN_LEFT, 0)])?;
    assert_eq!(
      release.changes,
      [Change {
        control: PRIMARY,
        press: Press::Up
      }]
    );
    Ok(())
  }

  #[test]
  fn physical_click_and_hold_cannot_trigger_a_tap() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let down = frame(&mut pad, 0, &[DOWN, LEFT])?;
    assert_eq!(down.changes.len(), 1);
    let released = frame(&mut pad, 10, &[Key(KeyCode::BTN_LEFT, 0)])?;
    assert_eq!(released.changes.len(), 1);
    let lifted = frame(&mut pad, 20, &[UP])?;
    assert_eq!(lifted.changes, []);
    let _start = frame(&mut pad, 30, &[DOWN])?;
    let hold = frame(&mut pad, 280, &[UP])?;
    assert_eq!(hold.changes, []);
    Ok(())
  }

  #[test]
  fn a_second_finger_cannot_jump_or_tap() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let _single = frame(&mut pad, 300, &[DOWN, Axis(AbsoluteAxisCode::ABS_X, 50)])?;
    let multi = frame(
      &mut pad,
      310,
      &[
        Key(KeyCode::BTN_TOOL_DOUBLETAP, 1),
        Axis(AbsoluteAxisCode::ABS_X, 500),
      ],
    )?;
    assert_eq!(multi.motion, Point::default());
    let end = frame(&mut pad, 340, &[UP])?;
    assert_eq!(end.changes, []);
    Ok(())
  }

  #[test]
  fn a_click_rebases_the_drag_even_when_the_pad_switches_contacts() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let x = AbsoluteAxisCode::ABS_X;
    let _start = frame(&mut pad, 0, &[DOWN, Axis(x, 45)])?;
    let pressed = frame(&mut pad, 8, &[Axis(x, 800), LEFT])?;
    assert_eq!(pressed.motion, Point::default());
    assert_eq!(pressed.changes.len(), 1);
    let drag = frame(&mut pad, 16, &[Axis(x, 806)])?;
    assert_eq!(drag.motion, Point { x: 6, y: 0 });
    let jump = frame(&mut pad, 24, &[Axis(x, 52)])?;
    assert_eq!(jump.motion, Point::default());
    let up = frame(&mut pad, 32, &[Axis(x, 2), Key(KeyCode::BTN_LEFT, 0), UP])?;
    assert_eq!(up.motion, Point::default());
    assert_eq!(up.changes.len(), 1);
    Ok(())
  }

  #[test]
  fn a_thumb_can_hold_the_click_while_the_other_finger_drags() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let two = KeyCode::BTN_TOOL_DOUBLETAP;
    let x = AbsoluteAxisCode::ABS_MT_POSITION_X;
    let _thumb = frame(
      &mut pad,
      0,
      &[DOWN, LEFT, Axis(AbsoluteAxisCode::ABS_X, 120)],
    )?;
    let start = frame(
      &mut pad,
      8,
      &[
        Key(two, 1),
        Axis(AbsoluteAxisCode::ABS_MT_SLOT, 1),
        Axis(AbsoluteAxisCode::ABS_MT_TRACKING_ID, 4),
        Axis(x, 700),
      ],
    )?;
    assert_eq!(start.motion, Point::default());
    let drag = frame(&mut pad, 16, &[Axis(x, 709)])?;
    assert_eq!(drag.motion, Point { x: 9, y: 0 });
    assert!(drag.finger.is_none());
    let lift = frame(
      &mut pad,
      24,
      &[Key(two, 0), Axis(AbsoluteAxisCode::ABS_X, 709)],
    )?;
    assert_eq!(lift.motion, Point::default());
    let more = frame(&mut pad, 32, &[Axis(AbsoluteAxisCode::ABS_X, 715)])?;
    assert_eq!(more.motion, Point { x: 6, y: 0 });
    let end = frame(&mut pad, 40, &[Key(KeyCode::BTN_LEFT, 0), UP])?;
    assert_eq!(end.changes.len(), 1);
    Ok(())
  }

  #[test]
  fn a_click_during_scroll_stops_the_axis_and_starts_a_drag() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let y = AbsoluteAxisCode::ABS_Y;
    let _start = frame(
      &mut pad,
      0,
      &[DOWN, Key(KeyCode::BTN_TOOL_DOUBLETAP, 1), Axis(y, 50)],
    )?;
    let _scroll = frame(&mut pad, 8, &[Axis(y, 60)])?;
    let pressed = frame(&mut pad, 16, &[LEFT, Axis(y, 500)])?;
    assert!(matches!(pressed.finger, Some(Scroll::FingerStop(_))));
    assert_eq!(pressed.motion, Point::default());
    let moved = frame(&mut pad, 24, &[Axis(y, 510)])?;
    assert_eq!(moved.motion, Point { x: 0, y: 10 });
    assert!(moved.finger.is_none());
    let _up = frame(&mut pad, 32, &[Key(KeyCode::BTN_LEFT, 0)])?;
    let ignored = frame(&mut pad, 40, &[Axis(y, 520)])?;
    assert_eq!(ignored.motion, Point::default());
    assert!(ignored.finger.is_none());
    Ok(())
  }

  #[test]
  fn two_fingers_scroll_without_moving_or_clicking_and_stop_on_lift() -> Result<(), MissingReport>
  {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let y = AbsoluteAxisCode::ABS_Y;
    let two = KeyCode::BTN_TOOL_DOUBLETAP;
    let _one = frame(&mut pad, 0, &[DOWN, Axis(y, 142)])?;
    let start = frame(&mut pad, 8, &[Key(two, 1), Axis(y, 620)])?;
    assert!(start.finger.is_none());
    let moved = frame(&mut pad, 16, &[Axis(y, 612)])?;
    assert_eq!(moved.motion, Point::default());
    assert!(matches!(
      moved.finger,
      Some(Scroll::Finger {
        axis: super::Axis::Vertical,
        distance: -8.0
      })
    ));
    let stop = frame(&mut pad, 24, &[Key(two, 0), Axis(y, 152)])?;
    assert!(matches!(
      stop.finger,
      Some(Scroll::FingerStop(super::Axis::Vertical))
    ));
    assert_eq!(stop.motion, Point::default());
    let last = frame(&mut pad, 32, &[Axis(y, 201), UP])?;
    assert_eq!(last.motion, Point::default());
    assert!(last.changes.is_empty());
    assert!(last.finger.is_none());
    Ok(())
  }

  #[test]
  fn horizontal_scroll_ends_when_the_device_is_lost() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let x = AbsoluteAxisCode::ABS_X;
    let _start = frame(
      &mut pad,
      0,
      &[DOWN, Key(KeyCode::BTN_TOOL_DOUBLETAP, 1), Axis(x, 80)],
    )?;
    let moved = frame(&mut pad, 8, &[Axis(x, 90)])?;
    assert!(matches!(
      moved.finger,
      Some(Scroll::Finger {
        axis: super::Axis::Horizontal,
        distance: 10.0
      })
    ));
    let Ok(lost) = pad.advance(LOST, Duration::ZERO);
    let stop = lost.ok_or(MissingReport)?;
    assert!(matches!(
      stop.finger,
      Some(Scroll::FingerStop(super::Axis::Horizontal))
    ));
    Ok(())
  }

  #[test]
  fn a_lost_report_releases_drag_and_forgets_the_stroke() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let _drag = frame(
      &mut pad,
      0,
      &[DOWN, LEFT, Axis(AbsoluteAxisCode::ABS_X, 550)],
    )?;
    let Ok(lost) = pad.advance(LOST, Duration::ZERO);
    let release = lost.ok_or(MissingReport)?;
    assert_eq!(
      release.changes,
      [Change {
        control: Control::Button(KeyCode::BTN_LEFT.0),
        press: Press::Up
      }]
    );
    let Ok(down) = DOWN.event();
    let Ok(left) = LEFT.event();

    for event in [down, left, InputEvent::REPORT] {
      let Ok(ignored) = pad.advance(event, Duration::ZERO);
      assert!(matches!(ignored, None));
    }

    let late = frame(&mut pad, 10, &[Axis(AbsoluteAxisCode::ABS_X, 800), UP])?;
    assert_eq!(late.motion, Point::default());
    assert_eq!(late.changes, []);
    Ok(())
  }

  #[test]
  fn release_cancels_the_pending_tap() -> Result<(), MissingReport> {
    let Ok(mut pad) = Reports::new(Capabilities::Touchpad);
    let next = frame(&mut pad, 50, &[DOWN, Axis(AbsoluteAxisCode::ABS_X, 20)])?;
    assert_eq!(next.motion, Point::default());
    let Ok(cancelled) = pad.release();
    assert_eq!(cancelled.changes, []);
    let after = frame(&mut pad, 60, &[UP])?;
    assert_eq!(after.changes, []);
    Ok(())
  }
}
