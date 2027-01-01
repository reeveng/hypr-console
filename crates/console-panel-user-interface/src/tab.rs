//! The tab a panel was left on.
//!
//! Opened with a tab named, a panel opens at that one: tapping the battery on
//! the bar arrives at Battery whatever was last looked at. Opened with nothing
//! named, it used to open at the first tab every time, which is the one answer
//! that is right for no one: someone who opened the settings for the Wi-Fi
//! twice running was taken to the battery twice running.
//!
//! So a panel opened with nothing named opens where it was left. A tab that
//! has since gone is a name nothing answers to, and that already opens the
//! first tab rather than nothing at all.

use crate::notes::{self, Note, PanelStorage};
use console_operating_system_atomic_writes::Effect;
use console_core_never::Never;

const TAB: &str = "tab";

#[must_use = "this effect does nothing until it is run"]
pub fn last<Dependency: PanelStorage>(
  program: &str,
) -> impl Effect<Option<String>, Never, Dependency> {
  move |storage: &mut Dependency| {
    let Ok(said) = notes::read(Note {
      program,
      called: TAB,
    })
    .run(storage);

    match said {
      Some(said_2) => read(&said_2),
      None => Ok(None),
    }
  }
}

fn read(said: &str) -> Result<Option<String>, Never> {
  let said_2 = said.trim();

  Ok((!said_2.is_empty()).then(|| said_2.to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Title<'a>(pub &'a str);

#[must_use = "this effect does nothing until it is run"]
pub fn keep<Dependency: PanelStorage>(
  program: &str,
  title: Title<'_>,
) -> impl Effect<(), Never, Dependency> {
  move |storage: &mut Dependency| keep_with(program, title, storage)
}

fn keep_with(
  program: &str,
  title: Title<'_>,
  storage: &mut impl PanelStorage,
) -> Result<(), Never> {
  let Ok(last) = last(program).run(storage);

  match (title.0, last.as_deref().cmp(&Some(title.0))) {
    ("", _) => return Ok(()),
    (_, std::cmp::Ordering::Equal) => return Ok(()),
    (_, std::cmp::Ordering::Less | std::cmp::Ordering::Greater) => {}
  }

  let Ok(()) = notes::write(
    Note {
      program,
      called: TAB,
    },
    &format!("{}\n", title.0),
  )
  .run(storage);

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_name_on_the_tab_is_what_is_read() {
    assert_eq!(read("Wi-Fi\n"), Ok(Some("Wi-Fi".to_string())));
    assert_eq!(read("  Game Mode  "), Ok(Some("Game Mode".to_string())));
  }

  #[test]
  fn a_file_saying_nothing_names_no_tab() {
    assert_eq!(read(""), Ok(None));
    assert_eq!(read("\n  \n"), Ok(None));
  }
}
