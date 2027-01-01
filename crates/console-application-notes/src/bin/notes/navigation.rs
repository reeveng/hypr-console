//! Row zero is New Note. Keyboard navigation can reach it, scrolling stays
//! among existing notes. A confirmation and a pending press are exclusive.
//! The list reloads after trashing, so neither can survive a row reorder.

use super::{Activation, ListPosition, Meaning, Visible};
use console_core_arithmetic::{SignedChange, WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::RejectSome;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use std::cmp::Ordering;

#[derive(Clone, Copy)]
pub(super) struct Navigation {
  pub(super) position: ListPosition,
  pub(super) mode: Mode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
  Browsing,
  Pressed(u32),
  Confirming(u32),
}

pub(super) enum ListInput {
  Key(Meaning),
  Press(Option<u32>),
  Release,
  Interrupted,
  Scroll(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ListAction {
  Open(u32),
  Trash(u32),
  Exit,
  Redraw,
}

impl EffectDependencies for ListAction {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Open(_) => &[Service::FileSystem, Service::Notifications, Service::Input],
      Self::Trash(_) => &[
        Service::FileSystem,
        Service::Process,
        Service::Notifications,
      ],
      Self::Redraw => &[Service::Display],
      Self::Exit => &[],
    })
  }
}

#[derive(Clone, Copy)]
pub(super) struct Rows {
  pub(super) last: u32,
  pub(super) shown: Visible,
}

pub(super) enum Movement {
  Step(i32),
  Scroll(i32),
  Point(u32),
}

pub(super) struct RedrawList;

impl EffectDependencies for RedrawList {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

#[doc = "Owner = Notes list"]
#[doc = "Lifetime = 1 list navigation session"]
#[doc = "Cost = 1 selection and viewport adjustment per move"]
#[doc = "Failure = Scrolling an empty list leaves it unchanged."]
#[doc = "Recovery = Select or step to a visible row."]
#[doc = "Late events = Movement is synchronous and uses the supplied row bounds."]
#[doc = "Authorize Initialize by list view -> none"]
#[doc = "Authorize Request by navigation controls -> RedrawList"]
impl SingleEffectMachine for ListPosition {
  type Input = u32;
  type State = Self;
  type Request = (Movement, Rows);
  type Effect = RedrawList;

  fn initialize(
    selected: &u32,
    _: Option<Self>,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: Self {
        selected: *selected,
        first: 1,
      },
      effect: None,
    })
  }

  fn handle(
    mut state: Self,
    (movement, rows): Self::Request,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    let last = rows.last;
    let row = match movement {
      Movement::Point(row) => row,
      Movement::Step(by) => state.selected.within_limits_add_signed(by).min(last),
      Movement::Scroll(by) => match last {
        0 => {
          return Ok(SingleTransition {
            state,
            effect: None,
          });
        }
        1.. => state.selected.within_limits_add_signed(by).clamp(1, last),
      },
    };
    let Ok(()) = state.stand_on(row, rows.shown);
    Ok(SingleTransition {
      state,
      effect: Some(RedrawList),
    })
  }
}

impl ListPosition {
  fn navigate(&mut self, movement: Movement, rows: Rows) -> Result<Option<ListAction>, Never> {
    let Ok(changed) = self.observe((movement, rows));
    Ok(changed.map(|RedrawList| ListAction::Redraw))
  }

  fn stand_on(&mut self, row: u32, Visible(shown): Visible) -> Result<(), Never> {
    self.selected = row;
    self.first = match (
      row.max(1).cmp(&self.first),
      row.cmp(&self.first.within_limits_add(shown)),
    ) {
      (Ordering::Less, _) => row.max(1),
      (_, Ordering::Equal | Ordering::Greater) => {
        row.within_limits_add(1).within_limits_subtract(shown)
      }
      (_, Ordering::Less) => self.first,
    };
    Ok(())
  }
}

#[doc = "Owner = Notes list controller"]
#[doc = "Lifetime = 1 list view"]
#[doc = "Cost = 1 list action per input"]
#[doc = "Failure = Interrupted presses lose their target."]
#[doc = "Recovery = Restoring the list resets confirmation and press state."]
#[doc = "Late events = A release after interruption cannot open a note."]
#[doc = "Authorize Initialize by list view -> none"]
#[doc = "Authorize Request by list controls -> Exit, Open, Redraw, Trash"]
impl SingleEffectMachine for Navigation {
  type Input = ListPosition;
  type State = Self;
  type Request = (ListInput, Rows);
  type Effect = ListAction;

  fn initialize(
    position: &ListPosition,
    _: Option<Self>,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: Self {
        position: *position,
        mode: Mode::Browsing,
      },
      effect: None,
    })
  }

  fn handle(
    mut state: Self,
    (input, rows): Self::Request,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    let Ok(effect) = match input {
      ListInput::Key(key) => state.key(key, rows),
      ListInput::Press(Some(row)) => state.press(row, rows),
      ListInput::Release => state.release(),
      ListInput::Interrupted | ListInput::Press(None) => state.interrupt(),
      ListInput::Scroll(by) => state.scroll(by, rows),
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Navigation {
  pub(super) fn at(position: ListPosition) -> Result<Self, Never> {
    let Ok(initial) = Self::initialize(&position, None);
    Ok(initial.state)
  }

  pub(super) fn restore(&mut self, previous: ListPosition, last: u32) -> Result<(), Never> {
    let selected = match self.position.selected {
      0 => previous.selected.min(last),
      found => found,
    };
    let first = previous.first.min(selected).max(1);
    self.position = ListPosition { selected, first };
    self.mode = Mode::Browsing;
    Ok(())
  }

  fn press(&mut self, row: u32, rows: Rows) -> Result<Option<ListAction>, Never> {
    match (row, row.cmp(&rows.last)) {
      (0, _) | (_, Ordering::Greater) => self.interrupt(),
      (_, Ordering::Less | Ordering::Equal) => {
        self.mode = Mode::Pressed(row);
        self.position.navigate(Movement::Point(row), rows)
      }
    }
  }

  fn key(&mut self, key: Meaning, rows: Rows) -> Result<Option<ListAction>, Never> {
    match self.mode {
      Mode::Confirming(row) => self.confirm(row, key),
      Mode::Browsing | Mode::Pressed(_) => self.browse(key, rows),
    }
  }

  fn browse(&mut self, key: Meaning, rows: Rows) -> Result<Option<ListAction>, Never> {
    match key {
      Meaning::Step(by) => self.position.navigate(Movement::Step(by), rows),
      Meaning::Choose => self.open(Activation::Focused),
      Meaning::More => self.offer(rows.last),
      Meaning::Close => Ok(Some(ListAction::Exit)),
      Meaning::Abandon | Meaning::None | Meaning::Nudge(_) | Meaning::Tab(_) => Ok(None),
    }
  }

  fn offer(&mut self, last: u32) -> Result<Option<ListAction>, Never> {
    let row = self.position.selected;

    match (row, row.cmp(&last)) {
      (0, _) | (_, Ordering::Greater) => Ok(None),
      (_, Ordering::Less | Ordering::Equal) => {
        self.mode = Mode::Confirming(row);
        Ok(Some(ListAction::Redraw))
      }
    }
  }

  fn confirm(&mut self, row: u32, key: Meaning) -> Result<Option<ListAction>, Never> {
    let effect = match key {
      Meaning::Choose => ListAction::Trash(row),
      Meaning::Close | Meaning::Abandon => ListAction::Redraw,
      Meaning::Step(_) | Meaning::More | Meaning::None | Meaning::Nudge(_) | Meaning::Tab(_) => {
        return Ok(None);
      }
    };
    self.mode = Mode::Browsing;
    Ok(Some(effect))
  }

  fn scroll(&mut self, by: i32, rows: Rows) -> Result<Option<ListAction>, Never> {
    match self.mode {
      Mode::Confirming(_) => Ok(None),
      Mode::Browsing | Mode::Pressed(_) => self.position.navigate(Movement::Scroll(by), rows),
    }
  }

  fn interrupt(&mut self) -> Result<Option<ListAction>, Never> {
    match self.mode {
      Mode::Pressed(_) => self.mode = Mode::Browsing,
      Mode::Browsing | Mode::Confirming(_) => {}
    }

    Ok(None)
  }

  fn release(&mut self) -> Result<Option<ListAction>, Never> {
    match self.mode {
      Mode::Pressed(row) => {
        self.mode = Mode::Browsing;
        self.open(Activation::At(row))
      }
      Mode::Browsing | Mode::Confirming(_) => Ok(None),
    }
  }

  fn open(&self, activation: Activation<u32>) -> Result<Option<ListAction>, Never> {
    let selected = self.position.selected;
    let Ok(row) = activation.resolve(
      || Some(selected),
      |pressed| Some(pressed).reject(|row| *row != selected),
    );
    Ok(row.map(ListAction::Open))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use ListAction::{Open, Redraw, Trash};
  use ListInput::{Interrupted, Key, Press, Release, Scroll};

  const ROWS: Rows = Rows {
    last: 5,
    shown: Visible(2),
  };

  #[test]
  fn confirming_replaces_a_press_and_locks_its_target_until_answered() {
    let Ok(mut navigation) = Navigation::at(ListPosition {
      selected: 0,
      first: 1,
    });
    assert_eq!(navigation.observe((Press(Some(2)), ROWS)), Ok(Some(Redraw)));
    assert_eq!(
      navigation.observe((Key(Meaning::More), ROWS)),
      Ok(Some(Redraw))
    );

    for input in [
      Release,
      Scroll(1),
      Key(Meaning::Step(-1)),
      Interrupted,
      Key(Meaning::More),
    ] {
      assert_eq!(navigation.observe((input, ROWS)), Ok(None));
      assert_eq!(navigation.mode, Mode::Confirming(2));
      assert_eq!(navigation.position.selected, 2);
    }

    assert_eq!(
      navigation.observe((Key(Meaning::Choose), ROWS)),
      Ok(Some(Trash(2)))
    );
    assert_eq!(navigation.mode, Mode::Browsing);
    assert_eq!(
      navigation.observe((Key(Meaning::Choose), ROWS)),
      Ok(Some(Open(2)))
    );
  }

  #[test]
  fn changing_rows_or_cancelling_cannot_confirm_or_replay_a_press() {
    let Ok(mut navigation) = Navigation::at(ListPosition {
      selected: 1,
      first: 1,
    });

    for cancel in [Key(Meaning::Abandon), Key(Meaning::Close), Press(Some(3))] {
      assert_eq!(
        navigation.observe((Key(Meaning::More), ROWS)),
        Ok(Some(Redraw))
      );
      assert_eq!(navigation.observe((cancel, ROWS)), Ok(Some(Redraw)));
      assert_eq!(navigation.observe((Interrupted, ROWS)), Ok(None));
      assert_eq!(navigation.mode, Mode::Browsing);
      assert_eq!(navigation.observe((Release, ROWS)), Ok(None));
    }

    assert_eq!(navigation.observe((Press(Some(3)), ROWS)), Ok(Some(Redraw)));
    assert_eq!(navigation.observe((Scroll(1), ROWS)), Ok(Some(Redraw)));
    assert_eq!(navigation.observe((Release, ROWS)), Ok(None));
    assert_eq!(navigation.observe((Press(Some(4)), ROWS)), Ok(Some(Redraw)));
    assert_eq!(navigation.observe((Release, ROWS)), Ok(Some(Open(4))));
    assert_eq!(navigation.observe((Release, ROWS)), Ok(None));
  }

  #[test]
  fn scrolling_stays_in_the_notes_but_keys_can_reach_new_note() {
    let Ok(mut navigation) = Navigation::at(ListPosition {
      selected: 0,
      first: 1,
    });
    let empty = Rows { last: 0, ..ROWS };
    assert_eq!(navigation.observe((Scroll(1), empty)), Ok(None));
    assert_eq!(navigation.observe((Key(Meaning::More), ROWS)), Ok(None));
    assert_eq!(
      navigation.observe((Key(Meaning::Choose), ROWS)),
      Ok(Some(Open(0)))
    );

    for (input, expected) in [
      (Scroll(20), (5, 4)),
      (Key(Meaning::Step(-2)), (3, 3)),
      (Scroll(-10), (1, 1)),
      (Key(Meaning::Step(-1)), (0, 1)),
    ] {
      assert_eq!(navigation.observe((input, ROWS)), Ok(Some(Redraw)));
      let position = navigation.position;
      assert_eq!((position.selected, position.first), expected);
    }
  }
}
