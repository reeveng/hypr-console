//! Named keys sent by the window, with their DOM key values and virtual key codes.

use console_core_never::Never;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageKey {
  pub symbol: &'static str,
  pub key: &'static str,
  pub virtual_code: u8,
}

const NAMED: &[(&str, &str, u8)] = &[
  ("BackSpace", "Backspace", 8),
  ("Tab", "Tab", 9),
  ("Return", "Enter", 13),
  ("Escape", "Escape", 27),
  ("Page_Up", "PageUp", 33),
  ("Page_Down", "PageDown", 34),
  ("End", "End", 35),
  ("Home", "Home", 36),
  ("Left", "ArrowLeft", 37),
  ("Up", "ArrowUp", 38),
  ("Right", "ArrowRight", 39),
  ("Down", "ArrowDown", 40),
  ("Delete", "Delete", 46),
];

impl PageKey {
  pub fn named(name: &str) -> Result<Option<Self>, Never> {
    let canonical = match name {
      "KP_Enter" => "Return",
      "ISO_Left_Tab" => "Tab",
      "Prior" => "Page_Up",
      "Next" => "Page_Down",
      other => other,
    };
    Ok(NAMED.iter().find_map(|&(symbol, key, virtual_code)| {
      (symbol == canonical).then_some(Self {
        symbol,
        key,
        virtual_code,
      })
    }))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn keyboard_aliases_have_consistent_names() {
    assert_eq!(PageKey::named("Return"), PageKey::named("KP_Enter"));
    assert_eq!(PageKey::named("Tab"), PageKey::named("ISO_Left_Tab"));
    assert_eq!(PageKey::named("Page_Up"), PageKey::named("Prior"));
    assert_eq!(PageKey::named("Page_Down"), PageKey::named("Next"));
    assert_eq!(
      PageKey::named("Left"),
      Ok(Some(PageKey {
        symbol: "Left",
        key: "ArrowLeft",
        virtual_code: 37
      }))
    );
    assert_eq!(PageKey::named("unrecognized"), Ok(None));
  }
}
