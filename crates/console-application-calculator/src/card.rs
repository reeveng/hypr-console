//! The keypad, drawn.
//!
//! Five rows of keys in the iPhone's order under the number, so a hand that
//! has used a phone's calculator finds the keys where it expects them. Each
//! row is a row of buttons like the music transport: up and down go between
//! rows and keep the column, left and right go along one, A presses, and a
//! finger taps a key where it is. The operator waiting for its second number
//! stays lit, which is how the phone says what the next number is for.
//!
//! The keys fill the card rather than sitting in the middle of it, the
//! operators are tinted and equals is filled, and the number stands at the
//! right above a rule, where the phone puts it. The phone rubs out a digit with
//! a swipe across the number, which a pad cannot make, so backspace takes the
//! place beside equals that the wide nought had.

use console_application_calculator_configuration::Format;
use console_core_arguments::{Command, Operands};
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use console_core_synchronization::nonpoison::unpoison;
use console_panel_user_interface::card::{Card, Door};
use console_panel_user_interface::page::{
  Active, Alignment, ButtonStyle, Headline, KeyOutcome, Keysym, Page, Picture, Row, Rows, Showing,
};
use console_panel_user_interface::ui::keypad;
use console_panel_user_interface::window::PanelCheckpoint;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::sum::{Calculator, Key, Operator, Refresh, Sum};

pub const WHO: &str = "calculator";

const DOOR: &str = "calculator";

const TITLE: &str = "Calculator";

#[derive(Clone)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the retained keypad actions and row reader share one accumulator scoped to the open panel"
  )
)]
struct Keypad(Arc<PanelState>);

struct PanelState {
  sum: Mutex<Sum>,
  writer: Option<PanelCheckpoint<crate::sum::recovery::Calculation>>,
}

impl Keypad {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "each retained key handler and the row reader carry the same per-panel accumulator"
    )
  )]
  fn new(
    previous: Option<Sum>,
    writer: Option<PanelCheckpoint<crate::sum::recovery::Calculation>>,
  ) -> Result<Self, Never> {
    let Ok(initial) = Calculator::initialize(&(), previous);

    Ok(Self(Arc::new(PanelState {
      sum: Mutex::new(initial.state),
      writer,
    })))
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the lock covers a short arithmetic transition or a snapshot clone, with no external calls or waits"
    )
  )]
  fn held(&self) -> Result<MutexGuard<'_, Sum>, Never> {
    Ok(unpoison(self.0.sum.lock()))
  }

  fn press(&self, key: Key) -> Result<Option<Refresh>, Never> {
    let Ok(mut held) = self.held();
    let Ok(refresh) = Calculator::apply_to(&mut held, key);

    match (refresh, &self.0.writer) {
      (Some(Refresh), Some(writer)) => {
        let Ok(value) = held.snapshot();
        let Ok(()) = writer.changed(value);
      }
      (None, _) | (_, None) => {}
    }

    Ok(refresh)
  }

  fn type_key(&self, symbol: Keysym) -> Result<KeyOutcome, Never> {
    let Ok(binding) = keypad::command(&KEYPAD, symbol);

    match binding {
      Some(key) => {
        let Ok(_refresh) = self.press(key);

        Ok(KeyOutcome::Handled)
      }
      None => Ok(KeyOutcome::Ignored),
    }
  }
}

const KEYPAD: [&[(keypad::Button, Key)]; 5] = [
  &[
    (keypad::CLEAR, Key::Clear),
    (keypad::SIGN, Key::Sign),
    (keypad::PERCENT, Key::Percent),
    (keypad::DIVIDE, Key::Operator(Operator::Divide)),
  ],
  &[
    (keypad::SEVEN, Key::Digit(7)),
    (keypad::EIGHT, Key::Digit(8)),
    (keypad::NINE, Key::Digit(9)),
    (keypad::MULTIPLY, Key::Operator(Operator::Multiply)),
  ],
  &[
    (keypad::FOUR, Key::Digit(4)),
    (keypad::FIVE, Key::Digit(5)),
    (keypad::SIX, Key::Digit(6)),
    (keypad::SUBTRACT, Key::Operator(Operator::Subtract)),
  ],
  &[
    (keypad::ONE, Key::Digit(1)),
    (keypad::TWO, Key::Digit(2)),
    (keypad::THREE, Key::Digit(3)),
    (keypad::ADD, Key::Operator(Operator::Add)),
  ],
  &[
    (keypad::ZERO, Key::Digit(0)),
    (keypad::POINT, Key::Point),
    (keypad::BACKSPACE, Key::Backspace),
    (keypad::EQUALS, Key::Equals),
  ],
];

pub const COMMAND: Command = Command {
  name: env!("CARGO_PKG_NAME"),
  about: "a calculator",
  flags: &[],
  operands: Operands::None,
};

pub fn door(_argv: &[String]) -> Result<Door, Never> {
  Door::closing(DOOR)
}

pub fn card(_argv: &[String]) -> Result<Card, Never> {
  card_with_format(Format::Decimal)
}

pub fn card_with_format(format: Format) -> Result<Card, Never> {
  build(format, None, None)
}

pub(crate) fn recoverable(format: Format) -> Result<Card, Never> {
  match PanelCheckpoint::open(Sum::restored) {
    Ok((writer, lifetime, previous)) => {
      let Ok(card) = build(format, previous, Some(writer));
      card.shutting(Box::new(move || lifetime.finish()))
    }
    Err(fault) => {
      console_core_logging::warn!("Calculator recovery unavailable: {fault}");
      card_with_format(format)
    }
  }
}

#[doc = "Use an empty calculator for the shared opening frame. Only live rows display recovered values."]
fn build(
  format: Format,
  previous: Option<Sum>,
  writer: Option<PanelCheckpoint<crate::sum::recovery::Calculation>>,
) -> Result<Card, Never> {
  let Ok(held) = Keypad::new(previous, writer);

  Card::new(move || {
    let Ok(initial) = rows_for(&held, Sum::default(), format);
    let reading = held.clone();
    let Ok(rows) = Rows::immediate(move || {
      let Ok(rows) = rows(&reading, format);

      rows
    });
    let typing = held.clone();
    let Ok(page) =
      Page::new(TITLE, rows).and_then(|page| page.on_key(move |symbol| typing.type_key(symbol)));
    let Ok(ready) = page.meanwhile(move || initial.clone());

    vec![ready]
  })
}

fn press(held: &Keypad, key: Key, showing: &dyn Showing) -> Result<(), Never> {
  let Ok(refresh) = held.press(key);

  match refresh {
    Some(Refresh) => showing.refresh(),
    None => {}
  }

  Ok(())
}

fn rows(held: &Keypad, format: Format) -> Result<Vec<Row>, Never> {
  let sum = {
    let Ok(current) = held.held();

    current.clone()
  };

  rows_for(held, sum, format)
}

fn rows_for(held: &Keypad, sum: Sum, format: Format) -> Result<Vec<Row>, Never> {
  let Ok(shown) = sum.shown_in(format);
  let Ok(above) = sum.above();
  let Ok(lit) = sum.lit();
  let Ok(number) = Row::headline(
    Picture::None,
    Headline {
      title: above,
      big: shown,
      alignment: Alignment::Trailing,
      ..Headline::default()
    },
  );
  let mut rows = vec![number];

  for keys in KEYPAD {
    let mut presses = Vec::new();

    for (cap, key) in keys {
      let pressing = held.clone();
      let key_2 = *key;
      let Ok(now) = rows_for_on_key(lit, key_2);
      let Ok(style) = style_key(key_2);
      let does = move |showing: &dyn Showing| {
        let Ok(()) = press(&pressing, key_2, showing);
      };
      let Ok(button) = cap.press(now, does);
      let Ok(button_2) = button.styled(style);

      presses.push(button_2);
    }

    let Ok(row) = Row::pressing(presses, 0);

    rows.push(row);
  }

  Ok(rows)
}

fn rows_for_on_key(lit: Option<Operator>, key_2: Key) -> Result<Active, Never> {
  Ok(match (key_2, lit) {
    (Key::Operator(operator), Some(waiting)) => Active::from(operator == waiting),
    (Key::Operator(_), None)
    | (
      Key::Digit(_)
      | Key::Point
      | Key::Equals
      | Key::Clear
      | Key::Sign
      | Key::Percent
      | Key::Backspace,
      _,
    ) => Active::No,
  })
}

fn style_key(key_2: Key) -> Result<ButtonStyle, Never> {
  Ok(match key_2 {
    Key::Operator(_) => ButtonStyle::Tinted,
    Key::Equals => ButtonStyle::Filled,
    Key::Digit(_) | Key::Point | Key::Clear | Key::Sign | Key::Percent | Key::Backspace => {
      ButtonStyle::Gray
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_panel_user_interface::card::Finalizer;
  use console_panel_user_interface::page::Nowhere;

  type Failure = Box<dyn std::error::Error>;

  #[derive(Debug, PartialEq, Eq)]
  enum Pressed {
    Yes,
    NoKeyThere,
  }

  fn keypad() -> Result<(Page, Finalizer), Failure> {
    let Ok(Card { build, done, .. }) = card(&[]);
    let mut pages = build();
    let page = pages
      .pop()
      .ok_or("the calculator opened without a keypad")?;

    Ok((page, done))
  }

  fn pressed_on_the_card(page: &Page, (row, which): (u32, u32)) -> Result<Pressed, Never> {
    let Ok(rows) = page.rows.read();
    let Ok(at) = console_core_number_conversion::index(row);
    let Ok(along) = console_core_number_conversion::index(which);
    let press = rows
      .get(at)
      .and_then(|row_2| row_2.buttons.as_ref())
      .and_then(|across| across.presses.get(along));

    Ok(match press {
      Some(press_2) => {
        let _ = (press_2.does)(&Nowhere);

        Pressed::Yes
      }
      None => Pressed::NoKeyThere,
    })
  }

  fn big(page: &Page) -> Result<Option<String>, Never> {
    let Ok(rows) = page.rows.read();

    Ok(
      rows
        .first()
        .and_then(|row| row.headline.as_ref())
        .map(|headline| headline.big.clone()),
    )
  }

  #[test]
  fn number_row_and_numeric_keypad_type_into_the_display() -> Result<(), Failure> {
    let (page, done) = keypad()?;
    let type_key = page.on_key.as_ref().ok_or("missing keyboard input")?;

    for symbol in [
      Keysym::_1,
      Keysym::_2,
      Keysym::_3,
      Keysym::_4,
      Keysym::_5,
      Keysym::_6,
      Keysym::_7,
      Keysym::_8,
      Keysym::_9,
      Keysym::_0,
    ] {
      assert_eq!(type_key(symbol), Ok(KeyOutcome::Handled));
    }

    assert_eq!(big(&page), Ok(Some(String::from("1234567890"))));
    assert_eq!(type_key(Keysym::Left), Ok(KeyOutcome::Ignored));
    assert_eq!(type_key(Keysym::Delete), Ok(KeyOutcome::Handled));

    for symbol in [
      Keysym::KP_1,
      Keysym::KP_2,
      Keysym::KP_Decimal,
      Keysym::KP_5,
      Keysym::KP_Multiply,
      Keysym::KP_2,
      Keysym::KP_Enter,
    ] {
      assert_eq!(type_key(symbol), Ok(KeyOutcome::Handled));
    }

    assert_eq!(big(&page), Ok(Some(String::from("25"))));
    let Ok(()) = done();

    Ok(())
  }

  #[test]
  fn typing_and_tapping_share_one_sum() -> Result<(), Failure> {
    let (page, done) = keypad()?;
    let type_key = page.on_key.as_ref().ok_or("missing keyboard input")?;

    for symbol in [
      Keysym::_1,
      Keysym::_9,
      Keysym::BackSpace,
      Keysym::comma,
      Keysym::_5,
      Keysym::plus,
    ] {
      assert_eq!(type_key(symbol), Ok(KeyOutcome::Handled));
    }

    assert_eq!(pressed_on_the_card(&page, (4, 1)), Ok(Pressed::Yes));
    assert_eq!(type_key(Keysym::equal), Ok(KeyOutcome::Handled));
    assert_eq!(big(&page), Ok(Some(String::from("3.5"))));
    let Ok(()) = done();

    Ok(())
  }

  #[test]
  fn the_keys_on_the_card_do_the_sum_they_say() -> Result<(), Failure> {
    let (page, done) = keypad()?;

    for key in [(3, 2), (3, 3), (2, 0), (5, 3)] {
      assert_eq!(
        pressed_on_the_card(&page, key),
        Ok(Pressed::Yes),
        "no key at {key:?}"
      );
    }

    assert_eq!(
      big(&page),
      Ok(Some(String::from("-1"))),
      "6 \u{2212} 7 = came to something else"
    );
    let Ok(()) = done();

    Ok(())
  }

  #[test]
  fn every_key_on_the_card_says_what_it_does() -> Result<(), Failure> {
    let (page, done) = keypad()?;
    let Ok(rows) = page.rows.read();
    let on_the_card: Vec<_> = rows
      .iter()
      .flat_map(|row| row.buttons.as_ref())
      .map(|across| across.presses.len())
      .collect();
    let on_the_keypad: Vec<_> = KEYPAD.iter().map(|row| row.len()).collect();

    assert_eq!(on_the_card, on_the_keypad);
    let Ok(()) = done();

    Ok(())
  }

  #[test]
  fn the_operator_waiting_is_lit_on_the_card() -> Result<(), Failure> {
    let (page, done) = keypad()?;

    for key in [(4, 0), (2, 3)] {
      assert_eq!(
        pressed_on_the_card(&page, key),
        Ok(Pressed::Yes),
        "no key at {key:?}"
      );
    }

    let Ok(rows) = page.rows.read();
    let across = rows
      .get(2)
      .and_then(|row| row.buttons.as_ref())
      .ok_or("the card lost a row of keys")?;
    let lit: Vec<Active> = across.presses.iter().map(|press| press.now).collect();

    assert_eq!(lit, vec![Active::No, Active::No, Active::No, Active::Yes]);
    let Ok(()) = done();

    Ok(())
  }
}
