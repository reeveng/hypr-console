//! Registered controller shortcuts share the seat cadence. Protected sessions
//! only route dedicated hardware controls, never ordinary typing keys.

use crate::desktop::{Desktop, session_lock::LockStatus};
use console_compositor_commands::Shortcut;
use console_compositor_commands::{LockBehavior, RepeatMode};
use console_compositor_configuration::{Binding, Bindings, modifier_for};
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_state_machine::deadline::{Deadline, Request};
use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine};
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_input_event_devices::keys::KeyCode;
use console_operating_system::wayland::key_repeat::{Cadence, RepeatInfo};
use std::os::unix::net::SocketAddr;

#[derive(Clone, Copy)]
struct RepeatShortcut;

impl EffectDependencies for RepeatShortcut {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

struct Repeat {
  code: u16,
  shortcut: u32,
  cadence: Cadence,
  deadline: Deadline<Duration, RepeatShortcut>,
}

impl Repeat {
  fn ensure_deadline(&mut self, now: Duration) -> Result<Duration, Never> {
    let Ok(due) = self.deadline.due();

    Ok(match due {
      Some(at) => *at,
      None => {
        let first = now.within_limits_add(self.cadence.delay);
        let Ok(_) = self.deadline.observe(Request::Arm {
          at: first,
          work: RepeatShortcut,
        });
        first
      }
    })
  }
}

#[derive(Default)]
pub struct Controller {
  endpoint: Option<SocketAddr>,
  shortcuts: Vec<Shortcut>,
  bindings: Bindings,
  pending: Vec<u32>,
  repeat: Option<Repeat>,
}

impl Desktop {
  pub fn advance_shortcuts(&mut self, now: Duration) -> Result<Option<Duration>, Never> {
    self.controller.advance(now)
  }

  pub fn shortcuts(&self) -> Result<&[Shortcut], Never> {
    Ok(&self.controller.shortcuts)
  }

  pub fn shortcut_delivery(
    &mut self,
  ) -> Result<Option<(&SocketAddr, impl Iterator<Item = u32> + '_)>, Never> {
    let controller = &mut self.controller;
    Ok(
      controller
        .endpoint
        .as_ref()
        .map(|endpoint| (endpoint, controller.pending.drain(..))),
    )
  }
}

impl Controller {
  pub fn register(shortcuts: Vec<Shortcut>, endpoint: SocketAddr) -> Result<Self, ()> {
    use console_compositor_core::input::{Chord, Modifier, Modifiers};
    let mut bindings = Bindings::new();

    for (number, shortcut) in shortcuts.iter().enumerate() {
      let index = u32::try_from(number).map_err(|_| ())?;
      let Ok(key) = modifier_for(shortcut.code);
      matches!((&key, shortcut.code, shortcut.held & !77), (None, 1.., 0))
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
      let old = bindings.insert(chord, Binding::Shortcut(index));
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

  pub(crate) fn overlay(&self, bindings: &mut Bindings, status: LockStatus) -> Result<(), Never> {
    for (&chord, binding) in &self.bindings {
      let Ok(allowed) = self.overlay_for_binding(status, binding);

      match allowed {
        Equality::Equal => {
          let _previous = bindings.insert(chord, binding.clone());
        }
        Equality::Unequal => {}
      }
    }

    Ok(())
  }

  fn overlay_for_binding(
    &self,
    status: LockStatus,
    binding: &Binding,
  ) -> Result<Equality, Never> {
    Ok(match (status, binding) {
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
    })
  }

  pub(crate) fn begin(&mut self, shortcut: u32, info: RepeatInfo) -> Result<(), Never> {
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
        deadline: Deadline::Idle,
      });
    self.queue(shortcut)
  }

  pub(crate) fn release(&mut self, code: u16) -> Result<(), Never> {
    let Ok(modifier) = modifier_for(code);
    self.repeat = self
      .repeat
      .take()
      .reject(|_| modifier.is_some())
      .reject(|held| held.code == code);
    Ok(())
  }

  pub(crate) fn reset(&mut self) -> Result<(), Never> {
    self.repeat = None;
    self.pending.clear();
    Ok(())
  }

  pub(crate) fn advance(&mut self, now: Duration) -> Result<Option<Duration>, Never> {
    let held = match &mut self.repeat {
      Some(held) => held,
      None => return Ok(None),
    };
    let Ok(at) = held.ensure_deadline(now);
    let Ok(repeat) = held.deadline.observe(Request::Poll(now));

    match repeat {
      Some(RepeatShortcut) => {
        let interval = held.cadence.interval;
        let Ok(_) = held.deadline.observe(Request::Arm {
          at: now.within_limits_add(interval),
          work: RepeatShortcut,
        });
        let shortcut = held.shortcut;
        let Ok(()) = self.queue(shortcut);
        Ok(Some(interval))
      }
      None => Ok(Some(at.within_limits_subtract(now))),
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
  match (shortcut.locked, shortcut.held) {
    (LockBehavior::EvenThen, 0) => hardware_key(shortcut.code),
    (LockBehavior::EvenThen, 1..) | (LockBehavior::Unlocked, _) => Ok(Equality::Unequal),
  }
}

pub(crate) fn hardware_key(code: u16) -> Result<Equality, Never> {
  Ok(match KeyCode(code) {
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
    | KeyCode::KEY_WAKEUP => Equality::Equal,
    KeyCode(_) => Equality::Unequal,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn locked_hardware_shortcuts_require_opt_in_and_no_modifiers() {
    let mut shortcut = Shortcut {
      code: KeyCode::KEY_BRIGHTNESSUP.0,
      held: 0,
      about: Box::from(""),
      repeating: RepeatMode::Once,
      locked: LockBehavior::Unlocked,
    };
    assert_eq!(hardware_control(&shortcut), Ok(Equality::Unequal));
    shortcut.locked = LockBehavior::EvenThen;
    assert_eq!(hardware_control(&shortcut), Ok(Equality::Equal));
    shortcut.held = 64;
    assert_eq!(hardware_control(&shortcut), Ok(Equality::Unequal));
  }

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
    assert_eq!(
      controller.advance(Duration::from_secs(5)),
      Ok(Some(Duration::from_millis(40)))
    );
    assert_eq!(controller.pending, [0, 0]);
    let Ok(()) = controller.release(KeyCode::KEY_A.0);
    assert_eq!(controller.advance(Duration::from_secs(6)), Ok(None));
  }
}
