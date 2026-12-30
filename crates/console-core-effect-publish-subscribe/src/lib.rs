//! A fixed set of subscribers with atomic delivery to every mailbox.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_queue::{Queue, Refused};
use console_core_effect_take::Take;
use console_core_effect_transaction::atomic;
use console_core_never::Never;
use console_core_state_machine::portable::Effect;

#[derive(Clone, Copy)]
pub struct Broadcast<T, const READERS: usize, const DEPTH: usize> {
  mailboxes: [Queue<T, DEPTH>; READERS],
}

impl<T: Copy, const READERS: usize, const DEPTH: usize> Broadcast<T, READERS, DEPTH> {
  pub const EMPTY: Self = Self {
    mailboxes: [Queue::EMPTY; READERS],
  };

  #[doc = "A slow reader applies backpressure to the entire publication."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn publish(item: T) -> impl Effect<(), Refused<T>, Self> {
    atomic(move |hub: &mut Self| {
      for mailbox in &mut hub.mailboxes {
        Queue::offer(item).run(mailbox)?;
      }

      Ok(())
    })
  }

  #[doc = "Lend only the reader's own receive operation to its consumer."]
  pub fn receive(
    &mut self,
    reader: u32,
  ) -> Result<Option<impl Effect<Take<T>, Never, ()>>, Never> {
    let mailbox = match console_core_number_conversion::checked_index(reader) {
      Ok(position) => self.mailboxes.get_mut(position),
      Err(_outside_address_space) => None,
    };
    Ok(mailbox.map(|queue| move |_: &mut ()| Queue::take().run(queue)))
  }
}
