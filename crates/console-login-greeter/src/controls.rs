//! Shared controls for the lock screen and update approval.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_color::palette::Wearing;
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_device_lock_configuration::{Method, Preferences};
use console_input_configuration::bindings::{
  self, Chord, FOCUS_LEFT, FOCUS_RIGHT, Focus, KeyConfiguration, Shortcuts, Tasks,
};
use console_login_window::password::Password;
use console_operating_system_atomic_writes::{Effect, Reader};
use console_panel_user_interface::keys::TabMotion;
use console_panel_user_interface::strip::{self, Stop};
use console_panel_user_interface::ui::shapes::{Edge, Font, Panel, Round, Shape, Text, Weight};
use console_panel_user_interface::ui::surface::{
  KeyPress, KeyPressKind, Keysym, PhysicalKeyPress,
};
use std::path::Path;

use crate::picture::{FONT, from_the_room};

const TABS_Y: i32 = 427;
const TAB_WIDTH: i32 = 130;
const TAB_GAP: i32 = 138;

pub const FINGERPRINT: Rectangle<i32> = Rectangle {
  origin: Point { x: 70, y: 224 },
  size: Size {
    width: 300,
    height: 40,
  },
};
pub const PASSWORD_LABEL: Rectangle<i32> = Rectangle {
  origin: Point { x: 0, y: 45 },
  size: Size {
    width: 440,
    height: 40,
  },
};
pub const PASSWORD_FIELD: Rectangle<i32> = Rectangle {
  origin: Point { x: 2, y: 97 },
  size: Size {
    width: 436,
    height: 40,
  },
};

const KEYS: [&str; 4] = [
  "1 2 3 4 5 6 7 8 9 0",
  "q w e r t y u i o p",
  "a s d f g h j k l",
  "z x c v b n m , . /",
];
const SHIFTED: [&str; 4] = [
  "! @ # $ % ^ & * ( )",
  "Q W E R T Y U I O P",
  "A S D F G H J K L",
  "Z X C V B N M < > ?",
];
const SYMBOLS: [&str; 4] = [
  "1 2 3 4 5 6 7 8 9 0",
  r#"- _ = + [ ] { } \ |"#,
  r#"; : ' " ` ~ @ # $ %"#,
  "< > ? ! ^ & * ( )",
];

pub enum Style {
  Highlighted,
  Ordinary,
}

impl Style {
  pub fn for_tab(current: Option<Method>, method: Method) -> Result<Self, Never> {
    Ok(match (current, method) {
      (Some(Method::Fingerprint), Method::Fingerprint)
      | (Some(Method::Pattern), Method::Pattern)
      | (Some(Method::Password), Method::Password) => Self::Highlighted,
      _ => Self::Ordinary,
    })
  }
}

pub enum TabInput {
  Switch(TabMotion),
  Consumed,
  Continue,
}

pub enum TabChoice {
  Fixed,
  Multiple,
}

impl TabChoice {
  pub fn from_methods(methods: impl Iterator<Item = Method>) -> Result<Self, Never> {
    Ok(match methods.take(2).count() {
      0 | 1 => Self::Fixed,
      2.. => Self::Multiple,
    })
  }
}

pub struct MethodTabs {
  shortcuts: Shortcuts<TabMotion>,
  shortcut_key: Option<u32>,
}

impl Default for MethodTabs {
  fn default() -> Self {
    let Ok(tabs) = Self::bindings().run(&mut Tasks::default());
    tabs
  }
}

impl MethodTabs {
  #[must_use = "this effect does nothing until it is run"]
  pub fn configured<Dependency: Preferences>() -> impl Effect<Self, Never, Dependency> {
    |services: &mut Dependency| {
      let Ok(home) = console_device_locations::home().run(services.places());

      match home {
        Some(directory) => Self::for_home(&directory).run(services.files()),
        None => Ok(Self::default()),
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn for_home<Files: Reader>(home: &Path) -> impl Effect<Self, Never, Files> {
    move |files: &mut Files| {
      let Ok(mut tasks) = bindings::for_home(home).run(files);
      Self::bindings().run(&mut tasks)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn bindings<Dependency: KeyConfiguration>() -> impl Effect<Self, Never, Dependency> {
    |configuration: &mut Dependency| {
      let Ok(shortcuts) = bindings::shortcuts([
        (FOCUS_LEFT, TabMotion::Previous(1)),
        (FOCUS_RIGHT, TabMotion::Next),
      ])
      .run(configuration);
      Ok(Self {
        shortcuts,
        shortcut_key: None,
      })
    }
  }

  pub fn key(
    &mut self,
    press: PhysicalKeyPress,
    methods: TabChoice,
    current: Option<Method>,
  ) -> Result<TabInput, Never> {
    let same_key = Equality::from(self.shortcut_key == Some(press.code));

    match (press.translated.kind, same_key) {
      (KeyPressKind::Repeated, Equality::Equal) => return Ok(TabInput::Consumed),
      (KeyPressKind::Initial, Equality::Equal) => self.shortcut_key = None,
      (KeyPressKind::Initial, Equality::Unequal) => {}
      (KeyPressKind::Repeated, Equality::Unequal) => return Ok(TabInput::Continue),
    }

    self.resolve(press, methods, current)
  }

  fn resolve(
    &mut self,
    press: PhysicalKeyPress,
    methods: TabChoice,
    current: Option<Method>,
  ) -> Result<TabInput, Never> {
    let focus = match (methods, current) {
      (TabChoice::Fixed, _) => return Ok(TabInput::Continue),
      (TabChoice::Multiple, Some(Method::Password)) => Focus::Text,
      (TabChoice::Multiple, Some(Method::Fingerprint | Method::Pattern) | None) => {
        Focus::Navigation
      }
    };
    let Ok(found) = self.shortcuts.action(
      Chord {
        code: press.code,
        depressed: press.depressed_modifiers,
      },
      focus,
    );
    Ok(match found {
      Some(motion) => {
        self.shortcut_key = Some(press.code);
        TabInput::Switch(motion)
      }
      None => TabInput::Continue,
    })
  }
}

pub fn method_for_tab(
  mut methods: impl Iterator<Item = Method> + Clone,
  current: Option<Method>,
  motion: TabMotion,
) -> Result<Option<Method>, Never> {
  let Ok(count) = fitted(methods.clone().count());
  let from = match methods.clone().position(|method| Some(method) == current) {
    Some(position) => {
      let Ok(at) = fitted(position);
      Stop::Tab(at)
    }
    None => Stop::Outside,
  };
  let Ok(target) = strip::switched(count, from, motion);

  Ok(match target {
    Some(tab) => {
      let Ok(at) = index(tab);
      methods.nth(at)
    }
    None => None,
  })
}

pub const fn bounds(origin: Point<i32>, width: i32) -> Result<Rectangle<i32>, Never> {
  Ok(Rectangle {
    origin,
    size: Size { width, height: 40 },
  })
}

#[must_use = "iterators are lazy and must be consumed"]
pub fn tabs(
  mut methods: impl Iterator<Item = Method>,
) -> Result<impl Iterator<Item = (Method, Rectangle<i32>)>, Never> {
  let starting_tabs = match (methods.next(), methods.next()) {
    (Some(first), Some(second)) => [Some(first), Some(second)],
    (Some(_) | None, None) | (None, Some(_)) => [None, None],
  };
  let positions =
    (0_i32..).map(|slot| 13_i32.within_limits_add(TAB_GAP.within_limits_multiply(slot)));
  Ok(
    starting_tabs
      .into_iter()
      .flatten()
      .chain(methods)
      .zip(positions)
      .map(|(method, x)| {
        let Ok(area) = bounds(Point { x, y: TABS_Y }, TAB_WIDTH);
        (method, area)
      }),
  )
}

#[derive(Clone, Copy)]
pub enum Key {
  Type(char),
  Shift,
  Symbols,
  Erase(Erasure),
  Submit,
}

#[derive(Clone, Copy)]
pub enum Erasure {
  Character,
  Word,
}

pub enum CredentialKey {
  Scan,
  Password(Key),
  Pattern,
  Ignore,
}

pub fn credential_key(method: Method, press: KeyPress) -> Result<CredentialKey, Never> {
  Ok(match (method, press.key) {
    (Method::Pattern, _) => CredentialKey::Pattern,
    (Method::Fingerprint, Keysym::Return | Keysym::KP_Enter | Keysym::space) => {
      CredentialKey::Scan
    }
    (Method::Fingerprint, _) => CredentialKey::Ignore,
    (Method::Password, _) => return password_key(press),
  })
}

fn password_key(press: KeyPress) -> Result<CredentialKey, Never> {
  let key = match (press.key, press.modifiers & KeyPress::CONTROL) {
    (Keysym::Return | Keysym::KP_Enter, _) => Key::Submit,
    (Keysym::BackSpace, 0) => Key::Erase(Erasure::Character),
    (Keysym::BackSpace, _) => Key::Erase(Erasure::Word),
    (symbol, _) => {
      let Ok(letter) = symbol.char();
      return Ok(letter.map_or(CredentialKey::Ignore, |value| {
        CredentialKey::Password(Key::Type(value))
      }));
    }
  };

  Ok(CredentialKey::Password(key))
}

pub enum PasswordChange {
  Typed,
  Adjusted,
  Submit,
}

pub struct KeyControl {
  pub action: Key,
  pub label: &'static str,
  pub area: Rectangle<i32>,
}

#[derive(Default)]
pub enum PasswordKeyboard {
  #[default]
  Letters,
  Shifted,
  Symbols,
}

impl PasswordKeyboard {
  pub fn apply(&mut self, password: &mut Password, key: Key) -> Result<PasswordChange, Never> {
    let Ok(()) = match key {
      Key::Type(letter) => {
        let Ok(()) = password.push(letter);
        return Ok(PasswordChange::Typed);
      }
      Key::Shift => self.shift(),
      Key::Symbols => self.symbols(),
      Key::Erase(unit) => return Self::erase(password, unit),
      Key::Submit => return Ok(PasswordChange::Submit),
    };
    Ok(PasswordChange::Adjusted)
  }

  fn erase(password: &mut Password, unit: Erasure) -> Result<PasswordChange, Never> {
    let Ok(()) = match unit {
      Erasure::Word => password.erase_previous_word(),
      Erasure::Character => password.erase(),
    };
    Ok(PasswordChange::Adjusted)
  }

  pub fn shift(&mut self) -> Result<(), Never> {
    *self = match self {
      Self::Shifted => Self::Letters,
      Self::Letters | Self::Symbols => Self::Shifted,
    };

    Ok(())
  }

  pub fn symbols(&mut self) -> Result<(), Never> {
    *self = match self {
      Self::Symbols => Self::Letters,
      Self::Letters | Self::Shifted => Self::Symbols,
    };

    Ok(())
  }

  #[must_use]
  pub fn controls(&self, submit: &'static str) -> Result<Vec<KeyControl>, Never> {
    let Ok(rows) = self.rows();
    let mut keys = Vec::new();

    for (row, y) in rows.into_iter().zip([147, 194, 241, 288]) {
      let Ok(()) = Self::letter_row(&mut keys, row, y);
    }

    for (x, y, width, label, action) in [
      (2, 335, 70, "Shift", Key::Shift),
      (76, 335, 94, "Symbols", Key::Symbols),
      (174, 335, 143, "Space", Key::Type(' ')),
      (321, 335, 117, "Backspace", Key::Erase(Erasure::Character)),
      (154, 381, 132, submit, Key::Submit),
    ] {
      let Ok(area) = bounds(Point { x, y }, width);
      keys.push(KeyControl {
        label,
        area,
        action,
      });
    }

    Ok(keys)
  }

  fn rows(&self) -> Result<[&'static str; 4], Never> {
    Ok(match self {
      Self::Letters => KEYS,
      Self::Shifted => SHIFTED,
      Self::Symbols => SYMBOLS,
    })
  }

  fn letter_row(keys: &mut Vec<KeyControl>, row: &'static str, y: i32) -> Result<(), Never> {
    for (label, x) in row.split_whitespace().zip((2..440).step_by(44)) {
      match label.chars().next() {
        Some(character) => {
          let Ok(area) = bounds(Point { x, y }, 41);
          keys.push(KeyControl {
            label,
            area,
            action: Key::Type(character),
          });
        }
        None => {}
      }
    }

    Ok(())
  }
}

pub fn panel(
  canvas: Size<u32>,
  wearing: &Wearing,
  bounds: Rectangle<i32>,
  (style, label): (Style, &str),
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Ok(at) = from_the_room(canvas, bounds.origin);
  let Ok(corner) = bounds.end();
  let Ok(end) = from_the_room(canvas, corner);
  let size = Size {
    width: end.x.abs_diff(at.x),
    height: end.y.abs_diff(at.y),
  };
  let Ok((fill, ink)) = panel_fill(wearing, style);
  let font = Font {
    family: FONT.to_owned(),
    height: ::core::primitive::u32::wrapping_div(size.height.within_limits_multiply(55), 100),
  };
  let Ok(measured) = console_panel_user_interface::ui::painting::measure_text(
    console_panel_user_interface::ui::painting::Run {
      said: label,
      weight: Weight::Plain,
      width: size.width,
    },
    &font,
  );

  let left = {
    let outcome_left = i32::try_from(::core::primitive::u32::wrapping_div(
      size.width.within_limits_subtract(measured.width),
      2,
    ));

    match outcome_left {
      Ok(matched_left) => matched_left,
      Err(_horizontal_offset_exceeds_coordinate_range) => return Ok(()),
    }
  };

  let top = {
    let outcome_top = i32::try_from(::core::primitive::u32::wrapping_div(
      size.height.within_limits_subtract(measured.height),
      2,
    ));

    match outcome_top {
      Ok(matched_top) => matched_top,
      Err(_vertical_offset_exceeds_coordinate_range) => return Ok(()),
    }
  };

  shapes.extend([
    Shape::Panel(Panel {
      at,
      size,
      round: Round(::core::primitive::u32::wrapping_div(size.height, 5)),
      fill,
      edge: Edge::None,
    }),
    Shape::Text(Text {
      at: Point {
        x: at.x.within_limits_add(left),
        y: at.y.within_limits_add(top),
      },
      width: size.width,
      said: label.to_owned(),
      weight: Weight::Plain,
      font,
      ink,
    }),
  ]);
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn space_is_text_only_in_the_password_field() {
    let Ok(space) = KeyPress::unmodified(Keysym::space);
    assert!(matches!(
      credential_key(Method::Fingerprint, space),
      Ok(CredentialKey::Scan)
    ));
    assert!(matches!(
      credential_key(Method::Password, space),
      Ok(CredentialKey::Password(Key::Type(' ')))
    ));
    assert!(matches!(
      credential_key(Method::Pattern, space),
      Ok(CredentialKey::Pattern)
    ));
  }

  #[test]
  fn password_edits_distinguish_backspace_from_word_erasure() {
    let Ok(back) = KeyPress::unmodified(Keysym::BackSpace);
    let Ok(word) = KeyPress::with_modifiers(Keysym::BackSpace, KeyPress::CONTROL);
    let Ok(enter) = KeyPress::unmodified(Keysym::KP_Enter);
    assert!(matches!(
      password_key(back),
      Ok(CredentialKey::Password(Key::Erase(Erasure::Character)))
    ));
    assert!(matches!(
      password_key(word),
      Ok(CredentialKey::Password(Key::Erase(Erasure::Word)))
    ));
    assert!(matches!(
      password_key(enter),
      Ok(CredentialKey::Password(Key::Submit))
    ));
  }
}

fn panel_fill(
  wearing: &Wearing,
  style: Style,
) -> Result<(console_core_color::Oklch, console_core_color::Oklch), Never> {
  match style {
    Style::Highlighted => strip::Control::Focused.colors(wearing),
    Style::Ordinary => Ok((wearing.panel, wearing.text)),
  }
}
