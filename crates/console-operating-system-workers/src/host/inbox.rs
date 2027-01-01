//! One worker takes the receiver out of the slot while waiting for a job.
//! The producer never needs this mutex, including when it closes the queue.

use console_core_iteration::{Step, iterate_retaining};
use console_core_synchronization::nonpoison::unpoison;
use std::sync::mpsc::{Receiver, RecvError};
use std::sync::{Condvar, Mutex};

pub(super) struct Inbox<Job> {
  receiver: Mutex<Option<Receiver<Job>>>,
  available: Condvar,
}

impl<Job> Inbox<Job> {
  #[must_use]
  pub(super) fn new(receiver: Receiver<Job>) -> Self {
    Self {
      receiver: Mutex::new(Some(receiver)),
      available: Condvar::new(),
    }
  }

  pub(super) fn next(&self) -> Result<Job, RecvError> {
    let available = unpoison(self.receiver.lock());
    let receiver = iterate_retaining(available, |mut slot| {
      Ok(match slot.take() {
        Some(ready) => Step::Halt(ready),
        None => Step::Again(unpoison(self.available.wait(slot))),
      })
    })
    .map_err(|_unfinished| RecvError)?;
    let next = receiver.recv();

    let mut slot = unpoison(self.receiver.lock());

    *slot = Some(receiver);
    drop(slot);
    self.available.notify_one();

    next
  }
}
