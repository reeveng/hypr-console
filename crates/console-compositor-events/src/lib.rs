//! What the compositor says when no one asked it anything.
//!
//! The other half of this crate is questions. This half is the compositor
//! talking on its own: a window opened, a layer closed, the workspace in front
//! changed. `console-events` carries the line and is deliberately ignorant of
//! what any source's lines mean -- a relay that learns every vocabulary has to
//! be changed whenever a source says something new -- so the meaning is spelled
//! by the crate that already owns this compositor's words, which is this one.
//!
//! It was spelled four times before it was spelled here. The wallpaper held a
//! list of eight event names it wanted waking for, the home screen held a list
//! of eight it wanted to ask after, `console-device-visibility` spelled two inline, and
//! the session held six and the rule for reading an address out of them. Two of
//! those lists were the same list in a different order and had already drifted:
//! one carries `workspacev2>>` and not `focusedmon>>`, the other the reverse,
//! and neither crate had decided that -- they had written the same thing twice
//! and edited one. What a caller cares about is a decision worth reading, so it
//! stays at the call site as a `match` naming every event; which words Hyprland
//! uses for those events is not a decision at all, and it is here.
//!
//! The addresses are the trap under all of it. `hyprctl clients` answers
//! `0x5634f2a0` and the event socket says `5634f2a0` for the same window, so a
//! window matched between the two matches nothing -- and nothing goes red,
//! because a program that adjusts no windows looks exactly like a program with
//! nothing to adjust. The `0x` goes back on here, once, so that no caller has to
//! know the two mouths spell a window differently.
//!
//! Hyprland says a moved window, a retitled one and a changed workspace twice,
//! once in the old word and once in its `v2`, and only the `v2` is read. Both
//! used to be, so every listener on this desktop asked the compositor its
//! questions twice for one press of a shoulder, and a few presses in a row were
//! a queue of `hyprctl` processes the screen waited behind.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{borrow::ToOwned, format, string::String};
use console_core_never::Never;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompositorEvent {
  WindowOpened(String),
  WindowClosed(String),
  WindowRenamed(String),
  WindowMoved,
  WindowFloated,
  WindowPinned,
  WindowFilled,
  WindowFocused,
  LayerOpened,
  LayerClosed,
  WorkspaceChanged,
  ScreenFocused,
  ConfigurationReloaded,
  Ignored,
}

const OPENED: &str = "openwindow>>";
const CLOSED: &str = "closewindow>>";
const RENAMED_WITH_TITLE: &str = "windowtitlev2>>";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputChange {
  Modified,
  Unchanged,
}

pub fn outputs_changed(line: &str) -> Result<OutputChange, Never> {
  Ok(match line.trim().split_once(">>") {
    Some(("monitoraddedv2" | "monitorremovedv2", _)) => OutputChange::Modified,
    Some((_, _)) | None => OutputChange::Unchanged,
  })
}

const CARRYING_NO_ADDRESS: [(&str, CompositorEvent); 10] = [
  ("movewindowv2>>", CompositorEvent::WindowMoved),
  ("changefloatingmode>>", CompositorEvent::WindowFloated),
  ("pin>>", CompositorEvent::WindowPinned),
  ("fullscreen>>", CompositorEvent::WindowFilled),
  ("activewindowv2>>", CompositorEvent::WindowFocused),
  ("openlayer>>", CompositorEvent::LayerOpened),
  ("closelayer>>", CompositorEvent::LayerClosed),
  ("workspacev2>>", CompositorEvent::WorkspaceChanged),
  ("focusedmon>>", CompositorEvent::ScreenFocused),
  ("configreloaded>>", CompositorEvent::ConfigurationReloaded),
];

pub fn address_of(said: &str) -> Result<String, Never> {
  let first = match said.split(',').next() {
    Some(first) => first.trim(),
    None => said.trim(),
  };

  match (first.strip_prefix("console-"), first.strip_prefix("0x")) {
    (Some(_identifier), _) | (_, Some(_identifier)) => Ok(first.to_owned()),
    (None, None) => Ok(format!("0x{first}")),
  }
}

fn carrying_no_address(line: &str) -> Result<Option<CompositorEvent>, Never> {
  Ok(
    CARRYING_NO_ADDRESS
      .iter()
      .find(|(prefix, _)| line.starts_with(prefix))
      .map(|(_, event)| event.clone()),
  )
}

pub fn read(line: &str) -> Result<CompositorEvent, Never> {
  let line_2 = line.trim();

  match line_2.strip_prefix(OPENED) {
    Some(said) => return address_of(said).map(CompositorEvent::WindowOpened),
    None => {}
  }

  match line_2.strip_prefix(CLOSED) {
    Some(said) => return address_of(said).map(CompositorEvent::WindowClosed),
    None => {}
  }

  read_line(line_2)
}

fn read_line(line_2: &str) -> Result<CompositorEvent, Never> {
  match line_2.strip_prefix(RENAMED_WITH_TITLE) {
    Some(said) => return address_of(said).map(CompositorEvent::WindowRenamed),
    None => {}
  }

  let Ok(named) = carrying_no_address(line_2);

  Ok(match named {
    Some(stirred) => stirred,
    None => CompositorEvent::Ignored,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::string::ToString;

  #[test]
  fn a_window_opening_is_the_address_the_rest_of_the_line_belongs_to() {
    assert_eq!(
      read("openwindow>>5634f2a0,2,foot,a shell"),
      Ok(CompositorEvent::WindowOpened("0x5634f2a0".to_string()))
    );
  }

  #[test]
  fn the_event_socket_leaves_off_the_zero_x_that_hyprctl_answers_with() {
    let Ok(bare) = address_of("5634f2a0");
    let Ok(already) = address_of("0x5634f2a0");

    assert_eq!(
      bare, "0x5634f2a0",
      "a saved window is matched by an address hyprctl spelled"
    );
    assert_eq!(already, "0x5634f2a0");
  }

  #[test]
  fn a_window_renaming_itself_is_read_once_though_the_compositor_says_it_twice() {
    assert_eq!(read("windowtitle>>5634f2a0"), Ok(CompositorEvent::Ignored));
    assert_eq!(
      read("windowtitlev2>>5634f2a0,a shell"),
      Ok(CompositorEvent::WindowRenamed("0x5634f2a0".to_string()))
    );
  }

  #[test]
  fn a_window_closing_carries_the_address_that_is_going() {
    assert_eq!(
      read("closewindow>>5634f2a0"),
      Ok(CompositorEvent::WindowClosed("0x5634f2a0".to_string()))
    );
  }

  #[test]
  fn what_was_done_to_a_window_is_named_rather_than_lumped_together() {
    assert_eq!(
      read("movewindowv2>>5634f2a0,2,name"),
      Ok(CompositorEvent::WindowMoved)
    );
    assert_eq!(
      read("changefloatingmode>>5634f2a0,1"),
      Ok(CompositorEvent::WindowFloated)
    );
    assert_eq!(read("pin>>5634f2a0,1"), Ok(CompositorEvent::WindowPinned));
    assert_eq!(read("fullscreen>>1"), Ok(CompositorEvent::WindowFilled));
  }

  #[test]
  fn what_happened_to_the_screen_rather_than_to_a_window_is_told_apart() {
    assert_eq!(
      read("openlayer>>console-bar"),
      Ok(CompositorEvent::LayerOpened)
    );
    assert_eq!(
      read("closelayer>>console-bar"),
      Ok(CompositorEvent::LayerClosed)
    );
    assert_eq!(
      read("workspacev2>>2,2"),
      Ok(CompositorEvent::WorkspaceChanged)
    );
    assert_eq!(
      read("focusedmon>>eDP-1,2"),
      Ok(CompositorEvent::ScreenFocused)
    );
    assert_eq!(
      read("activewindowv2>>5634f2a0"),
      Ok(CompositorEvent::WindowFocused)
    );
    assert_eq!(
      read("activewindow>>foot,a shell"),
      Ok(CompositorEvent::Ignored)
    );
  }

  #[test]
  fn a_switch_of_workspace_is_one_event_though_the_compositor_says_it_twice() {
    assert_eq!(read("workspace>>2"), Ok(CompositorEvent::Ignored));
    assert_eq!(read("movewindow>>5634f2a0,2"), Ok(CompositorEvent::Ignored));
  }

  #[test]
  fn a_word_about_something_else_stirs_nothing() {
    assert_eq!(
      read("activelayout>>keyboard,English"),
      Ok(CompositorEvent::Ignored)
    );
    assert_eq!(read(""), Ok(CompositorEvent::Ignored));
  }
}
