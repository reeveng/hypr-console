//! Reuse local services by key and reclaim unused slots on demand.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_effect_reference_counted_reference::Lease;
use console_core_effect_reference_counted_reference::Shared;
use console_core_state_machine::portable::Effect;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
  Full,
  Provider(E),
}

type Slot<K, T> = Option<(K, Shared<T>)>;

pub struct Leases<K, T, const N: usize>([Slot<K, T>; N]);

impl<K: Eq, T, const N: usize> Leases<K, T, N> {
  pub const EMPTY: Self = Self([const { None }; N]);

  #[must_use = "this effect does nothing until it is run"]
  #[doc = "Authorization also precedes a full-table refusal to avoid disclosing occupancy."]
  pub fn lease<R: ?Sized, E>(
    &mut self,
    key: K,
    authorize: impl Effect<(), E, R>,
    acquire: impl Effect<T, E, R>,
  ) -> impl Effect<Lease<T>, Failure<E>, R> {
    move |provider: &mut R| {
      match self
        .0
        .iter_mut()
        .flatten()
        .find(|(stored, _)| *stored == key)
      {
        Some((_, entry)) => {
          return entry
            .lease(authorize, acquire)
            .run(provider)
            .map_err(Failure::Provider);
        }
        None => {}
      }

      let Ok(vacant) = self.vacant();

      match vacant {
        Some(slot) => {
          let mut shared = Shared::default();
          let active = shared
            .lease(authorize, acquire)
            .run(provider)
            .map_err(Failure::Provider)?;
          *slot = Some((key, shared));
          Ok(active)
        }
        None => authorize
          .run(provider)
          .map_err(Failure::Provider)
          .and(Err(Failure::Full)),
      }
    }
  }

  fn vacant(&mut self) -> Result<Option<&mut Slot<K, T>>, console_core_state_machine::Never> {
    Ok(self.0.iter_mut().find(|slot| match slot {
      None => true,
      Some((_, entry)) => {
        let Ok(idle) = entry.idle();
        idle.is_some()
      }
    }))
  }
}
