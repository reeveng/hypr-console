//! Apply control steps and drags and restore interrupted adjustments.

use super::controls::choices_of;
use super::{CardModel, Lands, Outcome, Selection, effects, nth};
use crate::page::{Beside, Control, Holds, Picture, Row};
use console_core_controls::{Adjustment, Asked, Picker, Press, Range, Slider, Way};
use console_core_geometry::{Point, Rectangle};
use console_core_never::Never;

pub(super) struct HeldLevel {
  pub(super) row: u32,
  pub(super) adjustment: Adjustment,
  pub(super) refused: Option<&'static str>,
}

struct SliderLevel<'a> {
  slider: Slider,
  most: std::num::NonZeroU32,
  level: &'a crate::page::Level,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Restored {
  Yes,
  No,
}

fn continuing(held: &Option<HeldLevel>, row: u32) -> Result<Option<Adjustment>, Never> {
  Ok(match held {
    Some(level) => match level.row.cmp(&row) {
      std::cmp::Ordering::Equal => Some(level.adjustment),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => None,
    },
    None => None,
  })
}

pub(super) fn resumed(
  held: &Option<HeldLevel>,
  row: u32,
  slider: Slider,
) -> Result<Adjustment, Never> {
  let Ok(previous) = continuing(held, row);

  match previous {
    Some(adjustment) => Ok(adjustment),
    None => {
      let Ok(current) = slider.at();

      Adjustment::kept(current)
    }
  }
}

fn drag_from(adjustment: Adjustment) -> Result<Adjustment, Never> {
  match adjustment {
    Adjustment::Running { .. } => Ok(adjustment),
    Adjustment::Kept { at } => Adjustment::running(at),
  }
}

fn way_of(step: i32) -> Result<Option<Way>, Never> {
  Ok(match step.cmp(&0) {
    std::cmp::Ordering::Greater => Some(Way::More),
    std::cmp::Ordering::Less => Some(Way::Less),
    std::cmp::Ordering::Equal => None,
  })
}

pub(super) fn carry_out(level: &crate::page::Level, asked: Asked) -> Result<(), Never> {
  match asked {
    Asked::For(arguments) => level(arguments.step),
    Asked::Refused(_) | Asked::Unmoved => {}
  }

  Ok(())
}

pub(super) fn remember(
  held: &mut Option<HeldLevel>,
  row: u32,
  adjustment: Adjustment,
  asked: Asked,
) -> Result<(), Never> {
  *held = Some(HeldLevel {
    row,
    adjustment,
    refused: match asked {
      Asked::Refused(why) => Some(why),
      Asked::For(_) | Asked::Unmoved => None,
    },
  });

  Ok(())
}

fn outcome_of(asked: Asked) -> Result<Outcome, Never> {
  Ok(match asked {
    Asked::For(_) => Outcome::Redrawn,
    Asked::Refused(_) | Asked::Unmoved => Outcome::None,
  })
}

fn nudge_slider(
  held: &mut Option<HeldLevel>,
  at: u32,
  step: i32,
  slider: Slider,
  level: &crate::page::Level,
) -> Result<Outcome, Never> {
  let Ok(way) = way_of(step);
  let way_3 = match way {
    Some(way_2) => way_2,
    None => return Ok(Outcome::None),
  };
  let Ok(most) = slider.most();
  let Ok(range) = Range::through(most);
  let Ok(base) = resumed(held, at, slider);
  let Ok((adjustment, asked)) = base.step(range, way_3);
  let Ok(()) = carry_out(level, asked);
  let Ok(()) = remember(held, at, adjustment, asked);

  outcome_of(asked)
}

pub(super) fn nudge_level(
  rows: &[Row],
  at: u32,
  step: i32,
  held: &mut Option<HeldLevel>,
) -> Result<Outcome, Never> {
  let Ok(found) = nth(rows, at);

  let row = match found {
    Some(row) => row,
    None => {
      *held = None;

      return Ok(Outcome::None);
    }
  };

  nudge_control(row, at, step, held)
}

fn nudge_control(
  row: &Row,
  at: u32,
  step: i32,
  held: &mut Option<HeldLevel>,
) -> Result<Outcome, Never> {
  let Ok(holds) = crate::page::holds(row);
  let Ok(toward) = heading(step);

  match holds {
    Holds::Control(Control::Slider(slider)) => adjust_slider(row, slider, at, step, held),
    Holds::Control(Control::Switch(switch)) => {
      *held = None;
      let Ok(answer) = switch.moved(toward);
      switch_outcome(answer, at)
    }
    Holds::Choices => {
      *held = None;
      let Ok(answer) = chosen_toward(row, toward);
      choice_outcome(answer, at)
    }
    Holds::Level => {
      *held = None;
      adjust_level(row, step)
    }
    Holds::None => {
      *held = None;
      Ok(Outcome::None)
    }
  }
}

fn adjust_slider(
  row: &Row,
  slider: Slider,
  at: u32,
  step: i32,
  held: &mut Option<HeldLevel>,
) -> Result<Outcome, Never> {
  match row.level.as_ref() {
    Some(level) => nudge_slider(held, at, step, slider, level),
    None => {
      *held = None;
      Ok(Outcome::None)
    }
  }
}

fn heading(step: i32) -> Result<console_core_highlight::Heading, Never> {
  let toward = match ::core::cmp::Ord::cmp(
    &::core::convert::identity(step),
    &::core::convert::identity(0),
  ) {
    ::core::cmp::Ordering::Greater => console_core_highlight::Heading::Right,
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {
      console_core_highlight::Heading::Left
    }
  };

  Ok(toward)
}

fn adjust_level(row: &Row, step: i32) -> Result<Outcome, Never> {
  match row.level.as_ref() {
    Some(level) => {
      level(step);

      Ok(Outcome::Redrawn)
    }
    None => Ok(Outcome::None),
  }
}

fn switch_outcome<T>(
  answer: console_core_controls::Answer<T>,
  at: u32,
) -> Result<Outcome, Never> {
  Ok(match answer {
    console_core_controls::Answer::Now(_) => Outcome::Activate(at, Selection::Chose),
    console_core_controls::Answer::Same | console_core_controls::Answer::Passes => Outcome::None,
  })
}

fn choice_outcome(answer: console_core_controls::Answer<u32>, at: u32) -> Result<Outcome, Never> {
  Ok(match answer {
    console_core_controls::Answer::Now(which) => Outcome::Picked { row: at, which },
    console_core_controls::Answer::Same | console_core_controls::Answer::Passes => Outcome::None,
  })
}

fn chosen_toward(
  row: &Row,
  toward: console_core_highlight::Heading,
) -> Result<console_core_controls::Answer<u32>, Never> {
  match &row.choices {
    Some(choices) => {
      let Ok(measured) = choices_of(choices);

      Picker {
        choices: &measured,
        chosen: choices.chosen,
      }
      .moved(toward)
    }
    None => Ok(console_core_controls::Answer::Passes),
  }
}

fn chosen_under(
  row: &Row,
  (press, frame): (Press, Rectangle<i32>),
) -> Result<console_core_controls::Answer<u32>, Never> {
  match &row.choices {
    Some(choices) => {
      let Ok(measured) = choices_of(choices);

      Picker {
        choices: &measured,
        chosen: choices.chosen,
      }
      .pressed(press, frame)
    }
    None => Ok(console_core_controls::Answer::Passes),
  }
}

pub(super) fn press_picker(
  state: &mut CardModel,
  rows: &[Row],
  row: u32,
  (press, frame): (Press, Rectangle<i32>),
) -> Result<(), Never> {
  state.at = Some(row);
  state.beside = Beside::No;
  let Ok(found) = nth(rows, row);

  match found {
    Some(found_2) => {
      let Ok(answer) = chosen_under(found_2, (press, frame));

      match answer {
        console_core_controls::Answer::Now(which) => {
          let Ok(()) = picked(state, rows, PickedArguments { at: row, which });
        }
        console_core_controls::Answer::Same | console_core_controls::Answer::Passes => {}
      }
    }
    ::core::option::Option::None => {}
  }

  Ok(())
}

pub(super) fn picked(
  state: &mut CardModel,
  rows: &[Row],
  PickedArguments { at, which }: PickedArguments,
) -> Result<(), Never> {
  let Ok(found) = nth(rows, at);
  let choose = found
    .and_then(|row| row.choices.as_ref())
    .map(|choices| &choices.choose);

  match choose {
    Some(choose_2) => effects::dispatch(state, rows, effects::Source::Focused, |showing, _| {
      choose_2(showing, which);
    }),
    None => Ok(()),
  }
}

pub(super) struct PickedArguments {
  pub(super) at: u32,
  pub(super) which: u32,
}

fn slider_and_level(rows: &[Row], at: u32) -> Result<Option<SliderLevel<'_>>, Never> {
  let Ok(row) = nth(rows, at);
  let carried = row.map(|row_2| (row_2.control, row_2.level.as_ref()));

  Ok(match carried {
    Some((Some(Control::Slider(slider)), Some(level))) => {
      let Ok(most) = slider.most();

      Some(SliderLevel {
        slider,
        most,
        level,
      })
    }
    Some((Some(Control::Slider(_)), None) | (Some(Control::Switch(_)) | None, _)) | None => None,
  })
}

pub(super) fn slide(
  rows: &[Row],
  at: u32,
  (press, frame): (Press, Rectangle<i32>),
  held: &mut Option<HeldLevel>,
) -> Result<Option<u32>, Never> {
  let Ok(found) = slider_and_level(rows, at);
  let found_3 = match found {
    Some(found_2) => found_2,
    None => return Ok(None),
  };
  let Ok(previous) = resumed(held, at, found_3.slider);
  let Ok(current) = previous.at();
  let Ok(standing) = Slider::new(current, found_3.most);
  let Ok(answer) = standing.pressed(press, frame);
  let landed = match answer {
    console_core_controls::Answer::Now(now) => {
      let Ok(landed) = now.at();

      landed
    }
    console_core_controls::Answer::Same | console_core_controls::Answer::Passes => {
      return Ok(None);
    }
  };
  let Ok(base) = drag_from(previous);
  let Ok(range) = Range::through(found_3.most);
  let Ok((adjustment, asked)) = base.place(range, landed);
  let Ok(()) = carry_out(found_3.level, asked);
  let Ok(()) = remember(held, at, adjustment, asked);

  slider_destination(asked)
}

fn slider_destination(asked: Asked) -> Result<Option<u32>, Never> {
  Ok(match asked {
    Asked::For(arguments) => Some(arguments.at),
    Asked::Refused(_) | Asked::Unmoved => None,
  })
}

#[cfg(test)]
pub(super) fn slid(
  rows: &[Row],
  at: u32,
  press: (Press, Rectangle<i32>),
  held: Option<u32>,
) -> Result<Option<u32>, Never> {
  let mut remembered = match held {
    Some(step) => {
      let Ok(adjustment) = Adjustment::running(step);

      Some(HeldLevel {
        row: at,
        adjustment,
        refused: None,
      })
    }
    None => None,
  };

  slide(rows, at, press, &mut remembered)
}

pub(super) fn keep_adjustment(held: &mut Option<HeldLevel>) -> Result<(), Never> {
  match held.as_mut() {
    Some(level) => {
      let Ok(kept) = level.adjustment.keep();

      level.adjustment = kept;
      level.refused = None;
    }
    None => {}
  }

  Ok(())
}

pub(super) fn restore_running(
  held: &mut Option<HeldLevel>,
  rows: &[Row],
) -> Result<Restored, Never> {
  let (row, running) = match held.as_ref() {
    Some(level) => (level.row, level.adjustment),
    None => return Ok(Restored::No),
  };
  let Ok(restored) = running.restore();

  Ok(match restored {
    Some((adjustment, arguments)) => {
      let Ok(found) = nth(rows, row);

      let callback = found.and_then(|selected| selected.level.as_ref());
      let Ok(()) = restore_level(callback, arguments.step);

      *held = Some(HeldLevel {
        row,
        adjustment,
        refused: None,
      });

      Restored::Yes
    }
    None => Restored::No,
  })
}

fn restore_level(callback: Option<&crate::page::Level>, step: i32) -> Result<(), Never> {
  match callback {
    Some(level) => level(step),
    None => {}
  }

  Ok(())
}

pub(super) fn sliding_under(
  lands: Option<Lands>,
) -> Result<Option<(u32, Rectangle<i32>)>, Never> {
  Ok(match lands {
    Some(Lands::Slider { row, frame }) => Some((row, frame)),
    Some(
      Lands::Row(_)
      | Lands::Answer(_)
      | Lands::Nudge { .. }
      | Lands::Else(_)
      | Lands::ButtonPress { .. }
      | Lands::Seek { .. }
      | Lands::Picker { .. }
      | Lands::Tab(_)
      | Lands::More(_)
      | Lands::Back
      | Lands::Search
      | Lands::Reveal,
    )
    | None => None,
  })
}

pub(super) fn sought_under(
  rows: &[Row],
  at: u32,
  (hit, frame): (Point<i32>, Rectangle<i32>),
) -> Result<Option<f64>, Never> {
  let Ok(row) = nth(rows, at);

  let bar = match row.map(|row_2| &row_2.picture) {
    Some(Picture::Bar(bar)) => *bar,
    Some(
      Picture::None
      | Picture::Space
      | Picture::Named(_)
      | Picture::At(_)
      | Picture::Sleeve(_)
      | Picture::Showing(_)
      | Picture::Playing(_)
      | Picture::Written(_),
    )
    | None => return Ok(None),
  };

  let Ok(slider) = bar.slider();
  let Ok(answer) = slider.pressed(
    Press::Tap(Point {
      x: hit.x,
      y: frame.origin.y,
    }),
    frame,
  );

  Ok(match answer {
    console_core_controls::Answer::Now(landed) => {
      let Ok(fraction) = crate::page::fraction(landed);

      Some(fraction)
    }
    console_core_controls::Answer::Same | console_core_controls::Answer::Passes => None,
  })
}
