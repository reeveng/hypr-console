//! One local clipboard per seat. Offers are issued only by an explicit copy.
//! The caller decides which focused view receives a paste.
//! Clearing invalidates all offers and preserves the sequence for the next copy.

use console_program_contract::services::{desktop::Clipboard, kernel::Fault};

pub struct Local<T> {
  contents: Option<T>,
  sequence: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Offer(u64);

impl<T> Default for Local<T> {
  fn default() -> Self {
    Self {
      contents: None,
      sequence: 0,
    }
  }
}

impl<T> Local<T> {
  pub fn clear(&mut self) -> Result<(), console_core_never::Never> {
    self.contents = None;
    Ok(())
  }
}

impl<T: Copy> Clipboard for Local<T> {
  type Offer = Offer;
  type Format = ();
  type Contents = T;
  type Error = Fault;

  fn offer(&mut self, contents: T) -> Result<Offer, Fault> {
    let next = self.sequence.checked_add(1).ok_or(Fault::Exhausted)?;
    self.sequence = next;
    self.contents = Some(contents);
    Ok(Offer(self.sequence))
  }

  fn paste(&mut self, offer: Offer, (): ()) -> Result<T, Fault> {
    match (offer.0 == self.sequence, self.contents) {
      (true, Some(contents)) => Ok(contents),
      _ => Err(Fault::Stale),
    }
  }

  fn withdraw(&mut self, offer: Offer) -> Result<(), Fault> {
    let _current = self.paste(offer, ())?;
    let Ok(()) = self.clear();
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn locking_invalidates_old_offers_even_after_copying_again() -> Result<(), Fault> {
    let mut clipboard = Local::default();
    let before = clipboard.offer("before")?;
    let Ok(()) = clipboard.clear();
    let Ok(()) = clipboard.clear();
    assert_eq!(clipboard.paste(before, ()), Err(Fault::Stale));
    let after = clipboard.offer("after")?;
    assert_eq!(clipboard.paste(before, ()), Err(Fault::Stale));
    assert_eq!(clipboard.paste(after, ()), Ok("after"));
    Ok(())
  }

  #[test]
  fn stale_and_withdrawn_offers_cannot_read_or_clear_newer_contents() -> Result<(), Fault> {
    let mut clipboard = Local::default();
    let first = clipboard.offer("line 1")?;
    let second = clipboard.offer("line 2\nline 3")?;
    assert_eq!(clipboard.paste(first, ()), Err(Fault::Stale));
    assert_eq!(clipboard.withdraw(first), Err(Fault::Stale));
    assert_eq!(clipboard.paste(second, ()), Ok("line 2\nline 3"));
    clipboard.withdraw(second)?;
    assert_eq!(clipboard.paste(second, ()), Err(Fault::Stale));
    Ok(())
  }
}
