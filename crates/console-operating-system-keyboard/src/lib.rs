//! Portable keyboard effects shared by the desktop and ConsoleOS.
//!
//! Resolve the layout at seat startup with [`layout::configured`]. The seat
//! translates text. Resolve only the actions a surface handles and match
//! them against physical keys. The portable API also accepts fixed tables
//! on systems without a settings store.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
pub use console_core_state_machine::portable::{Effect, run_shared};

pub mod layout;

#[doc = "The first matching binding wins. An empty table disables all shortcuts."]
#[must_use = "this effect does nothing until it is run"]
pub fn lookup<'a, Key, Action>(
  key: Key,
) -> impl Effect<Option<Action>, Never, &'a [(Key, Action)]>
where
  Key: PartialEq + 'a,
  Action: Copy + 'a,
{
  move |table: &mut &'a [(Key, Action)]| {
    Ok(
      table
        .iter()
        .find_map(|(pressed, action)| (*pressed == key).then_some(*action)),
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Default)]
  struct Selection(Option<char>);

  impl layout::KeyboardLayout for Selection {
    type Layout = char;

    fn selected(&mut self) -> Result<Option<char>, Never> {
      Ok(self.0.take())
    }
  }

  #[test]
  fn selection_is_read_once_when_the_effect_runs() {
    let request = layout::configured();
    let mut provider = Selection(Some('λ'));
    assert_eq!(request.run(&mut provider), Ok('λ'));
    assert_eq!(layout::configured().run(&mut provider), Ok(char::default()));
  }

  #[test]
  fn matching_uses_the_whole_chord_and_the_first_binding() {
    let chord = (35_u32, 64_u64);
    let bindings = [(chord, "left"), (chord, "right")];
    assert_eq!(run_shared(lookup(chord), &bindings), Ok(Some("left")));
    assert_eq!(run_shared(lookup((35, 0)), &bindings), Ok(None));
    assert_eq!(run_shared(lookup((36, 64)), &bindings), Ok(None));
    let empty: &[(u16, char)] = &[];
    assert_eq!(run_shared(lookup(0x0b), empty), Ok(None));
  }
}
