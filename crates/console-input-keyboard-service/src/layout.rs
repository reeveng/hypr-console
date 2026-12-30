//! What keys there are, what is written on them, and where they sit.
//!
//! This is the half of a keyboard that no amount of system configuration can
//! supply. `keymap` asks the system's xkb symbols what a key *produces* -- that
//! is the system's business and it has known every alphabet X ships symbols for since
//! before this device existed. What it cannot say is which of forty keys under
//! a thumb carries it, how wide that key is, what is drawn on its face, or
//! which of them is the one that switches alphabets, because xkb describes a
//! hundred-and-four-key board on a desk and this is a strip 260 units tall
//! with no relationship to one.
//!
//! So the arrangement is here and the alphabet is not. Adding a language that
//! fits the latin arrangement is a line in `keymap`; adding one that does not
//! -- Thai fills both shift levels with letters, so its digits and its Esc are
//! on the shelf next door rather than on the arrangement -- is an arrangement
//! of its own, written once, the way every on-screen keyboard that has ever
//! supported a script has had to. What holds that together is a rule rather
//! than a table: the key that changes the language has the way to the numbers
//! beside it, on every arrangement that offers one.
//!
//! ## Where these tables came from
//!
//! The tables in `data/layouts.rs` come from `layout.mobintl.h`, converted rather
//! than retyped. The arrangements are wvkbd's work and this desktop's Thai
//! layer on top of them. The conversion dropped the eight keymaps that used
//! to sit beside them, which are `keymap`'s job now.

use crate::drawing::{LogicalPixels, Rectangle};
use crate::keymap::Layer;
use console_core_geometry::{Containment, Point, Size};

use console_core_never::Never;
use console_core_number_conversion::{Float, fitted};
use console_core_schema::{Effect, Equivalence, Identity, Schema, first_by_key};

pub mod key {
  pub const ESC: u32 = 1;
  pub const ONE: u32 = 2;
  pub const TWO: u32 = 3;
  pub const THREE: u32 = 4;
  pub const FOUR: u32 = 5;
  pub const FIVE: u32 = 6;
  pub const SIX: u32 = 7;
  pub const SEVEN: u32 = 8;
  pub const EIGHT: u32 = 9;
  pub const NINE: u32 = 10;
  pub const ZERO: u32 = 11;
  pub const MINUS: u32 = 12;
  pub const EQUAL: u32 = 13;
  pub const BACKSPACE: u32 = 14;
  pub const TAB: u32 = 15;
  pub const Q: u32 = 16;
  pub const W: u32 = 17;
  pub const E: u32 = 18;
  pub const R: u32 = 19;
  pub const T: u32 = 20;
  pub const Y: u32 = 21;
  pub const U: u32 = 22;
  pub const I: u32 = 23;
  pub const O: u32 = 24;
  pub const P: u32 = 25;
  pub const LEFTBRACE: u32 = 26;
  pub const RIGHTBRACE: u32 = 27;
  pub const ENTER: u32 = 28;
  pub const A: u32 = 30;
  pub const S: u32 = 31;
  pub const D: u32 = 32;
  pub const F: u32 = 33;
  pub const G: u32 = 34;
  pub const H: u32 = 35;
  pub const J: u32 = 36;
  pub const K: u32 = 37;
  pub const L: u32 = 38;
  pub const SEMICOLON: u32 = 39;
  pub const APOSTROPHE: u32 = 40;
  pub const GRAVE: u32 = 41;
  pub const BACKSLASH: u32 = 43;
  pub const Z: u32 = 44;
  pub const X: u32 = 45;
  pub const C: u32 = 46;
  pub const V: u32 = 47;
  pub const B: u32 = 48;
  pub const N: u32 = 49;
  pub const M: u32 = 50;
  pub const COMMA: u32 = 51;
  pub const DOT: u32 = 52;
  pub const SLASH: u32 = 53;
  pub const KPASTERISK: u32 = 55;
  pub const SPACE: u32 = 57;
  pub const KPPLUS: u32 = 78;
  pub const HOME: u32 = 102;
  pub const UP: u32 = 103;
  pub const PAGEUP: u32 = 104;
  pub const LEFT: u32 = 105;
  pub const RIGHT: u32 = 106;
  pub const END: u32 = 107;
  pub const DOWN: u32 = 108;
  pub const PAGEDOWN: u32 = 109;
  pub const DELETE: u32 = 111;
  pub const MENU: u32 = 139;
}

pub mod modifiers {
  pub const NONE: u8 = 0;
  pub const SHIFT: u8 = 1;
  pub const CAPS_LOCK: u8 = 2;
  pub const CONTROL: u8 = 4;
  pub const ALT: u8 = 8;
  pub const SUPER: u8 = 64;
  pub const ALT_GRAPH: u8 = 128;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
  Pad,
  Code { code: u32, held: Option<LayoutKind> },
  Mod(u8),
  Copy { code: u32, shifted: u32 },
  Layout(LayoutKind),
  Back,
  Next,
  Language,
  Symbols,
  Compose,
  EndRow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drops {
  Modifiers,
  None,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "Key::width is a dimensionless ratio to the width of one ordinary key before layout"
  )
)]
pub struct Key {
  pub label: &'static str,
  pub shift: &'static str,
  pub width: f64,
  pub kind: Kind,
  pub scheme: u8,
  pub force: u8,
  pub reset: Drops,
}

impl Key {
  pub const PLAIN: Key = Key {
    label: "",
    shift: "",
    width: 1.0,
    kind: Kind::Pad,
    scheme: 0,
    force: modifiers::NONE,
    reset: Drops::None,
  };
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
  pub keys: &'static [Key],
  pub alphabet: Layer,
  pub name: &'static str,
  pub role: LayoutRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutRole {
  Alphabet,
  Overlay,
}

impl Layout {
  pub fn input_alphabet(
    &self,
  ) -> Result<Option<&'static console_input_alphabets::Alphabet>, Never> {
    use console_core_schema::{Selection, select_first};

    select_first(&console_input_alphabets::EVERY, |alphabet| {
      move |_: &mut ()| {
        let names = [alphabet.width, alphabet.upright];
        let Ok(found) = first_by_key(&names, self.name, |name| *name).run(&mut ());

        Ok(match found {
          Some(_) => Selection::Take(alphabet),
          None => Selection::Skip,
        })
      }
    })
    .run(&mut ())
  }
}

impl LayoutKind {
  pub fn with_role(self, role: LayoutRole) -> Result<Option<Self>, Never> {
    let Ok(layout) = of(self);
    let Ok(relation) = Identity::<LayoutRole>::SCHEMA.equivalent(&layout.role, &role);

    Ok(match relation {
      Equivalence::Equal => Some(self),
      Equivalence::Different => None,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
  pub at: u32,
  pub bounds: Rectangle,
}

pub fn layout_keys(layout: &Layout, room: Size<f64>) -> Result<Vec<Placed>, Never> {
  let Ok(rows) = rows(layout);

  match rows.as_slice() {
    [] => return Ok(Vec::new()),
    [_first, ..] => {}
  }

  let Ok(many) = rows.len().float();

  let deep = room.height / many;
  let mut out = Vec::with_capacity(layout.keys.len());

  for (down, row) in rows.iter().enumerate() {
    let Ok(line) = down.float();
    let bounds = Rectangle {
      origin: Point {
        x: 0.0,
        y: line * deep,
      },
      size: Size {
        width: room.width,
        height: deep,
      },
    };
    let Ok(()) = place_row(row, bounds, &mut out);
  }

  Ok(out)
}

fn place_row(
  row: &[(u32, &'static Key)],
  bounds: Rectangle,
  out: &mut Vec<Placed>,
) -> Result<(), Never> {
  let across: f64 = row.iter().map(|(_, key)| key.width).sum();

  match across.partial_cmp(&0.0) {
    Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal) => return Ok(()),
    Some(core::cmp::Ordering::Greater) | None => {}
  }

  let mut x = bounds.origin.x;

  for (at, key) in row {
    let width = key.width / across * bounds.size.width;
    let placed = Placed {
      at: *at,
      bounds: Rectangle {
        origin: Point {
          x,
          y: bounds.origin.y,
        },
        size: Size {
          width,
          height: bounds.size.height,
        },
      },
    };
    let Ok(()) = place_key(key, placed, out);

    x += width;
  }

  Ok(())
}

fn place_key(key: &Key, place: Placed, out: &mut Vec<Placed>) -> Result<(), Never> {
  match key.kind {
    Kind::Pad => Ok(()),
    Kind::Code { .. }
    | Kind::Mod(_)
    | Kind::Copy { .. }
    | Kind::Layout(_)
    | Kind::Back
    | Kind::Next
    | Kind::Language
    | Kind::Symbols
    | Kind::Compose
    | Kind::EndRow => {
      out.push(place);

      Ok(())
    }
  }
}

pub fn rows(layout: &Layout) -> Result<Vec<Vec<(u32, &'static Key)>>, Never> {
  let mut out: Vec<Vec<(u32, &'static Key)>> = Vec::new();
  let mut row: Vec<(u32, &'static Key)> = Vec::new();

  for (at, key) in layout.keys.iter().enumerate() {
    let Ok(at_2) = fitted::<_, u32>(at);
    let Ok(()) = take_key(key, at_2, &mut row, &mut out);
  }

  let Ok(()) = flush_row(&mut row, &mut out);

  Ok(out)
}

fn take_key(
  key: &'static Key,
  at: u32,
  row: &mut Vec<(u32, &'static Key)>,
  out: &mut Vec<Vec<(u32, &'static Key)>>,
) -> Result<(), Never> {
  match key.kind {
    Kind::EndRow => flush_row(row, out),
    Kind::Pad
    | Kind::Code { .. }
    | Kind::Mod(_)
    | Kind::Copy { .. }
    | Kind::Layout(_)
    | Kind::Back
    | Kind::Next
    | Kind::Language
    | Kind::Symbols
    | Kind::Compose => {
      row.push((at, key));

      Ok(())
    }
  }
}

fn flush_row(
  row: &mut Vec<(u32, &'static Key)>,
  out: &mut Vec<Vec<(u32, &'static Key)>>,
) -> Result<(), Never> {
  match row.len() {
    0 => Ok(()),
    1.. => {
      out.push(std::mem::take(row));

      Ok(())
    }
  }
}

pub fn under(placed: &[Placed], at: Point<f64>) -> Result<Option<Placed>, Never> {
  Ok(placed.iter().find_map(|key| {
    let Ok(position) = key.bounds.contains(at);

    match position {
      Containment::Inside => Some(*key),
      Containment::Outside => None,
    }
  }))
}

fn gap(
  between: std::ops::RangeInclusive<f64>,
  LogicalPixels(point): LogicalPixels,
) -> Result<LogicalPixels, Never> {
  let (low, high) = between.into_inner();
  let distance = match (point < low, point > high) {
    (true, true) | (true, false) => low - point,
    (false, true) => point - high,
    (false, false) => 0.0,
  };

  Ok(LogicalPixels(distance))
}

pub fn toward(
  keys: &[Placed],
  from: Option<u32>,
  step: Point<i32>,
) -> Result<Option<u32>, Never> {
  let selected = match from.and_then(|at| {
    let Ok(placed) = first_by_key(keys, &at, |key| &key.at).run(&mut ());
    placed.copied()
  }) {
    Some(selected) => selected,
    None => return Ok(keys.first().map(|key| key.at)),
  };

  let Rectangle {
    origin: selected_at,
    size: selected_size,
  } = selected.bounds;
  let middle = Point {
    x: selected_at.x + selected_size.width / 2.0,
    y: selected_at.y + selected_size.height / 2.0,
  };

  for side in [SearchSide::Ahead, SearchSide::Behind] {
    let Ok(best) = best_on_side(keys, selected, middle, step, side);

    match best {
      Some(at) => return Ok(Some(at)),
      None => {}
    }
  }

  Ok(None)
}

#[derive(Clone, Copy)]
enum SearchSide {
  Ahead,
  Behind,
}

fn best_on_side(
  keys: &[Placed],
  selected: Placed,
  middle: Point<f64>,
  step: Point<i32>,
  side: SearchSide,
) -> Result<Option<u32>, Never> {
  let candidates = keys.iter().flat_map(|key| {
    let Ok(relation) = Identity::<u32>::SCHEMA.equivalent(&key.at, &selected.at);

    match relation {
      Equivalence::Equal => return None,
      Equivalence::Different => {}
    }

    let Ok((along, score)) = scored(key, selected, middle, step);

    match (side, along.partial_cmp(&0.0)) {
      (SearchSide::Ahead, Some(std::cmp::Ordering::Equal | std::cmp::Ordering::Greater))
      | (SearchSide::Behind, Some(std::cmp::Ordering::Less)) => Some((key.at, score)),
      (SearchSide::Ahead, Some(std::cmp::Ordering::Less))
      | (SearchSide::Behind, Some(std::cmp::Ordering::Equal | std::cmp::Ordering::Greater))
      | (_, None) => None,
    }
  });

  Ok(
    candidates
      .min_by(|one, other| one.1.total_cmp(&other.1))
      .map(|(at, _)| at),
  )
}

fn scored(
  key: &Placed,
  selected: Placed,
  middle: Point<f64>,
  step: Point<i32>,
) -> Result<(f64, f64), Never> {
  let Rectangle { origin, size } = key.bounds;
  let Ok(along) = along(step, origin, size, selected);
  let Ok(across) = across(step, origin, size, middle);

  Ok((along, along + across * 3.0))
}

fn along(
  step: Point<i32>,
  origin: Point<f64>,
  size: Size<f64>,
  selected: Placed,
) -> Result<f64, Never> {
  let selected_at = selected.bounds.origin;
  let selected_size = selected.bounds.size;

  Ok(match step.x.signum() {
    1 => origin.x - (selected_at.x + selected_size.width),
    -1 => selected_at.x - (origin.x + size.width),
    _ => {
      let Ok(along) = vertical_along(step.y, origin, size, selected);

      along
    }
  })
}

fn vertical_along(
  step_y: i32,
  origin: Point<f64>,
  size: Size<f64>,
  selected: Placed,
) -> Result<f64, Never> {
  let selected_at = selected.bounds.origin;
  let selected_size = selected.bounds.size;

  Ok(match ::core::cmp::PartialOrd::partial_cmp(&step_y, &0) {
    Some(::core::cmp::Ordering::Greater) => origin.y - (selected_at.y + selected_size.height),
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {
      selected_at.y - (origin.y + size.height)
    }
  })
}

fn across(
  step: Point<i32>,
  origin: Point<f64>,
  size: Size<f64>,
  middle: Point<f64>,
) -> Result<f64, Never> {
  let Ok(LogicalPixels(across)) = match step.x {
    0 => gap(origin.x..=origin.x + size.width, LogicalPixels(middle.x)),
    _ => gap(origin.y..=origin.y + size.height, LogicalPixels(middle.y)),
  };

  Ok(across)
}

pub fn find_layout(name: &str) -> Result<Option<LayoutKind>, Never> {
  let Ok(found) = first_by_key(&LayoutKind::ALL, name, |which| {
    let Ok(layout) = of(*which);
    layout.name
  })
  .run(&mut ());

  Ok(found.copied())
}

pub fn of(which: LayoutKind) -> Result<&'static Layout, Never> {
  tables::layout(which)
}

#[path = "../data/layouts.rs"]
mod tables;
pub use tables::LayoutKind;

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;

  use super::*;

  type Failure = Box<dyn std::error::Error>;

  const LANDSCAPE: Size<f64> = Size {
    width: 1892.0,
    height: 260.0,
  };

  fn named(name: &str) -> Result<&'static Layout, Failure> {
    let Ok(found) = find_layout(name);
    let which = found.ok_or(format!("no layout called {name}"))?;
    let Ok(layout) = of(which);

    Ok(layout)
  }

  fn rows_by_key(keys: &[Placed]) -> Result<BTreeMap<u32, f64>, Never> {
    Ok(
      keys
        .iter()
        .map(|key| (key.at, key.bounds.origin.y))
        .collect(),
    )
  }

  #[test]
  fn a_direction_crosses_the_row_it_started_on() -> Result<(), Failure> {
    let layout = named("landscape")?;
    let Ok(keys) = layout_keys(layout, LANDSCAPE);
    let Ok(row_of) = rows_by_key(&keys);
    let first = keys.first().ok_or("the landscape layout placed no keys")?;
    let row = first.bounds.origin.y;
    let mut at = first.at;

    for step in 0..8 {
      let Ok(next) = toward(&keys, Some(at), Point { x: 1, y: 0 });

      let next_2 = next.ok_or(format!("nothing to the right at step {step}"))?;

      at = next_2;

      let now = row_of
        .get(&at)
        .ok_or(format!("key {at} was stepped onto and never placed"))?;

      assert_eq!(*now, row, "step {step} left the row it started on");
    }

    Ok(())
  }

  #[test]
  fn up_is_the_row_above_and_not_a_diagonal() -> Result<(), Failure> {
    let layout = named("landscape")?;
    let Ok(keys) = layout_keys(layout, LANDSCAPE);
    let Ok(row_of) = rows_by_key(&keys);
    let lowest = keys
      .iter()
      .max_by(|one, other| one.bounds.origin.y.total_cmp(&other.bounds.origin.y))
      .ok_or("a bottom row")?;
    let bottom = lowest.bounds.origin.y;
    let above = keys
      .iter()
      .map(|key| key.bounds.origin.y)
      .flat_map(|height| (height < bottom).then_some(height))
      .max_by(f64::total_cmp)
      .ok_or("a row above the bottom one")?;

    for key in &keys {
      match key.bounds.origin.y.partial_cmp(&bottom) {
        Some(std::cmp::Ordering::Equal) => check_up(&keys, &row_of, *key, LogicalPixels(above))?,
        Some(std::cmp::Ordering::Less | std::cmp::Ordering::Greater) | None => {}
      }
    }

    Ok(())
  }

  fn check_up(
    keys: &[Placed],
    row_of: &BTreeMap<u32, f64>,
    key: Placed,
    LogicalPixels(above): LogicalPixels,
  ) -> Result<(), Failure> {
    let Ok(up) = toward(keys, Some(key.at), Point { x: 0, y: -1 });
    let higher = up.ok_or("a key above")?;
    let landed = row_of
      .get(&higher)
      .ok_or(format!("key {higher} was stepped onto and never placed"))?;

    assert!(*landed < key.bounds.origin.y, "up went sideways");
    assert_eq!(*landed, above, "up skipped a row");

    Ok(())
  }

  #[test]
  fn a_direction_wraps_rather_than_stopping_at_the_edge() -> Result<(), Failure> {
    let layout = named("landscape")?;
    let Ok(keys) = layout_keys(layout, LANDSCAPE);
    let first = keys.first().ok_or("the landscape layout placed no keys")?;
    let highest = keys
      .iter()
      .min_by(|one, other| one.bounds.origin.y.total_cmp(&other.bounds.origin.y))
      .ok_or("a top row")?;
    let Ok(up) = toward(&keys, Some(highest.at), Point { x: 0, y: -1 });
    let wrapped = up.ok_or("wrapped round")?;
    let Ok(placement) = first_by_key(&keys, &wrapped, |key| &key.at).run(&mut ());
    let landed = placement.ok_or("placed")?;

    assert!(
      landed.bounds.origin.y > first.bounds.origin.y,
      "up from the top row came out at the bottom"
    );

    Ok(())
  }

  #[test]
  fn the_first_direction_lands_somewhere() -> Result<(), Failure> {
    let layout = named("landscape")?;
    let Ok(keys) = layout_keys(layout, LANDSCAPE);
    let first = keys.first().ok_or("the landscape layout placed no keys")?;

    assert_eq!(
      toward(&keys, None, Point { x: 1, y: 0 }),
      Ok(Some(first.at))
    );
    assert_eq!(
      toward(&[], None, Point { x: 1, y: 0 }),
      Ok(None),
      "and an empty layout is not a panic"
    );

    Ok(())
  }

  #[test]
  fn a_wide_key_is_measured_to_its_edge() {
    assert_eq!(
      gap(10.0..=20.0, LogicalPixels(15.0)),
      Ok(LogicalPixels(0.0)),
      "inside the span is no distance at all"
    );
    assert_eq!(gap(10.0..=20.0, LogicalPixels(5.0)), Ok(LogicalPixels(5.0)));
    assert_eq!(
      gap(10.0..=20.0, LogicalPixels(25.0)),
      Ok(LogicalPixels(5.0))
    );
  }

  #[test]
  fn every_arrangement_has_keys_and_an_alphabet() {
    for which in LayoutKind::ALL {
      let Ok(layout) = of(which);

      assert!(!layout.keys.is_empty(), "{} has no keys", layout.name);
      assert!(!layout.name.is_empty(), "a layout with no name");
      assert_eq!(find_layout(layout.name), Ok(Some(which)));
    }
  }

  #[test]
  fn both_orientations_remember_the_same_alphabet_and_overlays_do_not_replace_it()
  -> Result<(), Failure> {
    for alphabet in &console_input_alphabets::EVERY {
      for name in [alphabet.upright, alphabet.width] {
        let layout = named(name)?;
        assert_eq!(layout.role, LayoutRole::Alphabet);
        assert_eq!(layout.input_alphabet(), Ok(Some(alphabet)));
      }
    }

    for which in LayoutKind::ALL {
      let Ok(layout) = of(which);

      match layout.role {
        LayoutRole::Alphabet => {}
        LayoutRole::Overlay => assert_eq!(layout.input_alphabet(), Ok(None), "{}", layout.name),
      }
    }

    Ok(())
  }

  #[test]
  fn the_layers_this_desktop_walks_are_all_there() {
    for name in ["full", "thai", "special", "landscape", "landscapespecial"] {
      assert!(
        match find_layout(name) {
          Ok(found) => found.is_some(),
          Err(_) => false,
        },
        "no layout called {name}"
      );
    }
  }

  #[test]
  fn the_keys_fill_the_surface_without_overlapping() -> Result<(), Failure> {
    let layout = named("full")?;
    let Ok(keys) = layout_keys(
      layout,
      Size {
        width: 1000.0,
        height: 260.0,
      },
    );
    let first = keys.first().ok_or("the full layout placed no keys")?;

    for key in &keys {
      let Rectangle { origin, size } = key.bounds;

      assert!(origin.x >= -0.001, "a key off the left");
      assert!(
        origin.x + size.width <= 1000.001,
        "a key off the right: {key:?}"
      );
      assert!(
        origin.y + size.height <= 260.001,
        "a key below the keyboard: {key:?}"
      );
    }

    let top = first.bounds.size.height / 2.0;

    for step in 0..100_i32 {
      let x = f64::from(step) * 10.0 + 0.5;
      let Ok(found) = under(&keys, Point { x, y: top });

      assert!(found.is_some(), "nothing under {x}");
    }

    Ok(())
  }

  #[test]
  fn a_row_is_shared_out_against_its_own_width() -> Result<(), Failure> {
    let layout = named("full")?;
    let Ok(every) = rows(layout);

    for row in every {
      let across: f64 = row.iter().map(|(_, key)| key.width).sum();

      assert!(across > 0.0, "a row of nothing");
    }

    Ok(())
  }

  #[test]
  fn the_space_bar_is_wider_than_a_letter() -> Result<(), Failure> {
    let layout = named("full")?;
    let space = layout
      .keys
      .iter()
      .find_map(|key| {
        matches!(
          key.kind,
          Kind::Code {
            code: key::SPACE,
            ..
          }
        )
        .then_some(key)
      })
      .ok_or("a space bar")?;

    assert!(space.width > 1.0, "the space bar is one column wide");

    Ok(())
  }

  #[test]
  fn thai_holds_a_second_letter_where_latin_holds_a_capital() -> Result<(), Failure> {
    let thai = named("thai")?;
    let second_letters = thai.keys.iter().flat_map(|key| {
      let Ok(spelling) = Identity::<&str>::SCHEMA.equivalent(&key.shift, &key.label);

      match (key.kind, key.shift, spelling) {
        (Kind::Code { .. }, "", _) => None,
        (Kind::Code { .. }, _, Equivalence::Different) => Some(key),
        _ => None,
      }
    });
    let Ok(doubled) = console_core_number_conversion::fixed_index(second_letters.count());

    assert!(
      doubled > 20,
      "only {} Thai keys carry a second letter",
      doubled
    );

    Ok(())
  }

  #[test]
  fn thai_carries_no_digit_of_its_own() -> Result<(), Failure> {
    let thai = named("thai")?;

    for key in thai.keys {
      assert!(
        key.label.is_empty() || !key.label.as_bytes().iter().all(u8::is_ascii_digit),
        "unexpected digit label {:?}",
        key.label
      );
    }

    Ok(())
  }

  #[test]
  fn the_language_key_always_has_the_numbers_beside_it() -> Result<(), Failure> {
    for which in LayoutKind::ALL {
      check_numbers(which)?;
    }

    Ok(())
  }

  fn check_numbers(which: LayoutKind) -> Result<(), Failure> {
    let Ok(layout) = of(which);
    let Ok(placed_rows) = rows(layout);
    let found = placed_rows
      .iter()
      .zip(0_u32..)
      .flat_map(|(row, line)| row.iter().map(move |(_, key)| (line, *key)))
      .find_map(|(line, key)| matches!(key.kind, Kind::Language).then_some((line, key)));
    let (line, language) = match found {
      Some(found_2) => found_2,
      None => return Ok(()),
    };
    let Ok(line_2) = console_core_number_conversion::index(line);
    let row = placed_rows
      .get(line_2)
      .ok_or("the language key's own row")?;
    let numbers: Vec<&Key> = row
      .iter()
      .map(|(_, key)| *key)
      .flat_map(|key| {
        let Ok(number) = number_key(key);

        number
      })
      .collect();

    assert!(
      !numbers.is_empty(),
      "{} can change language and cannot type a digit",
      layout.name
    );

    check_widths(&numbers, language, layout.name)
  }

  fn number_key(key: &Key) -> Result<Option<&Key>, Never> {
    Ok(match key.kind {
      Kind::Symbols => Some(key),
      Kind::Layout(shelf) => {
        let Ok(layout) = of(shelf);

        match layout.role {
          LayoutRole::Alphabet => None,
          LayoutRole::Overlay => Some(key),
        }
      }
      Kind::Pad
      | Kind::Code { .. }
      | Kind::Mod(_)
      | Kind::Copy { .. }
      | Kind::Back
      | Kind::Next
      | Kind::Language
      | Kind::Compose
      | Kind::EndRow => None,
    })
  }

  fn check_widths(numbers: &[&Key], language: &Key, name: &str) -> Result<(), Failure> {
    for key in numbers {
      assert!(
        (key.width - language.width).abs() < 0.001,
        "on {} the language key is {} wide and the numbers key is {}",
        name,
        language.width,
        key.width,
      );
    }

    Ok(())
  }
}
