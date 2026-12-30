//! Bound a group of already scoped children and interrupt the group on drop.

#![forbid(unsafe_code)]

use console_core_effect_fiber::Fiber;
use console_core_effect_fiber_handle::Handle;
use console_core_state_machine::{Never, portable::Effect};

pub struct Group<A, E, const N: usize>([Option<Handle<A, E>>; N]);

impl<A, E, const N: usize> Group<A, E, N> {
  pub const EMPTY: Self = Self([const { None }; N]);

  #[must_use = "this effect does nothing until it is run"]
  pub fn add(child: Fiber<A, E>) -> impl Effect<(), Fiber<A, E>, Self> {
    move |owner: &mut Self| {
      let slot = match owner.0.iter_mut().find(|slot| slot.is_none()) {
        Some(vacant) => vacant,
        None => return Err(child),
      };
      let Ok(()) = Handle::install(child).run(slot.insert(Handle::EMPTY));
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn take() -> impl Effect<Option<Fiber<A, E>>, Never, Self> {
    |owner: &mut Self| match owner.0.iter_mut().find_map(Option::take) {
      Some(mut handle) => Handle::take().run(&mut handle),
      None => Ok(None),
    }
  }
}
