//! Dispatch row actions, selection changes and page callbacks.

use super::adjustments::{PickedArguments, picked};
use super::prompts::{Confirmed, Sure, cancel_confirmation};
use super::{
  AfterClose, CardModel, DESELECT_ALL, Outcome, RowActivation, SELECT_ALL, Selected, Selection,
  after_close, effects, nth, pressed,
};
use crate::marks;
use crate::page::{ActionOutcome, Confirmation, Handler, Row};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::index;

pub(super) fn took(state: &mut CardModel, rows: &[Row], at: u32) -> Result<ActionOutcome, Never> {
  let which = match at.checked_sub(1) {
    Some(index) => index,
    None => {
      let Ok(()) = cancel_confirmation(state);
      return Ok(ActionOutcome::Stay);
    }
  };

  match state.sure.take().map(|sure| sure.then) {
    None => Ok(ActionOutcome::Stay),
    Some(Confirmed::Discard(_)) => Ok(ActionOutcome::Close),
    Some(Confirmed::Run(then)) => {
      let Ok(()) = effects::dispatch(state, rows, effects::Source::Focused, |showing, _| {
        then(showing, which);
      });
      Ok(ActionOutcome::Stay)
    }
  }
}

pub(super) fn narrowed(state: &mut CardModel, rows: &[Row]) -> Result<(), Never> {
  let Ok(page) = nth(&state.pages, state.here);
  let sought = page.and_then(|page_2| page_2.sought.clone());

  let sought_3 = match sought {
    Some(sought_2) => sought_2,
    None => return Ok(()),
  };

  let Ok(()) = effects::dispatch(state, rows, effects::Source::Focused, |showing, model| {
    let Ok(typed) = model.typed.text();
    (sought_3.then)(showing, typed);
  });

  state.at = None;
  state.scroll = 0;

  Ok(())
}

pub(super) fn carried_out(
  state: &mut CardModel,
  rows: &[Row],
  told: Outcome,
) -> Result<ActionOutcome, Never> {
  match told {
    Outcome::Closing => Ok(ActionOutcome::Close),
    Outcome::Back => back_action(state, rows),
    Outcome::Activate(at, selection) => acted(state, rows, at, selection),
    Outcome::Picked { row, which } => {
      let Ok(()) = picked(state, rows, PickedArguments { at: row, which });
      Ok(ActionOutcome::Stay)
    }
    Outcome::Redrawn | Outcome::None => Ok(ActionOutcome::Stay),
  }
}

fn back_action(state: &mut CardModel, rows: &[Row]) -> Result<ActionOutcome, Never> {
  let Ok(page) = nth(&state.pages, state.here);
  let back = page.and_then(|current| current.back.clone());

  match back {
    Some(callback) => effects::dispatch(state, rows, effects::Source::Focused, |showing, _| {
      callback(showing)
    }),
    None => Ok(ActionOutcome::Close),
  }
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the seek position is a dimensionless fraction of a recording's duration"
  )
)]
pub(super) fn sought(
  state: &mut CardModel,
  rows: &[Row],
  at: u32,
  fraction: f64,
) -> Result<(), Never> {
  let Ok(row) = nth(rows, at);

  let seek = match row.and_then(|row_2| row_2.seek.as_ref()) {
    Some(seek) => seek,
    None => return Ok(()),
  };

  effects::dispatch(state, rows, effects::Source::Focused, |showing, _| {
    seek(showing, fraction);
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Selecting {
  Yes,
  No,
}

impl From<bool> for Selecting {
  fn from(selecting: bool) -> Self {
    match selecting {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

pub(super) fn selected_of(state: &CardModel, row: &Row) -> Result<Selected, Never> {
  Ok(Selected::from(
    row
      .key
      .as_ref()
      .is_some_and(|key| state.selected.contains(key)),
  ))
}

fn still_selected(state: &CardModel, rows: &[Row]) -> Result<Vec<String>, Never> {
  let there: std::collections::BTreeSet<&String> =
    rows.iter().flat_map(|row| row.key.as_ref()).collect();

  Ok(
    state
      .selected
      .iter()
      .reject(|key| !there.contains(key))
      .cloned()
      .collect(),
  )
}

pub(super) fn selecting(state: &CardModel, rows: &[Row]) -> Result<Selecting, Never> {
  let Ok(page) = nth(&state.pages, state.here);
  let acts = page.is_some_and(|page_2| !page_2.selecting.is_empty());
  let Ok(still) = still_selected(state, rows);

  Ok(match still.as_slice() {
    [] => Selecting::No,
    [_, ..] => Selecting::from(acts),
  })
}

fn toggled(state: &mut CardModel, key: &str) -> Result<(), Never> {
  match Selected::from(state.selected.iter().any(|held| held == key)) {
    Selected::Yes => state.selected.retain(|held| held != key),
    Selected::No => state.selected.push(key.to_string()),
  }

  Ok(())
}

fn asked_what_to_do(state: &mut CardModel, rows: &[Row]) -> Result<(), Never> {
  let Ok(page) = nth(&state.pages, state.here);
  let acts: Vec<crate::page::Selecting> = match page {
    Some(page_2) => page_2.selecting.clone(),
    None => return Ok(()),
  };
  let Ok(keys) = still_selected(state, rows);
  let every: Vec<String> = rows.iter().flat_map(|row| row.key.clone()).collect();
  let answers = std::iter::once(marks::CANCEL.to_string())
    .chain(acts.iter().map(|act| act.says.clone()))
    .chain([SELECT_ALL.to_string(), DESELECT_ALL.to_string()])
    .collect();
  let question = format!("{} Selected", keys.len());

  let then: Confirmation = Box::new(move |showing, which| {
    let Ok(which_2) = index(which);

    match (acts.get(which_2), which_2 == acts.len()) {
      (Some(act), _) => {
        (act.act)(showing, &keys);
        showing.select(Vec::new());
      }
      (None, true) => showing.select(every),
      (None, false) => showing.select(Vec::new()),
    }
  });

  state.sure = Some(Sure {
    question,
    about: String::new(),
    answers,
    at: 0,
    then: Confirmed::Run(then),
  });

  Ok(())
}

fn acted(
  state: &mut CardModel,
  rows: &[Row],
  at: u32,
  what: Selection,
) -> Result<ActionOutcome, Never> {
  let Ok(target) = nth(rows, at);
  let row = match target {
    Some(row) => row,
    None => return Ok(ActionOutcome::Stay),
  };
  let Ok(mode) = selecting(state, rows);

  match (mode, what, &row.key) {
    (Selecting::Yes, Selection::Chose, Some(key)) => {
      let Ok(()) = toggled(state, key);
      Ok(ActionOutcome::Stay)
    }
    (Selecting::Yes, Selection::Else, _) => {
      let Ok(()) = asked_what_to_do(state, rows);
      Ok(ActionOutcome::Stay)
    }
    (Selecting::Yes, Selection::Chose, None) | (Selecting::No, _, _) => {
      activate_row(state, rows, (at, row), what)
    }
  }
}

fn activate_row(
  state: &mut CardModel,
  rows: &[Row],
  (at, row): (u32, &Row),
  what: Selection,
) -> Result<ActionOutcome, Never> {
  let Ok(which) = pressed(state, at, row);
  let Ok(slot) = index(which);
  let press = row
    .buttons
    .as_ref()
    .and_then(|across| across.presses.get(slot));
  let Ok(activation) = effects::dispatch(state, rows, effects::Source::Row(row), |showing, _| {
    let Ok(result) = RowActivation::resolve(row, what, press, showing);
    result
  });

  Ok(match activation {
    RowActivation::Outcome(outcome) => outcome,
    RowActivation::Handoff(work) => {
      state.after_close = Some(work);
      ActionOutcome::Close
    }
  })
}

impl RowActivation {
  fn resolve(
    row: &Row,
    what: Selection,
    press: Option<&crate::page::ButtonPress>,
    showing: &dyn crate::page::Showing,
  ) -> Result<Self, Never> {
    Ok(match (what, press) {
      (Selection::Chose, Some(button)) => Self::Outcome((button.does)(showing)),
      (Selection::Chose, None) => return Self::primary(row, showing),
      (Selection::Else, _) => Self::Outcome(
        row
          .more
          .as_ref()
          .map_or(ActionOutcome::Stay, |more| more(showing)),
      ),
    })
  }

  fn primary(row: &Row, showing: &dyn crate::page::Showing) -> Result<Self, Never> {
    Ok(match &row.does {
      Some(Handler::Call(act)) => Self::Outcome(act(showing)),
      Some(Handler::Run(arguments)) => Self::Handoff(AfterClose::Command(arguments.clone())),
      Some(Handler::AfterClose(work)) => {
        let Ok(next) = after_close(work);
        Self::Handoff(next)
      }
      None => Self::Outcome(ActionOutcome::Stay),
    })
  }
}
