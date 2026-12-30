//! Numeric keypad buttons and their translated text and keypad symbols.

use crate::icons::Icon;
use crate::page::{
  Active, ButtonPress, Face,
  Face::{Glyph, Written},
  Keysym, Showing,
};
use console_core_never::Never;

#[derive(Clone, Copy, Debug)]
pub struct Button {
  face: Face,
  symbols: &'static [Keysym],
}

impl Button {
  pub fn press(
    self,
    now: Active,
    does: impl Fn(&dyn Showing) + Send + Sync + 'static,
  ) -> Result<ButtonPress, Never> {
    ButtonPress::for_face(self.face, now, does)
  }
}

pub fn command<Command: Copy>(
  rows: &[&[(Button, Command)]],
  symbol: Keysym,
) -> Result<Option<Command>, Never> {
  Ok(
    rows
      .iter()
      .flat_map(|row| row.iter())
      .flat_map(|(button, action)| button.symbols.iter().map(move |key| (*key, *action)))
      .find_map(|(key, action)| (key == symbol).then_some(action)),
  )
}

pub const CLEAR: Button = Button {
  face: Written("AC"),
  symbols: &[Keysym::Clear, Keysym::Delete],
};
pub const SIGN: Button = Button {
  face: Written("\u{b1}"),
  symbols: &[Keysym::plusminus],
};
pub const PERCENT: Button = Button {
  face: Written("%"),
  symbols: &[Keysym::percent],
};
pub const DIVIDE: Button = Button {
  face: Written("\u{f7}"),
  symbols: &[Keysym::slash, Keysym::division, Keysym::KP_Divide],
};
pub const SEVEN: Button = Button {
  face: Written("7"),
  symbols: &[Keysym::_7, Keysym::KP_7],
};
pub const EIGHT: Button = Button {
  face: Written("8"),
  symbols: &[Keysym::_8, Keysym::KP_8],
};
pub const NINE: Button = Button {
  face: Written("9"),
  symbols: &[Keysym::_9, Keysym::KP_9],
};
pub const MULTIPLY: Button = Button {
  face: Written("\u{d7}"),
  symbols: &[Keysym::asterisk, Keysym::multiply, Keysym::KP_Multiply],
};
pub const FOUR: Button = Button {
  face: Written("4"),
  symbols: &[Keysym::_4, Keysym::KP_4],
};
pub const FIVE: Button = Button {
  face: Written("5"),
  symbols: &[Keysym::_5, Keysym::KP_5],
};
pub const SIX: Button = Button {
  face: Written("6"),
  symbols: &[Keysym::_6, Keysym::KP_6],
};
pub const SUBTRACT: Button = Button {
  face: Written("\u{2212}"),
  symbols: &[Keysym::minus, Keysym::KP_Subtract],
};
pub const ONE: Button = Button {
  face: Written("1"),
  symbols: &[Keysym::_1, Keysym::KP_1],
};
pub const TWO: Button = Button {
  face: Written("2"),
  symbols: &[Keysym::_2, Keysym::KP_2],
};
pub const THREE: Button = Button {
  face: Written("3"),
  symbols: &[Keysym::_3, Keysym::KP_3],
};
pub const ADD: Button = Button {
  face: Written("+"),
  symbols: &[Keysym::plus, Keysym::KP_Add],
};
pub const ZERO: Button = Button {
  face: Written("0"),
  symbols: &[Keysym::_0, Keysym::KP_0],
};
pub const POINT: Button = Button {
  face: Written("."),
  symbols: &[
    Keysym::period,
    Keysym::comma,
    Keysym::KP_Decimal,
    Keysym::KP_Separator,
  ],
};
pub const BACKSPACE: Button = Button {
  face: Glyph(Icon::Backspace),
  symbols: &[Keysym::BackSpace],
};
pub const EQUALS: Button = Button {
  face: Written("="),
  symbols: &[
    Keysym::equal,
    Keysym::KP_Equal,
    Keysym::Return,
    Keysym::KP_Enter,
  ],
};
