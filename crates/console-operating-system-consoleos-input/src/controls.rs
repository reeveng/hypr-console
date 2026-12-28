//! Directional bindings for controllers that emit USB keyboard reports.
//! A modal surface owns the complete press until it returns to the desktop.
use crate::tablet::{Edge, Touch};
use console_core_never::Never;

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
  Select(u16),
  Type(u16),
  Move,
}

pub const LABELS: [[&str; 8]; 4] = [
  ["a", "b", "c", "d", "e", "f", "g", "h"],
  ["i", "j", "k", "l", "m", "n", "o", "p"],
  ["q", "r", "s", "t", "u", "v", "w", "x"],
  ["y", "z", "-", "Space", "Erase", "Enter", "0", "Done"],
];

const KEYS: [[u16; 8]; 4] = [
  [4, 5, 6, 7, 8, 9, 10, 11],
  [12, 13, 14, 15, 16, 17, 18, 19],
  [20, 21, 22, 23, 24, 25, 26, 27],
  [28, 29, 45, 44, 42, 40, 39, 41],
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
      Item::Editor => (Desktop, Select(0x3a)),
      Item::Reader => (Desktop, Select(0x3b)),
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
      (Game(points), Input::Key(0x28 | 0x4f..=0x52)) => (Game(points.saturating_add(1)), Paint),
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

  Ok(match KEYS.get(row).and_then(|keys| keys.get(column)) {
    Some(41) => (Mode::Desktop, Action::Restore),
    Some(code) => (Mode::Keyboard, Action::Type(*code)),
    None => (Mode::Keyboard, Action::Consume),
  })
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
          Action::Type(4..=29 | 39 | 40 | 42 | 44 | 45) | Action::Restore
        ));
      }
    }
  }
}
