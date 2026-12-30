//! Directional bindings for controllers that emit USB keyboard reports.
//! A modal surface owns the complete press until it returns to the desktop.
use crate::tablet::{Edge, Touch};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use console_program_contract::services::desktop::controls::{DocumentAction, TextAction};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
  #[default]
  Desktop,
  Choose(Item),
  Keyboard,
  Drag,
  Holding,
  Game(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
  Editor,
  Keyboard,
  Move,
  Game,
  Reader,
}

pub enum Input {
  Key(u16),
  Touch(Touch),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
  Forward,
  Consume,
  Paint,
  Restore,
  Select(DocumentAction),
  Type(TextAction),
  Move,
}

pub const LABELS: [[&str; 8]; 4] = [
  ["a", "b", "c", "d", "e", "f", "g", "h"],
  ["i", "j", "k", "l", "m", "n", "o", "p"],
  ["q", "r", "s", "t", "u", "v", "w", "x"],
  ["y", "z", "-", "Space", "Erase", "Enter", "0", "Done"],
];

impl Item {
  fn next(self) -> Result<Self, Never> {
    Ok(match self {
      Self::Editor => Self::Keyboard,
      Self::Keyboard => Self::Move,
      Self::Move => Self::Game,
      Self::Game => Self::Reader,
      Self::Reader => Self::Editor,
    })
  }

  fn previous(self) -> Result<Self, Never> {
    Ok(match self {
      Self::Editor => Self::Reader,
      Self::Keyboard => Self::Editor,
      Self::Move => Self::Keyboard,
      Self::Game => Self::Move,
      Self::Reader => Self::Game,
    })
  }
}

type Step = (Mode, Action);

impl Item {
  fn open(self) -> Result<Step, Never> {
    use Action::*;
    use Mode::*;

    Ok(match self {
      Item::Editor => (Desktop, Select(DocumentAction::Editor)),
      Item::Reader => (Desktop, Select(DocumentAction::Reader)),
      Item::Keyboard => (Keyboard, Paint),
      Item::Move => (Drag, Paint),
      Item::Game => (Game(0), Paint),
    })
  }

  fn select(self, input: Input) -> Result<Step, Never> {
    use Action::*;
    use Mode::*;

    Ok(match input {
      Input::Key(0x4f | 0x51) => {
        let Ok(next) = self.next();
        (Choose(next), Paint)
      }
      Input::Key(0x50 | 0x52) => {
        let Ok(next) = self.previous();
        (Choose(next), Paint)
      }
      Input::Key(0x28) => return self.open(),
      Input::Touch(_) | Input::Key(_) => (Choose(self), Consume),
    })
  }
}

impl Mode {
  pub fn handle(&mut self, input: Input) -> Result<Action, Never> {
    use Action::*;
    use Input::*;
    use Mode::*;
    let Ok((next, action)) = match (*self, input) {
      (Desktop, Key(0x35)) => Ok((Choose(Item::Editor), Paint)),
      (Desktop, _) => Ok((Desktop, Forward)),
      (_, Key(0x29 | 0x35)) => Ok((Desktop, Restore)),
      (Choose(item), event) => item.select(event),
      (mode, event) => mode.modal(event),
    };
    *self = next;
    Ok(action)
  }

  fn modal(self, input: Input) -> Result<Step, Never> {
    use Action::*;
    use Mode::*;

    Ok(match (self, input) {
      (
        Keyboard,
        Input::Touch(Touch {
          edge: Edge::Press,
          position,
        }),
      ) => return type_key(position),
      (Drag | Holding, Input::Touch(tap)) => return self.drag(tap),
      (Game(points), Input::Key(0x28 | 0x4f..=0x52)) => {
        (Game(points.within_limits_add(1)), Paint)
      }
      _ => (self, Consume),
    })
  }

  fn drag(self, tap: Touch) -> Result<Step, Never> {
    use Action::*;
    use Mode::*;

    Ok(match (self, tap.edge, tap.position.x) {
      (Drag, Edge::Press, 0..8192) => (Holding, Paint),
      (Holding, Edge::Release, 24576..) => (Desktop, Move),
      (Holding, _, _) => (Drag, Paint),
      _ => (self, Consume),
    })
  }
}

fn type_key(point: console_core_geometry::Point<u32>) -> Result<Step, Never> {
  use console_core_number_conversion::index;
  let Ok(row) = index(point.y.div_euclid(8192));
  let Ok(column) = index(point.x.div_euclid(4096));

  let action = match LABELS.get(row).and_then(|keys| keys.get(column)).copied() {
    Some("Done") => return Ok((Mode::Desktop, Action::Restore)),
    Some("Space") => TextAction::Insert(' '),
    Some("Enter") => TextAction::Insert('\n'),
    Some("Erase") => TextAction::Delete,
    Some(label) => match label.chars().next() {
      Some(letter) => TextAction::Insert(letter),
      None => return Ok((Mode::Keyboard, Action::Consume)),
    },
    None => return Ok((Mode::Keyboard, Action::Consume)),
  };
  Ok((Mode::Keyboard, Action::Type(action)))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::Point;

  #[test]
  fn game_owns_all_keys_except_exit() {
    for code in 0..=255 {
      let mut mode = Mode::Game(0);
      let Ok(action) = mode.handle(Input::Key(code));

      match code {
        0x29 | 0x35 => assert_eq!((action, mode), (Action::Restore, Mode::Desktop)),
        0x28 | 0x4f..=0x52 => assert_eq!((action, mode), (Action::Paint, Mode::Game(1))),
        _ => assert_eq!((action, mode), (Action::Consume, Mode::Game(0))),
      }
    }
  }

  #[test]
  fn keyboard_only_emits_text_on_press() {
    for y in [0, 8192, 16384, 24576] {
      for x in (0..32768).step_by(4096) {
        let mut mode = Mode::Keyboard;
        let tap = |edge| {
          Input::Touch(Touch {
            position: Point { x, y },
            edge,
          })
        };
        assert_eq!(mode.handle(tap(Edge::Release)), Ok(Action::Consume));
        let Ok(result) = mode.handle(tap(Edge::Press));
        assert!(matches!(
          result,
          Action::Type(
            TextAction::Insert('a'..='z' | '0' | '-' | ' ' | '\n') | TextAction::Delete
          ) | Action::Restore
        ));
      }
    }
  }
}
