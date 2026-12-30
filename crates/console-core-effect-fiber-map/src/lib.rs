//! Replace children by key while the enclosing scope retains cleanup.

#![forbid(unsafe_code)]

use console_core_effect_fiber::Fiber;
use console_core_effect_fiber_handle::Handle;
use console_core_state_machine::{Never, portable::Effect};

pub struct Children<K, A, E, const N: usize>([Option<(K, Handle<A, E>)>; N]);

impl<K: Eq, A, E, const N: usize> Children<K, A, E, N> {
  pub const EMPTY: Self = Self([const { None }; N]);

  #[doc = "Return the untracked child on refusal so the caller can join it."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn install(key: K, child: Fiber<A, E>) -> impl Effect<(), Fiber<A, E>, Self> {
    move |owner: &mut Self| {
      let existing = owner
        .0
        .iter_mut()
        .flatten()
        .find(|(stored, _)| *stored == key);
      let handle = match existing {
        Some((_, handle)) => handle,
        None => match owner.0.iter_mut().find(|slot| slot.is_none()) {
          Some(slot) => &mut slot.insert((key, Handle::EMPTY)).1,
          None => return Err(child),
        },
      };
      let Ok(()) = Handle::install(child).run(handle);
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn take(key: K) -> impl Effect<Option<Fiber<A, E>>, Never, Self> {
    move |owner: &mut Self| {
      let entry = owner
        .0
        .iter_mut()
        .find(|slot| matches!(slot, Some((stored, _)) if *stored == key))
        .and_then(Option::take);

      match entry {
        Some((_, mut handle)) => Handle::take().run(&mut handle),
        None => Ok(None),
      }
    }
  }
}
