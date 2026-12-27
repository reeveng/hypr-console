//! Effect TypeScript handles every operation performed inside a document.
//! Only the search term is user text. Escape it as string contents after
//! choosing the operation, so markers in a query always remain literal.

use alloc::string::{String, ToString};
use console_core_never::Never;

use super::{Event, FindDirection, PageUpdate};

#[path = "../../../generated/console-browser-scripts/tools.rs"]
mod bundle;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextRequest {
  Article(u64),
  Selection(u64),
}

impl TextRequest {
  pub fn script(self) -> Result<String, Never> {
    match self {
      Self::Article(_) => article(),
      Self::Selection(_) => script("selection", String::new()),
    }
  }

  pub fn reply(self, text: String) -> Result<Event, Never> {
    Ok(Event::Update(PageUpdate::Text(self, text)))
  }
}

pub fn article() -> Result<String, Never> {
  script("article", String::new())
}

pub fn find(text: &str, direction: FindDirection) -> Result<String, Never> {
  let action = match direction {
    FindDirection::Next => "find",
    FindDirection::Previous => "previous",
  };
  script(action, text.escape_default().to_string())
}

pub fn zoom(percent: u16) -> Result<String, Never> {
  script("zoom", percent.to_string())
}

pub fn stop() -> Result<String, Never> {
  script("stop", String::new())
}

fn script(action: &str, input: String) -> Result<String, Never> {
  Ok(
    bundle::SCRIPT
      .replace("__CONSOLE_ACTION__", action)
      .replace("__CONSOLE_INPUT__", &input),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn search_data_stays_inside_one_string_literal() {
    let Ok(search) = find("\"\\\n\u{2028}__CONSOLE_ACTION__", FindDirection::Previous);
    assert!(search.contains(r#""previous","\"\\\n\u{2028}__CONSOLE_ACTION__""#));
    assert!(!search.contains("__CONSOLE_INPUT__"));
  }
}
