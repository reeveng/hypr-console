//! Reconcile the live seat after a defaults change or a relay reconnect.
//! A replay or a burst of edits can describe a value already applied.
use console_compositor::{
  DispatchResult, input_preferences, set_default_layout, socket::Connection,
};
use console_operating_system_atomic_writes::LocalFiles;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_device_locations::{Base, LocalPlaces};
use console_device_preferences::input::{self, Field, Pointer, Value};
use console_operating_system::{
  Effect,
  keyboard::{self, Keyboard},
};
use console_program_contract::EventGroup;

const KEYS: [&str; 3] = [input::SPEED, input::ACCELERATION, input::LAYOUT];

pub(super) fn groups() -> Result<Vec<EventGroup>, Never> {
  Ok(
    KEYS
      .into_iter()
      .map(|name| EventGroup::Default(name.to_owned()))
      .collect(),
  )
}

pub(super) struct Session {
  pointer: Pointer,
  layout: String,
}

enum PointerOwner {
  Compositor,
  Controller,
}

fn pointer(fields: &[Field]) -> Result<Pointer, Never> {
  let Ok(folder) = LocalPlaces::run(Base::Configuration.ours());

  match folder {
    Some(directory) => {
      let Ok(settings) = LocalFiles::run(input::INPUT.selected(&directory, fields));
      settings.pointer()
    }
    None => Ok(Pointer::default()),
  }
}

fn layout() -> Result<String, Never> {
  let Ok(configured) = keyboard::layout::configured().run(&mut Keyboard::default());
  Ok(configured.name)
}

impl Session {
  pub(super) fn read() -> Result<Self, Never> {
    let Ok(pointer) = pointer(&Field::POINTER);
    let Ok(layout) = layout();
    Ok(Self { pointer, layout })
  }

  pub(super) fn reconnected(&mut self, compositor: &mut impl Connection) -> Result<(), Never> {
    for key in KEYS {
      let Ok(()) = self.changed(key, compositor);
    }

    Ok(())
  }

  pub(super) fn changed(
    &mut self,
    key: &str,
    compositor: &mut impl Connection,
  ) -> Result<(), Never> {
    match key {
      input::LAYOUT => {
        let Ok(next) = layout();
        let apply = set_default_layout(&next, &[]);
        reconcile(&mut self.layout, &next, apply, compositor)
      }
      input::SPEED | input::ACCELERATION => {
        let Ok(native) = compositor.native_control();

        match native.map_or(PointerOwner::Controller, |_| PointerOwner::Compositor) {
          PointerOwner::Compositor => Ok(()),
          PointerOwner::Controller => self.pointer_changed(key, compositor),
        }
      }
      _ => Ok(()),
    }
  }

  fn pointer_changed(
    &mut self,
    key: &str,
    compositor: &mut impl Connection,
  ) -> Result<(), Never> {
    match key {
      input::SPEED => {
        let Ok(next) = pointer(&[Field::Speed]);
        let apply = input_preferences::apply(Value::Speed(next.speed));
        reconcile(&mut self.pointer.speed, &next.speed, apply, compositor)
      }
      input::ACCELERATION => {
        let Ok(next) = pointer(&[Field::Acceleration]);
        let apply = input_preferences::apply(Value::Acceleration(next.acceleration));
        reconcile(
          &mut self.pointer.acceleration,
          &next.acceleration,
          apply,
          compositor,
        )
      }
      _ => Ok(()),
    }
  }
}

fn reconcile<T: PartialEq + Clone, C>(
  current: &mut T,
  next: &T,
  apply: impl Effect<DispatchResult, Never, C>,
  compositor: &mut C,
) -> Result<(), Never> {
  match Equality::from(*current == *next) {
    Equality::Equal => return Ok(()),
    Equality::Unequal => {}
  }

  let Ok(status) = apply.run(compositor);

  match status {
    DispatchResult::Success => current.clone_from(next),
    DispatchResult::Failure(fault) => {
      console_core_logging::warn!("controller-desktop: applying defaults: {fault}")
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn replays_are_quiet_and_a_failed_change_can_be_retried() {
    let mut current = 4;
    let mut calls = Vec::new();
    let fail = |log: &mut Vec<i32>| {
      log.push(1);
      Ok(DispatchResult::Failure("offline".to_owned()))
    };
    let succeed = |log: &mut Vec<i32>| {
      log.push(2);
      Ok(DispatchResult::Success)
    };
    let Ok(()) = reconcile(&mut current, &6, fail, &mut calls);
    assert_eq!(current, 4);
    let Ok(()) = reconcile(&mut current, &6, succeed, &mut calls);
    let Ok(()) = reconcile(&mut current, &6, succeed, &mut calls);
    assert_eq!(current, 6);
    assert_eq!(calls, [1, 2]);
  }
}
