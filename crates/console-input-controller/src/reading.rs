//! What arrived, and what to do about it.
//!
//! Three devices are read: the pad InputPlumber publishes, the keyboard it
//! publishes beside it, and the controller's own touchpad. This is all of the
//! deciding, and none of the opening.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_computer_concepts::Equality;
use console_input_event_devices::{AbsoluteAxisCode, EventType, KeyCode};

use console_core_geometry::Point;
use console_core_never::Never;
use console_core_places::Locations;
use console_core_state_machine::portable;
use console_core_words::Words;
use console_input_gamepad::axis::Range;
use console_input_gamepad::routing::{self, Hat};
use console_input_gamepad::vocabulary::{
  spoken_for, trigger_of_axis, trigger_of_button, trigger_spoken,
};

use console_input_bindings::bound::Input;

use crate::actions::{ButtonPress, MappedAction, RepeatMode, Table};
use crate::buttons;
use crate::clock::Seconds;
use crate::effect::Effect;
use crate::mode::{InputHandling, Mode};
use crate::scroll::{Thumbstick, Wheel, pushed};
use crate::touch::Axis;
use crate::touch::{Touch, TouchRequest};

pub const CARRY_HELD: f64 = 0.5;

pub const STEP_AFTER: f64 = 0.400;

pub const STEP_FIRST: f64 = 0.180;
pub const STEP_FASTEST: f64 = 0.080;

const STEP_GATHER: f64 = 0.85;

pub const AT_ONCE: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Words)]
pub enum From {
  #[words(said = "pad", called = "CONSOLE_PAD")]
  Pad,
  #[words(said = "keyboard", called = "CONSOLE_KEYS")]
  Keys,
  #[words(said = "touchpad", called = "CONSOLE_TOUCHPAD")]
  Touch,
  #[words(said = "keyboard someone plugged in", called = "CONSOLE_TYPING")]
  Typing,
}

#[derive(Debug, Clone, Copy)]
pub struct Arrived {
  pub from: From,
  pub kind: EventType,
  pub code: u16,
  pub value: i32,
  pub now: Seconds,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wants {
  One,
  Every,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meant {
  Some,
  None,
}

impl From {
  #[must_use = "this effect does nothing until it is run"]
  pub fn path_from_environment<Dependency: Locations>(
    self,
  ) -> impl portable::Effect<Option<String>, Never, Dependency> {
    move |locations: &mut Dependency| {
      let Ok(called) = self.called();
      let Ok(configured) = locations.variable(called);
      let value = match configured {
        Some(value) => value,
        None => return Ok(None),
      };

      Ok(match value.into_string() {
        Ok(text) => (!text.is_empty()).then_some(text),
        Err(_not_text) => {
          console_core_logging::warn!("ignoring non-text device path for {called}");
          None
        }
      })
    }
  }

  pub fn wants(self) -> Result<Wants, Never> {
    Ok(match self {
      From::Pad | From::Keys | From::Touch => Wants::One,
      From::Typing => Wants::Every,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ranges {
  pub thumbstick: Range,
  pub trigger: (i32, i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
  Pressed,
  Loose,
}

pub fn pulled(value: i32, (low, high): (i32, i32)) -> Result<Trigger, Never> {
  let span = f64::from(high.within_limits_subtract(low).max(1));

  Ok(
    match ::core::cmp::PartialOrd::partial_cmp(
      &(f64::from(value.within_limits_subtract(low)) / span),
      &(CARRY_HELD),
    ) {
      Some(::core::cmp::Ordering::Greater) => Trigger::Pressed,
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => Trigger::Loose,
    },
  )
}

fn pulled_by(value: i32) -> Result<Trigger, Never> {
  Ok(match value {
    1 => Trigger::Pressed,
    _ => Trigger::Loose,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pulled {
  pub l2: Trigger,
  pub r2: Trigger,
}

impl Default for Pulled {
  fn default() -> Self {
    Pulled {
      l2: Trigger::Loose,
      r2: Trigger::Loose,
    }
  }
}

impl Pulled {
  pub fn held_names(self) -> Result<Vec<&'static str>, Never> {
    let mut said = Vec::new();

    match self.l2 {
      Trigger::Pressed => said.push("l2"),
      Trigger::Loose => {}
    }

    match self.r2 {
      Trigger::Pressed => said.push("r2"),
      Trigger::Loose => {}
    }

    Ok(said)
  }

  fn hold(&mut self, named: Option<&str>, pulled: Trigger) -> Result<(), Never> {
    let Ok(spoken) = named.map_or(Ok(None), trigger_spoken);

    match spoken {
      Some("l2") => self.l2 = pulled,
      Some("r2") => self.r2 = pulled,
      Some(_) | None => {}
    }

    Ok(())
  }
}

impl Default for Ranges {
  fn default() -> Self {
    Ranges {
      thumbstick: Range { low: -1, high: 1 },
      trigger: (0, 1),
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
struct Stepping {
  button: &'static str,
  action: MappedAction,
  until: Seconds,
  gap: Seconds,
}

#[derive(Debug, Clone, Default, PartialEq)]
enum Repeat {
  #[default]
  Idle,
  Pressed(Stepping),
}

enum PressStatus {
  AlreadyHeld,
  New,
}

impl core::convert::From<bool> for PressStatus {
  fn from(held: bool) -> Self {
    match held {
      true => Self::AlreadyHeld,
      false => Self::New,
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Controller {
  pub mode: Mode,
  pub pulled: Pulled,
  pub wheel: Wheel,
  pub finger: Touch,
  pub ranges: Ranges,
  pub table: Table,
  using: Option<Input>,
  holding: Vec<(&'static str, MappedAction)>,
  pressed_buttons: Vec<&'static str>,
  repeat: Repeat,
  hat: (i32, i32),
  thumbstick: (f64, f64),
}

impl Controller {
  pub fn reading(&mut self, ranges: Ranges) -> Result<(), Never> {
    self.ranges = ranges;

    Ok(())
  }

  pub fn now_in(&mut self, mode: Mode) -> Result<Vec<Effect>, Never> {
    let was = std::mem::replace(&mut self.mode, mode);
    let Ok(before) = was.input_handling();
    let Ok(now) = mode.input_handling();

    match (before, now) {
      (InputHandling::Enabled, InputHandling::Disabled) => self.let_go(),
      (InputHandling::Enabled, InputHandling::Enabled)
      | (InputHandling::Disabled, InputHandling::Disabled)
      | (InputHandling::Disabled, InputHandling::Enabled) => Ok(Vec::new()),
    }
  }

  pub fn pad_went(&mut self) -> Result<Vec<Effect>, Never> {
    self.thumbstick = (0.0, 0.0);
    self.hat = (0, 0);
    self.pulled = Pulled::default();
    self.pressed_buttons.clear();

    self.let_go()
  }

  pub fn saw(&mut self, seen: Arrived) -> Result<Vec<Effect>, Never> {
    match seen.from {
      From::Pad => self.on_pad(seen.kind, seen.code, seen.value),
      From::Keys => self.on_keys(seen.kind, seen.code, seen.value),
      From::Touch => self.on_touch(seen.kind, seen.code, seen.value, seen.now),
      From::Typing => self.on_typing(seen.kind, seen.value),
    }
  }

  pub fn using(&mut self, on: Input) -> Result<(), Never> {
    self.using = Some(on);

    Ok(())
  }

  fn on_typing(&mut self, kind: EventType, value: i32) -> Result<Vec<Effect>, Never> {
    match (kind, value) {
      (EventType::KEY, 1) => self.now_using(Input::Keyboard),
      (_, _) => Ok(Vec::new()),
    }
  }

  fn now_using(&mut self, on: Input) -> Result<Vec<Effect>, Never> {
    match self.using {
      Some(was) => match Equality::from(was == on) {
        Equality::Equal => return Ok(Vec::new()),
        Equality::Unequal => {}
      },
      None => {}
    }

    self.using = Some(on);

    Ok(vec![Effect::Using(on)])
  }

  fn on_pad(&mut self, kind: EventType, code: u16, value: i32) -> Result<Vec<Effect>, Never> {
    let Ok(meant) = self.classify(kind, code, value);

    let Ok(mut done) = match meant {
      Meant::Some => self.now_using(Input::Pad),
      Meant::None => Ok(Vec::new()),
    };

    let Ok(rest) = self.on_pad_kind(kind, code, value);

    done.extend(rest);

    Ok(done)
  }

  fn on_pad_kind(
    &mut self,
    kind: EventType,
    code: u16,
    value: i32,
  ) -> Result<Vec<Effect>, Never> {
    match kind {
      EventType::ABSOLUTE => self.on_axis(code, value),
      EventType::KEY => self.on_pad_key(code, value),
      _ => Ok(Vec::new()),
    }
  }

  fn on_pad_key(&mut self, code: u16, value: i32) -> Result<Vec<Effect>, Never> {
    let Ok(pad) = routing::button_of_pad(code);

    match pad {
      Some(button) => self.pressed(button, value),
      None => self.on_trigger_button(code, value),
    }
  }

  fn classify(&self, kind: EventType, code: u16, value: i32) -> Result<Meant, Never> {
    Ok(match kind {
      EventType::KEY => match value {
        1 => Meant::Some,
        _ => Meant::None,
      },
      EventType::ABSOLUTE => {
        let Ok(moved) = self.moved(code, value);

        moved
      }
      _ => Meant::None,
    })
  }

  fn moved(&self, code: u16, value: i32) -> Result<Meant, Never> {
    let Ok(hat) = routing::is_hat(code);

    match hat {
      Hat::Axis => {
        return Ok(match value {
          0 => Meant::None,
          _ => Meant::Some,
        });
      }
      Hat::NotAnAxis => {}
    }

    self.moved_trigger(code, value)
  }

  fn moved_trigger(&self, code: u16, value: i32) -> Result<Meant, Never> {
    let Ok(trigger) = trigger_of_axis(code);
    let trigger_motion = trigger.map(|_axis| {
      let Ok(pulled) = pulled(value, self.ranges.trigger);

      match pulled {
        Trigger::Pressed => Meant::Some,
        Trigger::Loose => Meant::None,
      }
    });

    match trigger_motion {
      Some(motion) => Ok(motion),
      None => self.moved_stick(value),
    }
  }

  fn moved_stick(&self, value: i32) -> Result<Meant, Never> {
    let Ok(pushed) = pushed(Thumbstick {
      value,
      range: self.ranges.thumbstick,
    });

    Ok(
      match ::core::cmp::PartialOrd::partial_cmp(&(pushed.abs()), &(0.0)) {
        Some(::core::cmp::Ordering::Greater) => Meant::Some,
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => Meant::None,
      },
    )
  }

  fn on_trigger_button(&mut self, code: u16, value: i32) -> Result<Vec<Effect>, Never> {
    let Ok(pulled) = pulled_by(value);

    let Ok(named) = trigger_of_button(code);
    let Ok(()) = self.pulled.hold(named, pulled);

    Ok(Vec::new())
  }

  fn on_axis(&mut self, code: u16, value: i32) -> Result<Vec<Effect>, Never> {
    let Ok(trigger) = trigger_of_axis(code);

    match trigger {
      Some(named) => {
        let Ok(pulled) = pulled(value, self.ranges.trigger);
        let Ok(()) = self.pulled.hold(Some(named), pulled);

        return Ok(Vec::new());
      }
      None => {}
    }

    self.on_axis_rest(code, value)
  }

  fn on_axis_rest(&mut self, code: u16, value: i32) -> Result<Vec<Effect>, Never> {
    let Ok(hat) = routing::is_hat(code);

    match hat {
      Hat::Axis => self.on_hat(code, value),
      Hat::NotAnAxis => self.on_stick(code, value),
    }
  }

  fn on_stick(&mut self, code: u16, value: i32) -> Result<Vec<Effect>, Never> {
    let Ok(pushed) = pushed(Thumbstick {
      value,
      range: self.ranges.thumbstick,
    });

    match (
      code == AbsoluteAxisCode::ABS_RX.0,
      code == AbsoluteAxisCode::ABS_RY.0,
    ) {
      (true, _) => self.thumbstick.0 = pushed,
      (false, true) => self.thumbstick.1 = pushed,
      (false, false) => {}
    }

    Ok(Vec::new())
  }

  fn on_hat(&mut self, code: u16, value: i32) -> Result<Vec<Effect>, Never> {
    let was = match Equality::from(code == AbsoluteAxisCode::ABS_HAT0X.0) {
      Equality::Equal => std::mem::replace(&mut self.hat.0, value),
      Equality::Unequal => std::mem::replace(&mut self.hat.1, value),
    };

    match Equality::from(was == value) {
      Equality::Equal => return Ok(Vec::new()),
      Equality::Unequal => {}
    }

    let mut done = Vec::new();

    let Ok(()) = self.hat_edge(code, was, ButtonPress::Up, &mut done);
    let Ok(()) = self.hat_edge(code, value, ButtonPress::Down, &mut done);

    Ok(done)
  }

  fn hat_edge(
    &mut self,
    code: u16,
    value: i32,
    edge: ButtonPress,
    done: &mut Vec<Effect>,
  ) -> Result<(), Never> {
    let Ok(named) = routing::button_of_hat(code, value);

    match named {
      Some(button) => {
        let Ok(name) = spoken_for(button);
        let Ok(pressed) = match edge {
          ButtonPress::Down => self.press(name),
          ButtonPress::Up => self.release(name),
        };

        done.extend(pressed);

        Ok(())
      }
      None => Ok(()),
    }
  }

  fn on_keys(&mut self, kind: EventType, code: u16, value: i32) -> Result<Vec<Effect>, Never> {
    match Equality::from(kind == EventType::KEY) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(Vec::new()),
    }

    let Ok(key) = routing::button_of_key(code);

    match key {
      Some(button) => self.pressed(button, value),
      None => Ok(Vec::new()),
    }
  }

  fn pressed(&mut self, button: &'static str, value: i32) -> Result<Vec<Effect>, Never> {
    let Ok(button_2) = spoken_for(button);

    match value {
      1 => self.press(button_2),
      0 => self.release(button_2),
      _ => Ok(Vec::new()),
    }
  }

  fn press(&mut self, button: &'static str) -> Result<Vec<Effect>, Never> {
    match PressStatus::from(self.holding.iter().any(|(down, _)| *down == button)) {
      PressStatus::AlreadyHeld => return Ok(Vec::new()),
      PressStatus::New => {}
    }

    let Ok(held) = self.held_buttons();
    let Ok(found) = buttons::job_for(&self.table, self.mode, &held, button);

    self.pressed_buttons.push(button);

    let action = match found {
      Some(job) => job.action.clone(),
      None => return Ok(Vec::new()),
    };
    let Ok(holding) = console_core_number_conversion::fitted::<_, u32>(self.holding.len());

    let Ok(()) = self.hold_press(button, action.clone(), holding);

    let Ok(acted) = buttons::acted(&action, ButtonPress::Down);

    Ok(acted.into_iter().collect())
  }

  fn hold_press(
    &mut self,
    button: &'static str,
    action: MappedAction,
    holding: u32,
  ) -> Result<(), Never> {
    match ::core::cmp::PartialOrd::partial_cmp(&(holding), &(AT_ONCE)) {
      Some(::core::cmp::Ordering::Less) => self.hold_now(button, action),
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => Ok(()),
    }
  }

  fn hold_now(&mut self, button: &'static str, action: MappedAction) -> Result<(), Never> {
    self.holding.push((button, action.clone()));

    let Ok(repeats) = action.repeats();

    match repeats {
      RepeatMode::WhileHeld => {
        self.repeat = Repeat::Pressed(Stepping {
          button,
          action,
          until: Seconds(STEP_AFTER),
          gap: Seconds(STEP_FIRST),
        });

        Ok(())
      }
      RepeatMode::Once => Ok(()),
    }
  }

  fn release(&mut self, button: &'static str) -> Result<Vec<Effect>, Never> {
    self.pressed_buttons.retain(|held| *held != button);

    let matched = self
      .holding
      .extract_if(.., |(down, _)| *down == button)
      .next();
    let (_, action) = match matched {
      Some(holding) => holding,
      None => return Ok(Vec::new()),
    };

    let Ok(()) = self.stop_repeat(button);

    let Ok(acted) = buttons::acted(&action, ButtonPress::Up);

    Ok(acted.into_iter().collect())
  }

  fn stop_repeat(&mut self, button: &'static str) -> Result<(), Never> {
    match &self.repeat {
      Repeat::Pressed(held) => match Equality::from(held.button == button) {
        Equality::Equal => {
          self.repeat = Repeat::Idle;

          Ok(())
        }
        Equality::Unequal => Ok(()),
      },
      Repeat::Idle => Ok(()),
    }
  }

  fn held_buttons(&self) -> Result<Vec<&'static str>, Never> {
    let Ok(mut held) = self.pulled.held_names();

    held.extend(self.pressed_buttons.iter().copied());

    Ok(held)
  }

  fn let_go(&mut self) -> Result<Vec<Effect>, Never> {
    self.repeat = Repeat::Idle;

    let held = std::mem::take(&mut self.holding);

    Ok(
      held
        .into_iter()
        .flat_map(|(_, action)| {
          let Ok(acted) = buttons::acted(&action, ButtonPress::Up);

          acted
        })
        .collect(),
    )
  }

  fn on_touch(
    &mut self,
    kind: EventType,
    code: u16,
    value: i32,
    now: Seconds,
  ) -> Result<Vec<Effect>, Never> {
    let Ok(request) = touch_request(kind, code, value, now);

    match request {
      Some(request_2) => self.finger.apply(request_2),
      None => Ok(Vec::new()),
    }
  }
}

fn touch_request(
  kind: EventType,
  code: u16,
  value: i32,
  now: Seconds,
) -> Result<Option<TouchRequest>, Never> {
  const TOUCHED: u16 = KeyCode::BTN_TOUCH.0;
  const PRESSED: u16 = KeyCode::BTN_0.0;
  const ACROSS: u16 = AbsoluteAxisCode::ABS_X.0;
  const DOWN: u16 = AbsoluteAxisCode::ABS_Y.0;

  Ok(match (kind, code) {
    (EventType::KEY, TOUCHED) => {
      let press = match value {
        1 => ButtonPress::Down,
        _ => ButtonPress::Up,
      };

      Some(TouchRequest::Contact {
        press,
        observed: now,
      })
    }
    (EventType::KEY, PRESSED) => Some(TouchRequest::Button(value)),
    (EventType::ABSOLUTE, ACROSS) => Some(TouchRequest::AxisSample {
      axis: Axis::Sideways,
      value,
    }),
    (EventType::ABSOLUTE, DOWN) | _ => {
      let Ok(rest) = touch_request_rest(kind, code, value);

      rest
    }
  })
}

fn touch_request_rest(
  kind: EventType,
  code: u16,
  value: i32,
) -> Result<Option<TouchRequest>, Never> {
  const DOWN: u16 = AbsoluteAxisCode::ABS_Y.0;

  Ok(match (kind, code) {
    (EventType::ABSOLUTE, DOWN) => Some(TouchRequest::AxisSample {
      axis: Axis::Down,
      value,
    }),
    _ => None,
  })
}

impl Controller {
  pub fn tick(&mut self, seconds: Seconds) -> Result<Vec<Effect>, Never> {
    let Ok(mut done) = self.tick_repeat(seconds);
    let by = Point {
      x: self.thumbstick.0,
      y: self.thumbstick.1,
    };
    let Ok(notches) = self.wheel.scroll(by, seconds);

    match notches.len() {
      0 => {}
      1.. => done.push(Effect::Frame(notches)),
    }

    Ok(done)
  }

  fn tick_repeat(&mut self, seconds: Seconds) -> Result<Vec<Effect>, Never> {
    let held = match &mut self.repeat {
      Repeat::Pressed(held) => held,
      Repeat::Idle => return Ok(Vec::new()),
    };

    held.until.0 -= seconds.0;

    match ::core::cmp::PartialOrd::partial_cmp(&(held.until.0), &(0.0)) {
      Some(::core::cmp::Ordering::Greater) => return Ok(Vec::new()),
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    held.gap = Seconds((held.gap.0 * STEP_GATHER).max(STEP_FASTEST));
    held.until = held.gap;

    let Ok(acted) = buttons::acted(&held.action, ButtonPress::Down);

    Ok(acted.into_iter().collect())
  }

  pub fn wake(&self) -> Result<Wake, Never> {
    let Ok(finger) = self.finger.wake();

    let stepping = match self.repeat {
      Repeat::Pressed(_) => Wake::Within(POLL),
      Repeat::Idle => Wake::OnInput,
    };

    let stick = match (
      self.thumbstick.0.abs().partial_cmp(&0.0),
      self.thumbstick.1.abs().partial_cmp(&0.0),
    ) {
      (Some(core::cmp::Ordering::Greater), _) | (_, Some(core::cmp::Ordering::Greater)) => {
        Wake::Within(POLL)
      }
      _resting => Wake::OnInput,
    };

    let Ok(sooner) = finger.sooner(stepping);

    sooner.sooner(stick)
  }
}

pub const POLL: f64 = 0.02;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wake {
  OnInput,
  Within(f64),
}

impl Wake {
  pub fn sooner(self, other: Wake) -> Result<Wake, Never> {
    Ok(match (self, other) {
      (Wake::OnInput, Wake::OnInput) => Wake::OnInput,
      (Wake::Within(seconds), Wake::OnInput) | (Wake::OnInput, Wake::Within(seconds)) => {
        Wake::Within(seconds)
      }
      (Wake::Within(one), Wake::Within(other_2)) => Wake::Within(one.min(other_2)),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::effect::Output;
  use crate::effect::Payload;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_number_conversion::{fitted, toward_zero_u32};
  use console_input_event_devices::RelativeAxisCode;

  const RANGES: Ranges = Ranges {
    thumbstick: Range {
      low: -32767,
      high: 32767,
    },
    trigger: (0, 1023),
  };
  const THEN: Seconds = Seconds(1000.0);

  fn fresh() -> Result<Controller, Never> {
    let mut held = Controller::default();
    let Ok(()) = held.reading(RANGES);

    Ok(held)
  }

  fn controller() -> Result<Controller, Never> {
    let Ok(mut held) = fresh();
    let Ok(()) = held.using(Input::Pad);

    Ok(held)
  }

  fn pressed(held: &mut Controller, from: From, code: KeyCode) -> Result<Vec<Effect>, Never> {
    let Ok(down) = held.saw(Arrived {
      from: from,
      kind: EventType::KEY,
      code: code.0,
      value: 1,
      now: THEN,
    });
    let Ok(_) = held.saw(Arrived {
      from: from,
      kind: EventType::KEY,
      code: code.0,
      value: 0,
      now: THEN,
    });

    Ok(down)
  }

  fn brighter(held: &mut Controller) -> Result<Vec<Effect>, Never> {
    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::KEY,
      code: KeyCode::BTN_TL2.0,
      value: 1,
      now: THEN,
    });

    held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_HAT0X.0,
      value: 1,
      now: THEN,
    })
  }

  fn ticked(held: &mut Controller, seconds: Seconds) -> Result<u32, Never> {
    let mut steps: u32 = 0;

    let Ok(turns) = toward_zero_u32((seconds.0 / POLL).ceil());

    for _ in 0..turns {
      let Ok(turned) = held.tick(Seconds(POLL));
      let Ok(these) = fitted::<_, u32>(turned.len());

      steps = steps.within_limits_add(these);
    }

    Ok(steps)
  }

  fn key(code: KeyCode, value: i32) -> Result<Effect, Never> {
    let Ok(output) = Output::key(code.0, value);

    Ok(Effect::Frame(vec![output]))
  }

  fn launcher() -> Result<Effect, Never> {
    Effect::run(&[
      "launcher",
      console_core_internal_programs::LAUNCHER_KEEP.spelling,
    ])
  }

  #[test]
  fn a_scale_held_down_goes_on_stepping() {
    let Ok(mut held) = controller();
    let Ok(brightness) = console_core_internal_programs::InternalProgram::Brightness.path();
    let Ok(step) = Effect::run(&[brightness, "up"]);

    assert_eq!(brighter(&mut held), Ok(vec![step]), "the press itself");
    assert_eq!(
      ticked(&mut held, Seconds(STEP_AFTER - 0.1)),
      Ok(0),
      "before the delay is up"
    );

    let Ok(after) = ticked(&mut held, Seconds(0.4));

    assert!(after > 0, "after it");
  }

  #[test]
  fn one_press_of_a_scale_is_one_step() {
    let Ok(mut held) = controller();
    let Ok(stepped) = brighter(&mut held);

    assert_eq!(stepped.len(), 1);

    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_HAT0X.0,
      value: 0,
      now: THEN,
    });

    assert_eq!(
      ticked(&mut held, Seconds(3.0)),
      Ok(0),
      "a press that was let go went on stepping"
    );
  }

  #[test]
  fn a_job_that_is_not_a_scale_does_not_repeat_when_it_is_held() {
    let Ok(mut held) = controller();
    let Ok(launched) = launcher();

    assert_eq!(
      held.saw(Arrived {
        from: From::Keys,
        kind: EventType::KEY,
        code: KeyCode::KEY_F13.0,
        value: 1,
        now: THEN,
      }),
      Ok(vec![launched])
    );
    assert_eq!(
      ticked(&mut held, Seconds(3.0)),
      Ok(0),
      "the menu opened again on its own"
    );
  }

  #[test]
  fn a_pad_that_went_away_stops_a_scale() {
    let Ok(mut held) = controller();
    let Ok(stepped) = brighter(&mut held);

    assert_eq!(stepped.len(), 1);

    let Ok(_) = held.pad_went();

    assert_eq!(ticked(&mut held, Seconds(3.0)), Ok(0));
  }

  #[test]
  fn a_held_scale_gathers_pace_and_then_holds_it() {
    let Ok(mut held) = controller();
    let Ok(_) = brighter(&mut held);
    let Ok(_) = ticked(&mut held, Seconds(STEP_AFTER));
    let Ok(first) = ticked(&mut held, Seconds(1.0));
    let Ok(later) = ticked(&mut held, Seconds(1.0));

    assert!(later > first, "it did not gather: {first} then {later}");

    let Ok(most) = toward_zero_u32((1.0 / STEP_FASTEST).ceil());

    assert!(later <= most, "{later} steps in a second is past {most}");

    let Ok(settled) = ticked(&mut held, Seconds(1.0));

    assert!(
      later.abs_diff(settled) <= 1,
      "it went on gathering past the floor: {later} then {settled}",
    );
  }

  #[test]
  fn a_button_that_starts_something_acts_when_it_goes_down_and_not_when_it_comes_up() {
    let Ok(mut held) = controller();
    let Ok(launched) = launcher();

    assert_eq!(
      held.saw(Arrived {
        from: From::Keys,
        kind: EventType::KEY,
        code: KeyCode::KEY_F13.0,
        value: 1,
        now: THEN,
      }),
      Ok(vec![launched])
    );
    assert_eq!(
      held.saw(Arrived {
        from: From::Keys,
        kind: EventType::KEY,
        code: KeyCode::KEY_F13.0,
        value: 0,
        now: THEN,
      }),
      Ok(Vec::new())
    );
  }

  #[test]
  fn a_button_that_sends_a_key_sends_it_down_and_up() {
    let Ok(mut held) = controller();
    let Ok(clicked) = key(KeyCode::BTN_LEFT, 1);
    let Ok(released) = key(KeyCode::BTN_LEFT, 0);

    assert_eq!(
      held.saw(Arrived {
        from: From::Pad,
        kind: EventType::KEY,
        code: KeyCode::BTN_SOUTH.0,
        value: 1,
        now: THEN,
      }),
      Ok(vec![clicked])
    );
    assert_eq!(
      held.saw(Arrived {
        from: From::Pad,
        kind: EventType::KEY,
        code: KeyCode::BTN_SOUTH.0,
        value: 0,
        now: THEN,
      }),
      Ok(vec![released])
    );
  }

  #[test]
  fn the_dpad_arrives_as_a_hat_and_is_read_as_four_buttons() {
    let Ok(mut held) = controller();
    let Ok(up) = key(KeyCode::KEY_UP, 1);
    let Ok(up_released) = key(KeyCode::KEY_UP, 0);
    let Ok(down) = key(KeyCode::KEY_DOWN, 1);
    let Ok(down_released) = key(KeyCode::KEY_DOWN, 0);

    assert_eq!(
      held.saw(Arrived {
        from: From::Pad,
        kind: EventType::ABSOLUTE,
        code: AbsoluteAxisCode::ABS_HAT0Y.0,
        value: -1,
        now: THEN,
      }),
      Ok(vec![up])
    );
    assert_eq!(
      held.saw(Arrived {
        from: From::Pad,
        kind: EventType::ABSOLUTE,
        code: AbsoluteAxisCode::ABS_HAT0Y.0,
        value: 1,
        now: THEN,
      }),
      Ok(vec![up_released, down])
    );
    assert_eq!(
      held.saw(Arrived {
        from: From::Pad,
        kind: EventType::ABSOLUTE,
        code: AbsoluteAxisCode::ABS_HAT0Y.0,
        value: 0,
        now: THEN,
      }),
      Ok(vec![down_released])
    );
  }

  #[test]
  fn standing_down_lets_go_of_a_button_whose_release_will_never_arrive() {
    let Ok(mut held) = controller();
    let Ok(down) = held.saw(Arrived {
      from: From::Keys,
      kind: EventType::KEY,
      code: KeyCode::KEY_F22.0,
      value: 1,
      now: THEN,
    });

    assert!(
      !down.is_empty(),
      "X does nothing at all, so this test is asking nothing"
    );

    let Ok(_) = held.now_in(Mode::Keyboard);
    let Ok(again) = held.now_in(Mode::Desktop);

    assert!(again.is_empty(), "coming back is not a release of its own");
    assert_eq!(
      held.saw(Arrived {
        from: From::Keys,
        kind: EventType::KEY,
        code: KeyCode::KEY_F22.0,
        value: 1,
        now: Seconds(2000.0),
      }),
      Ok(down),
      "X was still held from last time, so the press that puts the keyboard back does nothing"
    );
  }

  #[test]
  fn a_button_held_across_a_menu_opening_stays_held() {
    let Ok(mut held) = controller();
    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::KEY,
      code: KeyCode::BTN_SOUTH.0,
      value: 1,
      now: THEN,
    });

    assert_eq!(
      held.now_in(Mode::Tabs),
      Ok(Vec::new()),
      "a picker opening let go of A"
    );
  }

  #[test]
  fn a_button_is_let_go_of_by_the_job_that_took_it() {
    let Ok(mut held) = controller();
    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::KEY,
      code: KeyCode::BTN_SOUTH.0,
      value: 1,
      now: THEN,
    });
    let Ok(_) = held.now_in(Mode::Tabs);
    let Ok(released) = key(KeyCode::BTN_LEFT, 0);

    assert_eq!(
      held.saw(Arrived {
        from: From::Pad,
        kind: EventType::KEY,
        code: KeyCode::BTN_SOUTH.0,
        value: 0,
        now: THEN,
      }),
      Ok(vec![released]),
      "not Enter"
    );
  }

  #[test]
  fn a_pad_that_went_away_lets_go_of_what_was_held() {
    let Ok(mut held) = controller();
    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::KEY,
      code: KeyCode::BTN_SOUTH.0,
      value: 1,
      now: THEN,
    });
    let Ok(released) = key(KeyCode::BTN_LEFT, 0);

    assert_eq!(held.pad_went(), Ok(vec![released]));
    assert_eq!(held.pad_went(), Ok(Vec::new()), "and only the once");
  }

  #[test]
  fn the_shoulders_carry_the_window_while_both_triggers_are_held() {
    let Ok(mut held) = controller();
    let Ok(moved) = Effect::workspace(crate::effect::WorkspaceTarget::Relative(1), Payload::None);
    let Ok(moved_with_l2) =
      Effect::workspace(crate::effect::WorkspaceTarget::Relative(1), Payload::None);
    let Ok(carried) =
      Effect::workspace(crate::effect::WorkspaceTarget::Relative(1), Payload::Window);

    assert_eq!(
      pressed(&mut held, From::Pad, KeyCode::BTN_TR),
      Ok(vec![moved])
    );

    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::KEY,
      code: KeyCode::BTN_TL2.0,
      value: 1,
      now: THEN,
    });

    assert_eq!(held.pulled.l2, Trigger::Pressed);
    assert_eq!(
      pressed(&mut held, From::Pad, KeyCode::BTN_TR),
      Ok(vec![moved_with_l2]),
      "l2 is the workspaces, from anywhere"
    );

    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::KEY,
      code: KeyCode::BTN_TR2.0,
      value: 1,
      now: THEN,
    });

    assert_eq!(held.pulled.r2, Trigger::Pressed);
    assert_eq!(
      pressed(&mut held, From::Pad, KeyCode::BTN_TR),
      Ok(vec![carried])
    );
  }

  #[test]
  fn pulling_l2_past_halfway_is_holding_it() {
    let Ok(mut held) = controller();
    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_Z.0,
      value: 400,
      now: THEN,
    });

    assert_eq!(held.pulled.l2, Trigger::Loose, "not far enough");

    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_Z.0,
      value: 900,
      now: THEN,
    });

    assert_eq!(held.pulled.l2, Trigger::Pressed);

    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_RZ.0,
      value: 900,
      now: THEN,
    });

    assert_eq!(held.pulled.r2, Trigger::Pressed);
  }

  #[test]
  fn the_right_stick_turns_the_wheel_and_the_left_one_does_not() {
    let Ok(mut held) = controller();
    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_Y.0,
      value: -32767,
      now: THEN,
    });

    assert_eq!(
      held.tick(Seconds(1.0)),
      Ok(Vec::new()),
      "the left stick is not a wheel"
    );

    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_RY.0,
      value: -32767,
      now: THEN,
    });
    let Ok(turned) = held.tick(Seconds(1.0));
    let Ok(wanted) = toward_zero_u32(crate::scroll::MAX_HZ);
    let notches = match turned.as_slice() {
      [Effect::Frame(notches)] => {
        let Ok(counted) = fitted::<_, u32>(notches.len());

        Some(counted)
      }
      _ => None,
    };

    assert_eq!(
      notches,
      Some(wanted),
      "one frame of notches, at the most the wheel turns: {turned:?}"
    );
  }

  #[test]
  fn a_pad_that_went_away_stops_the_wheel() {
    let Ok(mut held) = controller();
    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_RY.0,
      value: -32767,
      now: THEN,
    });
    let Ok(_) = held.pad_went();

    assert_eq!(held.tick(Seconds(1.0)), Ok(Vec::new()));
  }

  #[test]
  fn a_tap_on_the_touchpad_is_a_click() {
    let Ok(mut held) = controller();
    let Ok(_) = held.saw(Arrived {
      from: From::Touch,
      kind: EventType::KEY,
      code: KeyCode::BTN_TOUCH.0,
      value: 1,
      now: THEN,
    });
    let Ok(clicked) = held.saw(Arrived {
      from: From::Touch,
      kind: EventType::KEY,
      code: KeyCode::BTN_TOUCH.0,
      value: 0,
      now: Seconds(1000.05),
    });

    assert_eq!(clicked.len(), 2, "down and up");
  }

  #[test]
  fn a_finger_on_the_pad_is_read_at_the_pads_own_pace() {
    let Ok(mut held) = controller();
    let Ok(_) = held.saw(Arrived {
      from: From::Touch,
      kind: EventType::KEY,
      code: KeyCode::BTN_TOUCH.0,
      value: 1,
      now: THEN,
    });

    assert_eq!(held.wake(), Ok(Wake::Within(crate::touch::POLL)));

    let Ok(_) = held.saw(Arrived {
      from: From::Touch,
      kind: EventType::KEY,
      code: KeyCode::BTN_TOUCH.0,
      value: 0,
      now: Seconds(1000.5),
    });

    assert_eq!(
      held.wake(),
      Ok(Wake::OnInput),
      "a finger lifted is nothing to look at"
    );
  }

  #[test]
  fn a_controller_nobody_is_holding_waits_for_a_press() {
    let Ok(mut held) = controller();

    assert_eq!(held.wake(), Ok(Wake::OnInput));

    let Ok(_) = pressed(&mut held, From::Pad, KeyCode::BTN_SOUTH);
    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_RX.0,
      value: 12,
      now: THEN,
    });

    assert_eq!(
      held.wake(),
      Ok(Wake::OnInput),
      "a press let go and a stick resting are not held"
    );
  }

  #[test]
  fn a_stick_pushed_is_looked_at_until_it_is_let_go() {
    let Ok(mut held) = controller();
    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_RY.0,
      value: -32767,
      now: THEN,
    });

    assert_eq!(held.wake(), Ok(Wake::Within(POLL)));

    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_RY.0,
      value: 0,
      now: Seconds(1000.5),
    });

    assert_eq!(held.wake(), Ok(Wake::OnInput));
  }

  #[test]
  fn a_button_that_repeats_is_looked_at_while_it_is_held() {
    let Ok(mut held) = controller();
    let Ok(_) = brighter(&mut held);

    assert_eq!(held.wake(), Ok(Wake::Within(POLL)));

    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_HAT0X.0,
      value: 0,
      now: Seconds(1000.5),
    });

    assert_eq!(held.wake(), Ok(Wake::OnInput));
  }

  #[test]
  fn the_sooner_of_two_wakes_is_the_one_kept() {
    assert_eq!(Wake::OnInput.sooner(Wake::OnInput), Ok(Wake::OnInput));
    assert_eq!(
      Wake::OnInput.sooner(Wake::Within(1.0)),
      Ok(Wake::Within(1.0))
    );
    assert_eq!(
      Wake::Within(1.0).sooner(Wake::OnInput),
      Ok(Wake::Within(1.0))
    );
    assert_eq!(
      Wake::Within(1.0).sooner(Wake::Within(POLL)),
      Ok(Wake::Within(POLL))
    );
  }

  #[test]
  fn a_key_on_a_keyboard_someone_plugged_in_says_which_input_is_being_used() {
    let Ok(mut held) = controller();

    assert_eq!(
      held.saw(Arrived {
        from: From::Typing,
        kind: EventType::KEY,
        code: KeyCode::KEY_I.0,
        value: 1,
        now: THEN,
      }),
      Ok(vec![Effect::Using(Input::Keyboard)])
    );
    assert_eq!(
      held.saw(Arrived {
        from: From::Typing,
        kind: EventType::KEY,
        code: KeyCode::KEY_J.0,
        value: 1,
        now: THEN,
      }),
      Ok(Vec::new()),
      "the input it was already on is not said twice"
    );

    let Ok(back) = pressed(&mut held, From::Pad, KeyCode::BTN_SOUTH);

    assert_eq!(
      back.first(),
      Some(&Effect::Using(Input::Pad)),
      "the last press wins"
    );
  }

  #[test]
  fn a_key_on_a_keyboard_someone_plugged_in_does_nothing_else_at_all() {
    let Ok(mut held) = controller();
    let Ok(typed) = held.saw(Arrived {
      from: From::Typing,
      kind: EventType::KEY,
      code: KeyCode::KEY_I.0,
      value: 1,
      now: THEN,
    });

    assert!(
      !typed
        .iter()
        .any(|what| matches!(what, Effect::Run(_) | Effect::Frame(_))),
      "the compositor carries a key, and the daemon acting on one too is it happening twice"
    );
    assert_eq!(
      held.saw(Arrived {
        from: From::Typing,
        kind: EventType::KEY,
        code: KeyCode::KEY_I.0,
        value: 0,
        now: THEN,
      }),
      Ok(Vec::new()),
      "a key let go says nothing"
    );
  }

  #[test]
  fn a_pad_that_is_merely_being_held_has_not_said_anything() {
    let Ok(mut held) = fresh();
    let Ok(()) = held.using(Input::Keyboard);

    assert_eq!(
      held.saw(Arrived {
        from: From::Pad,
        kind: EventType::ABSOLUTE,
        code: AbsoluteAxisCode::ABS_RX.0,
        value: 12,
        now: THEN,
      }),
      Ok(Vec::new()),
      "a stick resting on its center is no one using anything"
    );
    assert_eq!(
      held.saw(Arrived {
        from: From::Pad,
        kind: EventType::ABSOLUTE,
        code: AbsoluteAxisCode::ABS_Z.0,
        value: 3,
        now: THEN,
      }),
      Ok(Vec::new()),
      "a trigger a few units off zero is a finger lying on it"
    );

    let Ok(moved) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_RX.0,
      value: 32767,
      now: THEN,
    });

    assert_eq!(
      moved.first(),
      Some(&Effect::Using(Input::Pad)),
      "a stick pushed is meant"
    );
  }

  #[test]
  fn nothing_has_been_pressed_yet_is_not_the_same_as_the_pad() {
    let Ok(mut held) = fresh();

    assert_eq!(
      held.saw(Arrived {
        from: From::Typing,
        kind: EventType::KEY,
        code: KeyCode::KEY_I.0,
        value: 1,
        now: THEN,
      }),
      Ok(vec![Effect::Using(Input::Keyboard)]),
      "a daemon that was told nothing says what the first press was"
    );
  }

  #[test]
  fn what_comes_out_is_movement_on_one_device() {
    let Ok(mut held) = controller();
    let Ok(_) = held.saw(Arrived {
      from: From::Pad,
      kind: EventType::ABSOLUTE,
      code: AbsoluteAxisCode::ABS_RX.0,
      value: 32767,
      now: THEN,
    });
    let Ok(turned) = held.tick(Seconds(1.0));
    let Ok(notch) = Output::relative(RelativeAxisCode::REL_HWHEEL.0, 1);
    let notches = match turned.first() {
      Some(Effect::Frame(notches)) => notches.as_slice(),
      Some(
        Effect::Run(_)
        | Effect::Dispatch(_)
        | Effect::Tell(_)
        | Effect::Using(_)
        | Effect::Reconnected(_),
      )
      | None => &[],
    };

    assert!(
      notches.contains(&notch),
      "a frame of notches, and one of them sideways: {turned:?}"
    );
  }
}
