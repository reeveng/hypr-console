//! Public navigation between applications. The receiving app owns the meaning
//! of each route. A link carries no executable, document grant or credentials.

use alloc::string::String;
use console_core_never::Never;
use core::fmt;

pub struct Route<'a>(pub &'a str);

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Link {
  application: String,
  route: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidLink;

impl Link {
  #[doc = "Only canonical, bounded, lower-case internal links are accepted."]
  pub fn parse(text: &str) -> Result<Self, InvalidLink> {
    match text.len() {
      13..=266 => {}
      _ => return Err(InvalidLink),
    }

    let (application, route) = text
      .strip_prefix("console://")
      .and_then(|value| value.split_once('/'))
      .ok_or(InvalidLink)?;
    Self::new(application, Route(route))
  }

  pub fn new(application: &str, Route(route): Route<'_>) -> Result<Self, InvalidLink> {
    match (application.len(), route.len()) {
      (1..=63, 1..=192) => {}
      _ => return Err(InvalidLink),
    }

    Self::segment(application)?;

    for part in route.split('/') {
      Self::segment(part)?;
    }

    Ok(Self {
      application: String::from(application),
      route: String::from(route),
    })
  }

  fn segment(text: &str) -> Result<(), InvalidLink> {
    let mut bytes = text.bytes();
    let first = bytes.next();

    match first {
      Some(b'a'..=b'z' | b'0'..=b'9') => {}
      Some(_) | None => return Err(InvalidLink),
    }

    for byte in bytes {
      match byte {
        b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => {}
        _ => return Err(InvalidLink),
      }
    }

    Ok(())
  }

  pub fn application(&self) -> Result<&str, Never> {
    Ok(&self.application)
  }

  pub fn route(&self) -> Result<&str, Never> {
    Ok(&self.route)
  }
}

impl fmt::Display for Link {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(out, "console://{}/{}", self.application, self.route)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::string::ToString;

  #[test]
  fn links_are_canonical_and_bounded() -> Result<(), InvalidLink> {
    let link = Link::new("notes", Route("page/42"))?;
    let parsed = Link::parse(&link.to_string())?;
    assert_eq!(link.to_string(), "console://notes/page/42");
    assert_eq!(parsed, link);

    for text in [
      "file:///etc",
      "console://",
      "console://notes",
      "console://notes/",
      "console://user@notes/show",
      "console://notes//x",
      "console://notes/x/",
      "console://notes/../x",
      "console://notes/%2e",
      "console://notes/x?y=z",
      "console://notes/x#y",
      "console://notes/--help",
      "console://notes/x y",
      "console://notes/x\n",
      "console://Notes/open",
    ] {
      assert_eq!(Link::parse(text), Err(InvalidLink));
    }

    let longest = Link::new(&"a".repeat(63), Route(&"x".repeat(192)))?;
    assert_eq!(Link::parse(&longest.to_string()), Ok(longest));
    assert_eq!(Link::new(&"a".repeat(64), Route("open")), Err(InvalidLink));
    assert_eq!(Link::new("app", Route(&"x".repeat(193))), Err(InvalidLink));
    Ok(())
  }
}
