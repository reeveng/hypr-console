//! One worker takes the receiver out of the slot while waiting for a job.
//! The producer never needs this mutex, including when it closes the queue.

use std::sync::mpsc::{Receiver, RecvError};
use std::sync::{Condvar, Mutex};

pub(super) struct Inbox<Job> {
  receiver: Mutex<Option<Receiver<Job>>>,
  available: Condvar,
}

impl<Job> Inbox<Job> {
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "this constructor only wraps an open receiver and its condition variable"
    )
  )]
  pub(super) fn new(receiver: Receiver<Job>) -> Self {
    Self {
      receiver: Mutex::new(Some(receiver)),
      available: Condvar::new(),
    }
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the sole producer closes the channel on shutdown and each released worker hands the receiver to the next waiter before running a job"
    )
  )]
  pub(super) fn next(&self) -> Result<Job, RecvError> {
    let receiver = {
      let slot = match self.receiver.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
      };

      let mut ready = match self.available.wait_while(slot, |current| current.is_none()) {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
      };

      ready.take().ok_or(RecvError)?
    };
    let next = receiver.recv();

    let mut slot = match self.receiver.lock() {
      Ok(guard) => guard,
      Err(poisoned) => poisoned.into_inner(),
    };

    *slot = Some(receiver);
    drop(slot);
    self.available.notify_one();

    next
  }
}
