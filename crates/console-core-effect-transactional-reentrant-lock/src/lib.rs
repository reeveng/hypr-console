//! Exclusive ownership with bounded reentry for a supplied operation identity.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

#[derive(Clone, Copy)]
pub struct Lock<Owner>(Option<(Owner, u32)>);

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
  Busy,
  Depth,
  NotOwner,
}

impl<Owner: Copy + Eq> Lock<Owner> {
  pub const FREE: Self = Self(None);

  #[doc = "The interpreter supplies an authenticated, non-reused identity."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn enter(owner: Owner) -> impl Effect<(), Refused, Self> {
    move |lock: &mut Self| {
      let depth = match lock.0 {
        None => 1,
        Some((active, count)) => {
          (active == owner).then_some(()).ok_or(Refused::Busy)?;
          count.checked_add(1).ok_or(Refused::Depth)?
        }
      };
      lock.0 = Some((owner, depth));
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn leave(owner: Owner) -> impl Effect<(), Refused, Self> {
    move |lock: &mut Self| {
      let (active, depth) = lock.0.ok_or(Refused::NotOwner)?;
      (owner == active).then_some(()).ok_or(Refused::NotOwner)?;

      lock.0 = match depth.checked_sub(1) {
        Some(0) | None => None,
        Some(left) => Some((owner, left)),
      };
      Ok(())
    }
  }
}
