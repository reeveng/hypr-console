//! Registered controller shortcuts share the seat cadence. Protected sessions
//! only route dedicated hardware controls, never ordinary typing keys.

use console_core_iteration::reject::*;
use console_core_time::DurationArithmetic;
use super::{Shortcut, SocketAddr};
use crate::desktop::{Binding, Bindings, session_lock::LockStatus};
use console_compositor_commands::{LockBehavior, RepeatMode};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_time::Duration;
use console_input_event_devices::keys::KeyCode;
use console_operating_system::wayland::key_repeat::{Cadence, RepeatInfo};

struct Repeat {
  code: u16,
  shortcut: u32,
  cadence: Cadence,
  deadline: Option<Duration>,
}

#[derive(Default)]
pub struct Controller {
  pub(super) endpoint: Option<SocketAddr>,
  pub(super) shortcuts: Vec<Shortcut>,
  bindings: crate::desktop::Bindings,
  pub(super) pending: Vec<u32>,
  repeat: Option<Repeat>,
}

impl Controller {
  pub(super) fn register(shortcuts: Vec<Shortcut>, endpoint: SocketAddr) -> Result<Self, ()> {
    use console_compositor_core::input::{Chord, Modifier, Modifiers};
    let mut bindings = crate::desktop::Bindings::new();

    for (number, shortcut) in shortcuts.iter().enumerate() {
      let index = u32::try_from(number).map_err(|_| ())?;
      let Ok(key) = crate::desktop::modifier_for(shortcut.code);
      (key.is_none() && shortcut.code != 0 && shortcut.held & !77 == 0)
        .then_some(())
        .ok_or(())?;
      let supported = [
        (1, Modifier::Shift),
        (4, Modifier::Control),
        (8, Modifier::Alt),
        (64, Modifier::Super),
      ];
      let Ok(modifiers) = Modifiers::held(
        supported
          .into_iter()
          .flat_map(|(mask, modifier)| (shortcut.held & mask != 0).then_some(modifier)),
      );
      let chord = Chord {
        key: shortcut.code,
        modifiers,
      };
      let old = bindings.insert(chord, crate::desktop::Binding::Shortcut(index));
      old.is_none().then_some(()).ok_or(())?;
    }

    Ok(Self {
      endpoint: Some(endpoint),
      shortcuts,
      bindings,
      pending: Vec::new(),
      repeat: None,
    })
  }

  pub fn overlay(&self, bindings: &mut Bindings, status: LockStatus) -> Result<(), Never> {
    for (&chord, binding) in &self.bindings {
      let allowed = match (status, binding) {
        (LockStatus::Unlocked, _) => Equality::Equal,
        (LockStatus::Locked, Binding::Shortcut(number)) => {
          let Ok(slot) = index(*number);

          match self.shortcuts.get(slot) {
            Some(shortcut) => {
              let Ok(allowed_key) = hardware_control(shortcut);
              allowed_key
            }
            None => Equality::Unequal,
          }
        }
        (LockStatus::Locked, Binding::Desktop(_) | Binding::Script(_)) => Equality::Unequal,
      };

      match allowed {
        Equality::Equal => {
          let _previous = bindings.insert(chord, binding.clone());
        }
        Equality::Unequal => {}
      }
    }

    Ok(())
  }

  pub fn begin(&mut self, shortcut: u32, info: RepeatInfo) -> Result<(), Never> {
    let Ok(slot) = index(shortcut);
    let Ok(cadence) = Cadence::from_repeat_info(info);
    self.repeat = self
      .shortcuts
      .get(slot)
      .reject(|entry| entry.repeating != RepeatMode::WhileHeld)
      .zip(cadence)
      .map(|(entry, period)| Repeat {
        shortcut,
        code: entry.code,
        cadence: period,
        deadline: None,
      });
    self.queue(shortcut)
  }

  pub fn release(&mut self, code: u16) -> Result<(), Never> {
    let Ok(modifier) = crate::desktop::modifier_for(code);
    self.repeat = self
      .repeat
      .take()
      .reject(|held| modifier.is_some() || held.code == code);
    Ok(())
  }

  pub fn reset(&mut self) -> Result<(), Never> {
    self.repeat = None;
    self.pending.clear();
    Ok(())
  }

  pub fn advance(&mut self, now: Duration) -> Result<Option<Duration>, Never> {
    let held = match &mut self.repeat {
      Some(held) => held,
      None => return Ok(None),
    };
    let deadline = *held
      .deadline
      .get_or_insert_with(|| now.within_limits_add(held.cadence.delay));

    match deadline.within_limits_subtract(now) {
      Duration::ZERO => {
        let interval = held.cadence.interval;
        held.deadline = Some(now.within_limits_add(interval));
        let shortcut = held.shortcut;
        let Ok(()) = self.queue(shortcut);
        Ok(Some(interval))
      }
      remaining => Ok(Some(remaining)),
    }
  }

  fn queue(&mut self, index: u32) -> Result<(), Never> {
    self
      .pending
      .extend((self.pending.len() < 128).then_some(index));
    Ok(())
  }
}

fn hardware_control(shortcut: &Shortcut) -> Result<Equality, Never> {
  Ok(Equality::from(
    shortcut.locked == LockBehavior::EvenThen
      && shortcut.held == 0
      && matches!(
        KeyCode(shortcut.code),
        KeyCode::KEY_VOLUMEUP
          | KeyCode::KEY_VOLUMEDOWN
          | KeyCode::KEY_MUTE
          | KeyCode::KEY_MICMUTE
          | KeyCode::KEY_BRIGHTNESSUP
          | KeyCode::KEY_BRIGHTNESSDOWN
          | KeyCode::KEY_NEXTSONG
          | KeyCode::KEY_PREVIOUSSONG
          | KeyCode::KEY_PLAYPAUSE
          | KeyCode::KEY_STOPCD
          | KeyCode::KEY_TOUCHPAD_TOGGLE
          | KeyCode::KEY_WAKEUP
      ),
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn repeat_is_bounded_and_cancelled_on_release() {
    let mut controller = Controller::default();
    let mut shortcut = Shortcut {
      code: KeyCode::KEY_VOLUMEUP.0,
      held: 0,
      about: Box::from(""),
      repeating: RepeatMode::WhileHeld,
      locked: LockBehavior::EvenThen,
    };
    assert_eq!(hardware_control(&shortcut), Ok(Equality::Equal));
    shortcut.code = KeyCode::KEY_A.0;
    assert_eq!(hardware_control(&shortcut), Ok(Equality::Unequal));
    controller.shortcuts.push(shortcut);
    let Ok(()) = controller.begin(
      0,
      RepeatInfo {
        delay: 300,
        rate: 25,
      },
    );
    assert_eq!(
      controller.advance(Duration::ZERO),
      Ok(Some(Duration::from_millis(300)))
    );
    assert_eq!(
      controller.advance(Duration::from_secs(5)),
      Ok(Some(Duration::from_millis(40)))
    );
    assert_eq!(controller.pending, [0, 0]);
    let Ok(()) = controller.release(KeyCode::KEY_A.0);
    assert_eq!(controller.advance(Duration::from_secs(6)), Ok(None));
  }
}
