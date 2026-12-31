//! Input supplied by a compositor host. The host chooses how to identify
//! physical controls and maps platform shortcuts before handing them over.

pub mod pointer;

use alloc::collections::{BTreeMap, BTreeSet};
use console_core_computer_concepts::Equality;
use console_core_geometry::Point;
use console_core_state_machine::Never;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
  Down,
  Up,
}

impl From<bool> for Press {
  fn from(pressed: bool) -> Self {
    match pressed {
      true => Self::Down,
      false => Self::Up,
    }
  }
}

#[derive(Clone, Copy)]
pub enum KeyUse {
  Client,
  DismissPopup,
}

#[doc = "How pointer input changes the window that receives keyboard input."]
#[derive(Clone, Copy, Debug, Default)]
pub enum FocusPolicy {
  #[default]
  FollowPointer,
  ClickToFocus,
}

#[derive(Clone, Copy)]
pub enum PointerUpdate {
  Motion,
  #[doc = "Reevaluate the hit after a scene change at the current pointer position."]
  Refresh,
}

#[doc = "The host's hit test and current keyboard focus, expressed in window IDs."]
pub enum PointerFocus<Window> {
  Window {
    hovered: Window,
    focused: Option<Window>,
  },
  OutsideWindow,
  #[doc = "A grab, lock, or another input surface has priority over window hover."]
  Reserved,
}

impl FocusPolicy {
  #[doc = "Choose a keyboard focus change after pointer motion. Resolve window IDs only when hover can change focus."]
  pub fn after_pointer<Window: Eq>(
    self,
    update: PointerUpdate,
    resolve_focus: impl FnOnce() -> Result<PointerFocus<Window>, Never>,
  ) -> Result<Option<Window>, Never> {
    match (self, update) {
      (Self::FollowPointer, PointerUpdate::Motion) => {}
      (Self::ClickToFocus, _) | (Self::FollowPointer, PointerUpdate::Refresh) => return Ok(None),
    }

    let Ok(focus) = resolve_focus();

    Self::after_pointer_with_focus(focus)
  }

  fn after_pointer_with_focus<Window: Eq>(
    focus: PointerFocus<Window>,
  ) -> Result<Option<Window>, Never> {
    Ok(match focus {
      PointerFocus::Window { hovered, focused } => {
        match Equality::from(focused.as_ref() == Some(&hovered)) {
          Equality::Equal => None,
          Equality::Unequal => Some(hovered),
        }
      }
      PointerFocus::OutsideWindow | PointerFocus::Reserved => None,
    })
  }
}

#[derive(Clone, Copy)]
pub enum Axis {
  Horizontal,
  Vertical,
}

#[derive(Clone, Copy)]
pub enum Scroll {
  Steps(Point<i32>),
  Distance { axis: Axis, distance: f64 },
  Finger { axis: Axis, distance: f64 },
  FingerStop(Axis),
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct TouchId {
  pub device: u64,
  pub contact: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[doc = "Positions are in desktop logical coordinates. A frame groups changes, and cancellation ends the contacts belonging to one input device."]
pub enum Touch {
  Down { id: TouchId, at: Point<f64> },
  Motion { id: TouchId, at: Point<f64> },
  Up(TouchId),
  Frame,
  Cancel { device: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[doc = "Motion before the cursor is clipped. The host supplies a monotonic timestamp and the deltas before and after acceleration."]
pub struct RelativeMotion {
  pub microseconds: u64,
  pub delta: Point<f64>,
  pub unaccelerated: Point<f64>,
}

#[derive(Clone, Copy)]
pub enum Input<Key, Button> {
  PointerAt(Point<i32>),
  PointerBy(Point<i32>),
  RelativeMotion(RelativeMotion),
  PointerLeft,
  KeyboardEntered,
  KeyboardLeft,
  Key {
    code: Key,
    press: Press,
    action: KeyUse,
  },
  Button {
    code: Button,
    press: Press,
  },
  Scroll(Scroll),
  Touch(Touch),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
  Shift,
  Control,
  Alt,
  Super,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Modifiers(u8);

impl Modifiers {
  pub fn held(keys: impl IntoIterator<Item = Modifier>) -> Result<Self, Never> {
    let mask = keys.into_iter().fold(0, |held, key| {
      held
        | match key {
          Modifier::Shift => 1,
          Modifier::Control => 2,
          Modifier::Alt => 4,
          Modifier::Super => 8,
        }
    });

    Ok(Self(mask))
  }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Chord<Key> {
  pub key: Key,
  pub modifiers: Modifiers,
}

pub enum ShortcutEffect<Action> {
  Forward,
  Consume,
  Dispatch(Action),
}

enum KeyCapture {
  Captured,
  Free,
}

impl From<bool> for KeyCapture {
  fn from(captured: bool) -> Self {
    match captured {
      true => Self::Captured,
      false => Self::Free,
    }
  }
}

pub struct Shortcuts<Key, Action> {
  bindings: BTreeMap<Chord<Key>, Action>,
  consumed: BTreeSet<Key>,
}

impl<Key: Copy + Ord, Action: Clone> Shortcuts<Key, Action> {
  pub fn new(bindings: BTreeMap<Chord<Key>, Action>) -> Result<Self, Never> {
    Ok(Self {
      bindings,
      consumed: BTreeSet::new(),
    })
  }

  pub fn replace(&mut self, bindings: BTreeMap<Chord<Key>, Action>) -> Result<(), Never> {
    self.bindings = bindings;

    Ok(())
  }

  pub fn reset(&mut self) -> Result<(), Never> {
    self.consumed.clear();
    Ok(())
  }

  pub fn key(
    &mut self,
    chord: Chord<Key>,
    press: Press,
  ) -> Result<ShortcutEffect<Action>, Never> {
    Ok(match press {
      Press::Up => {
        let Ok(shortcut_effect) = self.key_consumed(chord);
        shortcut_effect
      }
      Press::Down => match KeyCapture::from(self.consumed.contains(&chord.key)) {
        KeyCapture::Captured => ShortcutEffect::Consume,
        KeyCapture::Free => match self.bindings.get(&chord).cloned() {
          Some(action) => {
            let _pressed = self.consumed.insert(chord.key);
            ShortcutEffect::Dispatch(action)
          }
          None => ShortcutEffect::Forward,
        },
      },
    })
  }

  fn key_consumed(&mut self, chord: Chord<Key>) -> Result<ShortcutEffect<Action>, Never> {
    Ok(match KeyCapture::from(self.consumed.remove(&chord.key)) {
      KeyCapture::Captured => ShortcutEffect::Consume,
      KeyCapture::Free => ShortcutEffect::Forward,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn pointer_motion_focuses_another_window_when_input_is_available() {
    let policy = FocusPolicy::default();
    let motion = PointerUpdate::Motion;

    assert_eq!(
      policy.after_pointer(motion, || {
        Ok(PointerFocus::Window {
          hovered: 2,
          focused: Some(1),
        })
      }),
      Ok(Some(2)),
    );
    assert_eq!(
      policy.after_pointer(motion, || {
        Ok(PointerFocus::Window {
          hovered: 1,
          focused: Some(1),
        })
      }),
      Ok(None),
    );
    assert_eq!(
      policy.after_pointer::<u64>(motion, || Ok(PointerFocus::OutsideWindow)),
      Ok(None),
    );
    assert_eq!(
      policy.after_pointer::<u64>(motion, || Ok(PointerFocus::Reserved)),
      Ok(None),
    );
  }

  #[test]
  fn refresh_and_click_to_focus_skip_the_hover_lookup() {
    use console_core_computer_concepts::Bit;

    let consulted = core::cell::Cell::new(Bit::Zero);
    let hover = || {
      consulted.set(Bit::One);

      Ok(PointerFocus::Window {
        hovered: 2,
        focused: Some(1),
      })
    };

    assert_eq!(
      FocusPolicy::ClickToFocus.after_pointer::<u64>(PointerUpdate::Motion, hover),
      Ok(None),
    );
    assert_eq!(consulted.get(), Bit::Zero);
    assert_eq!(
      FocusPolicy::FollowPointer.after_pointer::<u64>(PointerUpdate::Refresh, hover),
      Ok(None),
    );
    assert_eq!(consulted.get(), Bit::Zero);
  }
}
