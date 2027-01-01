//! Resolve keyboard, controller and search input against the current focus.

use super::activation::{Selecting, carried_out, narrowed, selecting};
use super::adjustments::{Restored, nudge_level, restore_running};
use super::pointer::answered;
use super::prompts::{cancel_confirmation, leaned, submit_answer, toggle_secret};
use super::{
  BEFORE_THE_FIRST_ROW, CardModel, Framing, Highlight, Leaving, Opened, Outcome, PageViewport,
  Reveal, SearchFocus, Selection, State, nth, pressed,
};
use crate::keys::{Driving, Meaning};
use crate::page::{Action, ActionOutcome, Beside, Nudged, Row, Step, walked};
use crate::strip;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_highlight::Activation;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_draw_surface::{KeyPress, KeyPressKind};
use console_input_text::Typed;

#[must_use]
pub(crate) fn stepped_onto(
  meaning: Meaning,
  before: Option<u32>,
  state: &State,
) -> Result<Option<u32>, Never> {
  let moved = state.at.reject(|at| Some(*at) == before);

  Ok(match meaning {
    Meaning::Step(_) => moved,
    Meaning::None
    | Meaning::Choose
    | Meaning::More
    | Meaning::Nudge(_)
    | Meaning::Tab(_)
    | Meaning::Close
    | Meaning::Abandon => None,
  })
}

pub(crate) fn apply_meaning(
  state: &mut CardModel,
  meaning: Meaning,
  rows: &[Row],
) -> Result<Outcome, Never> {
  match meaning {
    Meaning::None => Ok(Outcome::None),
    Meaning::Close | Meaning::Abandon => close_selection(state, rows),
    Meaning::Tab(step) => step_tab(state, step),
    Meaning::Choose => activate_focus(state),
    Meaning::Step(_) | Meaning::Nudge(_) | Meaning::More => adjust_focus(state, rows, meaning),
  }
}

fn activate_focus(state: &mut CardModel) -> Result<Outcome, Never> {
  match state.leaving {
    Leaving::Standing => Ok(Outcome::Closing),
    Leaving::No => choose_focus(state),
  }
}

fn adjust_focus(state: &mut CardModel, rows: &[Row], meaning: Meaning) -> Result<Outcome, Never> {
  match (state.leaving, meaning) {
    (Leaving::Standing, _) => {
      state.leaving = Leaving::No;
      Ok(Outcome::Redrawn)
    }
    (Leaving::No, Meaning::Step(step)) => step_row(state, rows, step),
    (Leaving::No, Meaning::Nudge(step)) => nudge_focus(state, rows, step),
    (Leaving::No, Meaning::More) => row_action(Activation::Focused, state.at, Selection::Else),
    (Leaving::No, _) => Ok(Outcome::None),
  }
}

fn close_selection(state: &mut CardModel, rows: &[Row]) -> Result<Outcome, Never> {
  let Ok(restored) = restore_running(&mut state.adjustment, rows);

  match restored {
    Restored::Yes => return Ok(Outcome::Redrawn),
    Restored::No => {}
  }

  let Ok(mode) = selecting(state, rows);

  Ok(match (mode, state.opened) {
    (Selecting::Yes, _) => {
      state.selected = Vec::new();

      Outcome::Redrawn
    }
    (Selecting::No, Opened::Expanded) => {
      state.opened = Opened::No;

      Outcome::Redrawn
    }
    (Selecting::No, Opened::No) => {
      let Ok(page) = nth(&state.pages, state.here);

      page
        .and_then(|page_2| page_2.back.as_ref())
        .map_or(Outcome::Closing, |_| Outcome::Back)
    }
  })
}

fn step_row(state: &mut CardModel, rows: &[Row], step: i32) -> Result<Outcome, Never> {
  state.adjustment = None;
  let from = match state.at {
    Some(at) => {
      let Ok(from) = fitted::<u32, i32>(at);

      from
    }
    None => BEFORE_THE_FIRST_ROW,
  };
  let Ok(going) = walked(rows, from, Step(step));
  let landed = match u32::try_from(going) {
    Ok(landed) => landed,
    Err(_before_first) => return Ok(Outcome::None),
  };

  state.at = Some(landed);
  state.beside = Beside::No;

  let Ok(()) = column_kept(state, rows, landed);

  Ok(Outcome::Redrawn)
}

fn step_tab(state: &mut CardModel, step: i32) -> Result<Outcome, Never> {
  state.adjustment = None;
  let from = match state.leaving {
    Leaving::Standing => strip::Stop::Outside,
    Leaving::No => strip::Stop::Tab(state.here),
  };
  let Ok(many) = fitted(state.pages.len());
  let Ok(going) = strip::along(many, from, step);

  match going {
    strip::Stop::Outside => state.leaving = Leaving::Standing,
    strip::Stop::Tab(index) => {
      let Ok(()) = stood_on(state, index);
    }
  }

  Ok(Outcome::Redrawn)
}

fn choose_focus(state: &mut CardModel) -> Result<Outcome, Never> {
  let selection = match state.beside {
    Beside::Yes => Selection::Else,
    Beside::No => Selection::Chose,
  };

  let at = match state.at {
    Some(index) => {
      state.beside = Beside::No;
      Some(index)
    }
    None => None,
  };

  row_action(Activation::Focused, at, selection)
}

fn nudge_focus(state: &mut CardModel, rows: &[Row], step: i32) -> Result<Outcome, Never> {
  let Ok(focus) = match state.at {
    Some(at) => Ok(Some(at)),
    None => first_selectable_row(rows),
  };

  match focus {
    None => Ok(Outcome::None),
    Some(at) => {
      state.at = Some(at);

      nudge_row(state, rows, at, step)
    }
  }
}

fn nudge_row(state: &mut CardModel, rows: &[Row], at: u32, step: i32) -> Result<Outcome, Never> {
  let Ok(found) = nth(rows, at);
  let row = match found {
    Some(row) => row,
    None => return Ok(Outcome::None),
  };

  match &row.buttons {
    Some(across) => {
      let Ok(from) = pressed(state, at, row);
      let Ok(last) = fitted::<_, u32>(across.presses.len().within_limits_subtract(1));

      nudge_button(state, at, step, (from, last))
    }
    None => {
      let Ok(wears) = crate::page::wears(row);
      let Ok(holds) = crate::page::holds(row);
      let Ok(nudged) = crate::page::nudged(state.beside, wears, holds, step);

      apply_nudge(state, rows, at, step, nudged)
    }
  }
}

fn nudge_button(
  state: &mut CardModel,
  at: u32,
  step: i32,
  (from, last): (u32, u32),
) -> Result<Outcome, Never> {
  let going = match step.cmp(&0) {
    std::cmp::Ordering::Greater => from.within_limits_add(1).min(last),
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => from.within_limits_subtract(1),
  };
  state.pressing = Some((at, going));

  Ok(match going.cmp(&from) {
    std::cmp::Ordering::Equal => Outcome::None,
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Outcome::Redrawn,
  })
}

fn apply_nudge(
  state: &mut CardModel,
  rows: &[Row],
  at: u32,
  step: i32,
  nudged: Nudged,
) -> Result<Outcome, Never> {
  match nudged {
    Nudged::Stand => {
      state.beside = Beside::Yes;
      Ok(Outcome::Redrawn)
    }
    Nudged::Back => {
      state.beside = Beside::No;
      Ok(Outcome::Redrawn)
    }
    Nudged::None => Ok(Outcome::None),
    Nudged::Level => nudge_level(rows, at, step, &mut state.adjustment),
  }
}

pub(super) fn first_selectable_row(rows: &[Row]) -> Result<Option<u32>, Never> {
  let Ok(first) = walked(rows, BEFORE_THE_FIRST_ROW, Step(1));

  Ok(match first {
    BEFORE_THE_FIRST_ROW => None,
    _ => {
      let Ok(at) = fitted::<i32, u32>(first);

      Some(at)
    }
  })
}

pub(super) fn selectable_row(rows: &[Row], at: u32) -> Result<Option<u32>, Never> {
  let Ok(candidate) = nth(rows, at);
  let Ok(interaction) = match candidate {
    Some(row) => row.interaction(),
    None => Ok(Action::None),
  };

  Ok(match interaction {
    Action::Yes => Some(at),
    Action::None => None,
  })
}

pub(super) fn row_highlight(state: &State, row: &Row, at: u32) -> Result<Highlight, Never> {
  let Ok(interaction) = row.interaction();

  Ok(match (state.at == Some(at), interaction) {
    (true, Action::Yes) => Highlight::Yes,
    (false, _) | (true, Action::None) => Highlight::No,
  })
}

#[must_use]
pub(super) fn row_action(
  activation: Activation<u32>,
  focused: Option<u32>,
  selection: Selection,
) -> Result<Outcome, Never> {
  let Ok(target) = activation.resolve(|| focused, Some);

  Ok(match (target, selection) {
    (Some(row), Selection::Chose) => Outcome::Activate(row, Selection::Chose),
    (Some(row), Selection::Else) => Outcome::Activate(row, Selection::Else),
    (None, _) => Outcome::None,
  })
}

pub(crate) fn driving(state: &State) -> Result<Driving, Never> {
  match (&state.sure, &state.asking) {
    (Some(_), _) => return Ok(Driving::Sure),
    (None, Some(_)) => return Ok(Driving::Question),
    (None, None) => {}
  }

  let Ok(search) = state.search();

  Ok(match (search, state.search_focus) {
    (Some(_), SearchFocus::Input) => Driving::Search,
    (None, _) | (Some(_), SearchFocus::Rows) => Driving::Panel,
  })
}

#[doc = "Escape may navigate back or dismiss a picker, even when the same Back handler would close an app at its root."]
pub(super) fn pressed_here(
  state: &mut CardModel,
  rows: &[Row],
  press: KeyPress,
  meaning: Meaning,
  driving: Driving,
) -> Result<ActionOutcome, Never> {
  match (press.kind, meaning) {
    (
      KeyPressKind::Repeated,
      Meaning::Abandon | Meaning::Choose | Meaning::Close | Meaning::More,
    ) => return Ok(ActionOutcome::Stay),
    _ => {}
  }

  match driving {
    Driving::Question => question_press(state, rows, press, meaning),
    Driving::Sure => confirmation_press(state, rows, meaning),
    Driving::Panel | Driving::Search => panel_press(state, rows, press, (meaning, driving)),
  }
}

fn question_press(
  state: &mut CardModel,
  rows: &[Row],
  press: KeyPress,
  meaning: Meaning,
) -> Result<ActionOutcome, Never> {
  match meaning {
    Meaning::Abandon => state.asking = None,
    Meaning::Choose => {
      let Ok(()) = submit_answer(state, rows);
    }
    Meaning::More => {
      let Ok(()) = toggle_secret(state);
    }
    Meaning::None => {
      let Ok(()) = type_answer(state, press);
    }
    Meaning::Close | Meaning::Nudge(_) | Meaning::Step(_) | Meaning::Tab(_) => {}
  }

  Ok(ActionOutcome::Stay)
}

fn type_answer(state: &mut CardModel, press: KeyPress) -> Result<(), Never> {
  match &mut state.asking {
    Some(prompt) => {
      let Ok(_changed) = prompt.typed.typed_press(press);
    }
    None => {}
  }

  Ok(())
}

fn confirmation_press(
  state: &mut CardModel,
  rows: &[Row],
  meaning: Meaning,
) -> Result<ActionOutcome, Never> {
  match meaning {
    Meaning::Abandon => {
      let Ok(()) = cancel_confirmation(state);
    }
    Meaning::Nudge(step) => {
      let Ok(()) = leaned(state, step);
    }
    Meaning::Choose => return answered(state, rows, Activation::Focused),
    Meaning::Close | Meaning::None | Meaning::More | Meaning::Step(_) | Meaning::Tab(_) => {}
  }

  Ok(ActionOutcome::Stay)
}

fn panel_press(
  state: &mut CardModel,
  rows: &[Row],
  press: KeyPress,
  (meaning, driving): (Meaning, Driving),
) -> Result<ActionOutcome, Never> {
  match (meaning, driving) {
    (Meaning::Abandon, Driving::Search) => {
      let Ok(()) = state.focus_search(SearchFocus::Rows);
    }
    (Meaning::None, _) => {
      let Ok(()) = search_key(state, rows, press);
    }
    _ => return pressed_here_apply_meaning(state, rows, meaning),
  }

  Ok(ActionOutcome::Stay)
}

fn pressed_here_apply_meaning(
  state: &mut CardModel,
  rows: &[Row],
  meaning: Meaning,
) -> Result<ActionOutcome, Never> {
  match (&state.asking, &state.sure) {
    (None, None) => {}
    (Some(_), _) | (None, Some(_)) => return Ok(ActionOutcome::Stay),
  }

  let Ok(told) = apply_meaning(state, meaning, rows);
  let Ok(outcome) = carried_out(state, rows, told);

  Ok(match (meaning, state.framing) {
    (Meaning::Abandon, Framing::Window) => ActionOutcome::Stay,
    _ => outcome,
  })
}

fn search_key(state: &mut CardModel, rows: &[Row], press: KeyPress) -> Result<(), Never> {
  let Ok(search) = state.search();
  let focus = search.map(|_| state.search_focus);

  match focus {
    Some(active) => search_press(state, rows, press, active),
    None => Ok(()),
  }
}

fn search_press(
  state: &mut CardModel,
  rows: &[Row],
  press: KeyPress,
  search_focus: SearchFocus,
) -> Result<(), Never> {
  use crate::keys::panel::{self, Search};
  let Ok(shortcut) = panel::search(press);

  match (search_focus, shortcut, press.kind) {
    (focus, Search::Next | Search::Previous, KeyPressKind::Initial) => {
      search_key_for_initial(state, focus)
    }
    (SearchFocus::Rows, Search::Start, KeyPressKind::Initial) => {
      state.focus_search(SearchFocus::Input)
    }
    (SearchFocus::Input, _, _) => {
      let Ok(changed) = state.typed.typed_press(press);

      search_key_with_changed(state, rows, changed)
    }
    (SearchFocus::Rows, _, _) => Ok(()),
  }
}

fn search_key_for_initial(state: &mut CardModel, focus: SearchFocus) -> Result<(), Never> {
  let next = match focus {
    SearchFocus::Input => SearchFocus::Rows,
    SearchFocus::Rows => SearchFocus::Input,
  };
  state.focus_search(next)
}

fn search_key_with_changed(
  state: &mut CardModel,
  rows: &[Row],
  changed: Typed,
) -> Result<(), Never> {
  match changed {
    Typed::Edited => narrowed(state, rows),
    Typed::Moved | Typed::None => Ok(()),
  }
}

fn column_kept(state: &mut CardModel, rows: &[Row], landed: u32) -> Result<(), Never> {
  let Ok(row) = nth(rows, landed);
  let across = row.and_then(|row_2| row_2.buttons.as_ref());

  match (state.pressing, across) {
    (Some((_, which)), Some(across_2)) => {
      let Ok(last) = fitted::<_, u32>(across_2.presses.len().within_limits_subtract(1));

      state.pressing = Some((landed, which.min(last)));
    }
    (Some(_), None) | (None, _) => {}
  }

  Ok(())
}

pub(super) fn stood_on(state: &mut CardModel, which: u32) -> Result<(), Never> {
  let Ok(former) = index(state.here);
  let Ok(next) = index(which);

  match state.page_viewports.get_mut(former) {
    Some(view) => {
      *view = PageViewport {
        at: state.at,
        scroll: state.scroll,
      }
    }
    None => {}
  }

  let restored = match state.page_viewports.get(next) {
    Some(view) => *view,
    None => PageViewport::default(),
  };
  state.opened = Opened::No;
  state.leaving = Leaving::No;
  state.here = which;
  state.at = restored.at;
  state.scroll = restored.scroll;
  state.reveal = restored.at.map_or(Reveal::Focus, |_| Reveal::Scrolled);
  state.beside = Beside::No;
  state.selected = Vec::new();
  let Ok(()) = state.focus_search(SearchFocus::Input);

  Ok(())
}
