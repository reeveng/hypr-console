//! A scenario: what someone did with their thumbs, written down.
//!
//! ```text
//! profile desktop
//! press left-paddle-top
//! wait 0.3
//! press dpad-down
//! press a
//! ```
//!
//! The same lines drive the emulator whether it is making real devices for the
//! desktop in front of you or a world inside a test, which is the point of
//! having them: what was tried by hand is what gets kept as a test.
//!
//! Reading a line and doing it are two things here. A scenario can be read for
//! what it says without a device in the room, which is how a test can hold one
//! to the buttons that exist.

use crate::GamepadError;
use crate::devices::{Sink, TriggerTravel};
use crate::go::{DragSeconds, LegionGo, MIDDLE};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_finite_numbers::FiniteF64;
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32};
use console_core_time::WithinLimitsDuration;
use console_waiting::clock::Clock;

const DRAG_STEPS: i32 = 8;

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
  Profile(String),
  ButtonPress(Vec<String>),
  Hold(Vec<String>),
  Release(Vec<String>),
  Thumbstick {
    which: String,
    to: Point<f64>,
  },
  Center(String),
  Trigger {
    which: String,
    amount: f64,
  },
  Tap {
    at: Point<i32>,
  },
  Drag {
    from: Point<i32>,
    to: Point<i32>,
    seconds: f64,
  },
  Click(bool),
  Wait(f64),
}

fn number(word: &str) -> Result<f64, GamepadError> {
  let read = word
    .parse::<FiniteF64>()
    .map_err(|_not_a_finite_number| GamepadError::NotANumber(word.to_string()))?;

  Ok(f64::from(read))
}

fn whole(word: &str) -> Result<i32, GamepadError> {
  let said = number(word)?;
  let Ok(whole) = toward_zero_i32(said);

  Ok(whole)
}

fn word(rest: &[&str], at: u32, what: &'static str) -> Result<String, GamepadError> {
  let Ok(at_2) = index(at);

  rest
    .get(at_2)
    .map(|said| (*said).to_string())
    .ok_or(GamepadError::NotFound(what))
}

fn thumbstick_named(said: &str) -> Result<String, Never> {
  Ok(
    said
      .strip_suffix("-stick")
      .map_or_else(|| format!("{said}-stick"), |_| said.to_owned()),
  )
}

impl Step {
  pub fn read(line: &str) -> Result<Option<Step>, GamepadError> {
    let Ok(bare) = console_core_initialization_files::without_a_comment(line);
    let words: Vec<&str> = bare.split_whitespace().collect();
    let (verb, rest) = match words.split_first() {
      None => return Ok(None),
      Some((verb, rest)) => (*verb, rest),
    };
    let named = || rest.iter().map(|said| (*said).to_string()).collect();
    let step = match verb {
      "profile" => {
        let name = word(rest, 0, "profile")?;

        Step::Profile(name)
      }
      "press" => Step::ButtonPress(named()),
      "hold" => Step::Hold(named()),
      "release" => Step::Release(named()),
      "thumbstick" => {
        let which = word(rest, 0, "thumbstick")?;
        let sideways = word(rest, 1, "sideways")?;
        let up_or_down = word(rest, 2, "up or down")?;
        let x = number(&sideways)?;
        let y = number(&up_or_down)?;

        let Ok(named_2) = thumbstick_named(&which);

        Step::Thumbstick {
          which: named_2,
          to: Point { x, y },
        }
      }
      "center" => {
        let which = word(rest, 0, "thumbstick")?;

        let Ok(named_3) = thumbstick_named(&which);

        Step::Center(named_3)
      }
      "trigger" => {
        let which = word(rest, 0, "trigger")?;
        let how_far = word(rest, 1, "how far")?;
        let amount = number(&how_far)?;

        Step::Trigger { which, amount }
      }
      "tap" => match rest.len() {
        0 => Step::Tap {
          at: Point {
            x: MIDDLE,
            y: MIDDLE,
          },
        },
        1.. => {
          let (x, y) = Self::read_across(rest)?;

          Step::Tap { at: Point { x, y } }
        }
      },
      "drag" => {
        let from_across = word(rest, 0, "x")?;
        let from_down = word(rest, 1, "y")?;
        let to_across = word(rest, 2, "x")?;
        let to_down = word(rest, 3, "y")?;
        let from_x = whole(&from_across)?;
        let from_y = whole(&from_down)?;
        let to_x = whole(&to_across)?;
        let to_y = whole(&to_down)?;
        let seconds = match rest.get(4) {
          Some(said) => number(said)?,
          None => 0.0,
        };

        Step::Drag {
          from: Point {
            x: from_x,
            y: from_y,
          },
          to: Point { x: to_x, y: to_y },
          seconds,
        }
      }
      "click" => {
        let said = word(rest, 0, "down or up")?;

        Step::Click(matches!(said.as_str(), "down" | "1"))
      }
      "wait" => {
        let how_long = word(rest, 0, "how long")?;
        let seconds = number(&how_long)?;

        Step::Wait(seconds)
      }
      other => return Err(GamepadError::NoSuchStep(other.to_string())),
    };
    Ok(Some(step))
  }

  fn read_across(rest: &[&str]) -> Result<(i32, i32), GamepadError> {
    let across = word(rest, 0, "x")?;
    let down = word(rest, 1, "y")?;
    let x = whole(&across)?;
    let y = whole(&down)?;
    Ok((x, y))
  }

  pub fn run<S: Sink, C: Clock>(&self, go: &mut LegionGo<S, C>) -> Result<(), GamepadError> {
    match self {
      Step::Profile(name) => go.load_profile(name),
      Step::ButtonPress(buttons) => Self::run_button_press(go, buttons),
      Step::Hold(buttons) => Self::run_hold(go, buttons),
      Step::Release(buttons) => Self::run_on_release(go, buttons),
      Step::Thumbstick { which, to } => go.thumbstick(which, *to),
      Step::Center(which) => go.center(which),
      Step::Trigger { which, amount } => go.trigger(which, TriggerTravel(*amount)),
      Step::Tap { at } => {
        let Ok(()) = go.tap(*at);

        Ok(())
      }
      Step::Drag { from, to, seconds } => {
        let Ok(()) = go.drag(*from, *to, DRAG_STEPS, DragSeconds(*seconds));

        Ok(())
      }
      Step::Click(down) => {
        let Ok(()) = go.touch_click(i32::from(*down));

        Ok(())
      }
      Step::Wait(seconds) => {
        let WithinLimitsDuration(gap) = WithinLimitsDuration::from(*seconds);
        let Ok(()) = go.wait(gap);

        Ok(())
      }
    }
  }

  fn run_on_release<S: Sink, C: Clock>(
    go: &mut LegionGo<S, C>,
    buttons: &[String],
  ) -> Result<(), GamepadError> {
    match buttons.len() {
      0 => go.release_all(),
      1.. => Self::run_release(go, buttons),
    }
  }

  fn run_button_press<S: Sink, C: Clock>(
    go: &mut LegionGo<S, C>,
    buttons: &[String],
  ) -> Result<(), GamepadError> {
    for button in buttons {
      go.press(button)?;
    }

    Ok(())
  }

  fn run_hold<S: Sink, C: Clock>(
    go: &mut LegionGo<S, C>,
    buttons: &[String],
  ) -> Result<(), GamepadError> {
    for button in buttons {
      go.hold(button)?;
    }

    Ok(())
  }

  fn run_release<S: Sink, C: Clock>(
    go: &mut LegionGo<S, C>,
    buttons: &[String],
  ) -> Result<(), GamepadError> {
    for button in buttons {
      go.release(button)?;
    }

    Ok(())
  }
}

pub fn read(text: &str) -> Result<Vec<Step>, GamepadError> {
  text
    .lines()
    .enumerate()
    .map(|(number, line)| {
      let Ok(number_2) = fitted::<_, u32>(number);

      Step::read(line)
        .map_err(|fault| GamepadError::AtLine(number_2.within_limits_add(1), Box::new(fault)))
    })
    .collect::<Result<Vec<Option<Step>>, GamepadError>>()
    .map(|steps| steps.into_iter().flatten().collect())
}

pub fn play<S: Sink, C: Clock>(
  go: &mut LegionGo<S, C>,
  text: &str,
) -> Result<Vec<Step>, GamepadError> {
  let steps = read(text)?;

  for step in &steps {
    step.run(go)?;
  }

  Ok(steps)
}

pub const VERBS: &str = "\
  profile <name>            which profile the presses go through
  press <button>...         press and let go
  hold <button>...          press and keep pressing
  release [<button>...]     let go, of everything if nothing is named
  thumbstick left|right <x> <y>
                            push a thumbstick, each axis from -1 to 1
  center left|right         let it go back
  trigger l2|r2 <amount>    pull a trigger, from 0 to 1
  tap [<x> <y>]             a quick touch on the touchpad
  drag <x> <y> <x> <y> [s]  a finger from one place to another
  click down|up             press the touchpad in, and let it out
  wait <seconds>            do nothing for a moment";

#[cfg(test)]
mod tests {
  use super::*;

  fn step(line: &str) -> Result<Option<Step>, GamepadError> {
    Step::read(line)
  }

  #[test]
  fn a_blank_line_and_a_comment_are_nothing() -> Result<(), GamepadError> {
    let blank = step("")?;
    let spaces = step("   ")?;
    let comment = step("# what someone did")?;

    assert_eq!(blank, None);
    assert_eq!(spaces, None);
    assert_eq!(comment, None);

    Ok(())
  }

  #[test]
  fn a_comment_after_a_step_is_still_a_comment() -> Result<(), GamepadError> {
    let press = step("press a  # click")?;

    assert_eq!(press, Some(Step::ButtonPress(vec!["a".to_string()])));

    Ok(())
  }

  #[test]
  fn a_thumbstick_is_the_same_thumbstick_by_either_name() -> Result<(), GamepadError> {
    let short = step("thumbstick left 1 0")?;
    let long = step("thumbstick left-stick 1 0")?;

    assert_eq!(short, long);
    assert_eq!(
      short,
      Some(Step::Thumbstick {
        which: "left-stick".to_string(),
        to: Point { x: 1.0, y: 0.0 },
      })
    );

    Ok(())
  }

  #[test]
  fn releasing_nothing_is_releasing_everything() -> Result<(), GamepadError> {
    let release = step("release")?;

    assert_eq!(release, Some(Step::Release(vec![])));

    Ok(())
  }

  #[test]
  fn a_tap_with_nowhere_named_lands_in_the_middle() -> Result<(), GamepadError> {
    let tap = step("tap")?;

    assert_eq!(
      tap,
      Some(Step::Tap {
        at: Point {
          x: MIDDLE,
          y: MIDDLE
        }
      })
    );

    Ok(())
  }

  #[test]
  fn a_drag_may_say_how_long_it_takes_or_not() -> Result<(), GamepadError> {
    let at_once = step("drag 0 0 10 10")?;
    let slowly = step("drag 0 0 10 10 0.5")?;

    assert_eq!(
      at_once,
      Some(Step::Drag {
        from: Point { x: 0, y: 0 },
        to: Point { x: 10, y: 10 },
        seconds: 0.0,
      })
    );
    assert_eq!(
      slowly,
      Some(Step::Drag {
        from: Point { x: 0, y: 0 },
        to: Point { x: 10, y: 10 },
        seconds: 0.5,
      })
    );

    Ok(())
  }

  #[test]
  fn a_line_that_is_not_a_step_says_which_line_it_was() {
    let read = read("press a\nsqueeze b\n");

    assert!(
      matches!(&read, Err(GamepadError::AtLine(2, inner)) if matches!(inner.as_ref(), GamepadError::NoSuchStep(said) if said == "squeeze")),
      "{read:?}"
    );
  }

  #[test]
  fn a_step_missing_what_it_needs_says_what_is_missing() {
    assert!(matches!(
      Step::read("thumbstick left 1"),
      Err(GamepadError::NotFound("up or down"))
    ));
    assert!(matches!(
        Step::read("wait soon"),
        Err(GamepadError::NotANumber(ref said)) if said == "soon"
    ));
  }

  #[test]
  fn a_wait_that_never_ends_or_never_was_is_not_a_number() {
    for (line, said) in [
      ("wait inf", "inf"),
      ("wait infinity", "infinity"),
      ("wait NaN", "NaN"),
    ] {
      assert!(
        matches!(Step::read(line), Err(GamepadError::NotANumber(ref read)) if read == said),
        "{line}"
      );
    }
  }
}
