//! Which panel this is, said rather than worked out.
//!
//! It was the first argument, and that was true for as long as a panel was a
//! process.
//! The program's own name is the layer-shell namespace the compositor reports,
//! and four things read it back: the bar lights an icon by it, the daemon
//! knows a picker is up by it, the tab a panel was left on is filed under it,
//! and every line in the timing file says which surface it was about. One
//! process drawing several panels in turn has no such name, and the one name
//! it does have is the host's.
//!
//! So it is said at the top of an opening and read wherever the old call was.
//! A thread-local for the reason `opening` is one: everything that asks
//! happens on the loop that draws, and a name reachable from the thread the
//! rows are gathered on is a name that needs a lock.
//!
//! Nothing said is still the first argument, which is what a panel drawn by its own
//! program has always been, and is what every test and every fallback gets
//! without asking for it.

use console_core_iteration::reject::*;
use std::cell::Cell;
use std::path::Path;

use console_core_never::Never;

const NO_ONE: &str = "console-panel";

thread_local! {
    static WHOSE: Cell<Option<String>> = const { Cell::new(None) };
}

pub fn set_owner(who: &str) -> Result<(), Never> {
  let said = match who.len() {
    0 => None,
    1.. => Some(who.to_string()),
  };

  WHOSE.with(|held| held.set(said));

  Ok(())
}

pub fn no_one() -> Result<(), Never> {
  WHOSE.with(|held| held.set(None));

  Ok(())
}

pub fn name() -> Result<String, Never> {
  let said = WHOSE.with(|held| {
    let owner = held.take();
    let copy = owner.clone();
    held.set(owner);
    copy
  });

  match said {
    Some(said_2) => Ok(said_2),
    None => argv0(),
  }
}

#[cfg_attr(
  all(not(test), dylint_lib = "explicit108_owned_host_operations"),
  expect(
    explicit108_owned_host_operations,
    reason = "the standalone panel fallback uses the invocation basename as its public namespace, including when started through an alias"
  )
)]
pub fn argv0() -> Result<String, Never> {
  let invoked = std::env::args_os()
    .next()
    .and_then(|argv0| {
      Path::new(&argv0)
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
    })
    .reject(|name| name.is_empty());

  Ok(match invoked {
    Some(whose) => whose,
    None => NO_ONE.to_string(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn what_was_said_is_what_is_read() {
    let Ok(()) = set_owner("settings-panel");

    assert_eq!(name(), Ok("settings-panel".to_string()));

    let Ok(()) = no_one();
  }

  #[test]
  fn one_opening_does_not_leave_its_name_behind() {
    let Ok(()) = set_owner("launcher");
    let Ok(()) = no_one();
    let Ok(argv0) = argv0();

    assert_eq!(
      name(),
      Ok(argv0),
      "the next opening would draw under the last one's name"
    );
  }

  #[test]
  fn a_name_that_says_nothing_is_not_a_name() {
    let Ok(()) = set_owner("");
    let Ok(argv0) = argv0();

    assert_eq!(name(), Ok(argv0));
  }

  #[test]
  fn the_program_is_what_a_panel_drawing_itself_is_called() {
    let Ok(argv0) = argv0();

    assert!(
      !argv0.is_empty(),
      "a surface with no namespace is one nothing can find"
    );
    assert!(!argv0.contains('/'), "the namespace is a name, not a path");
  }
}
