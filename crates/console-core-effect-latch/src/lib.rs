//! A single-waiter latch shared by cancellation and deferred replies.

#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;
use core::sync::atomic::{AtomicU8, Ordering};
use core::task::{Poll, Waker};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TrySendError, sync_channel};
use std::task::Wake;

struct Notify<F>(F);

impl<F: Fn()> Wake for Notify<F> {
  fn wake(self: Arc<Self>) {
    (self.0)();
  }

  fn wake_by_ref(self: &Arc<Self>) {
    (self.0)();
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the safe Waker::from adapter requires Arc<impl Wake> and takes the callback's only handle"
  )
)]
#[doc = "Give the standard Waker sole control of the callback's lifetime. Each wake must be nonblocking and safe after driver shutdown."]
pub fn notifying(notify: impl Fn() + Send + Sync + 'static) -> Result<Waker, Never> {
  Ok(Waker::from(Arc::new(Notify(notify))))
}

#[doc = "The driver owns the only receiver. Wake requests coalesce until the next poll."]
pub struct Readiness {
  pub waker: Waker,
  pub requests: Receiver<()>,
}

impl Readiness {
  #[doc = "Prompt the driver after publishing a token. A full slot already has a pending wake and a disconnected driver has retired."]
  pub fn new(prompt: impl Fn() + Send + Sync + 'static) -> Result<Self, Never> {
    let (notify, requests) = sync_channel(1);
    let Ok(waker) = notifying(move || {
      match notify.try_send(()) {
        Ok(()) => {}
        Err(TrySendError::Full(()) | TrySendError::Disconnected(())) => return,
      }

      prompt();
    });
    Ok(Self { waker, requests })
  }
}

#[derive(Clone, Default)]
pub struct Cancel(std::sync::Arc<Signal>);

pub struct Interrupted;

impl Cancel {
  pub fn check(&self) -> Result<(), Interrupted> {
    match self.0.state.load(Ordering::SeqCst) {
      Signal::SENT => Err(Interrupted),
      _ => Ok(()),
    }
  }

  pub fn interrupt(&self) -> Result<(), Never> {
    self.0.send()
  }

  pub fn watch(&self, waker: &Waker) -> Result<Poll<()>, Never> {
    self.0.watch(waker)
  }
}

#[doc = "Drop after the producer closes its channel, including on an early return."]
#[must_use]
pub struct Close(Trigger);

#[doc = "The producer can check for cancellation without accessing the listener's waker."]
#[must_use]
pub struct Trigger(Cancel);

#[doc = "The only task awaiting a notification. Dropping it retires the registered waker."]
#[must_use]
pub struct Listener(Cancel);

pub fn notification() -> Result<(Trigger, Listener), Never> {
  let signal = Cancel::default();

  Ok((Trigger(signal.clone()), Listener(signal)))
}

pub fn on_close() -> Result<(Close, Listener), Never> {
  let Ok((producer, listener)) = notification();

  Ok((Close(producer), listener))
}

impl Trigger {
  pub fn pending(&self) -> Result<(), Interrupted> {
    self.0.check()
  }

  pub fn notify(&self) -> Result<(), Never> {
    self.0.interrupt()
  }
}

impl Drop for Close {
  fn drop(&mut self) {
    let Ok(()) = self.0.notify();
  }
}

impl Listener {
  pub fn watch(&mut self, waker: &Waker) -> Result<Poll<()>, Never> {
    self.0.watch(waker)
  }
}

impl Drop for Listener {
  fn drop(&mut self) {
    let Listener(Cancel(signal)) = self;
    let Ok(unused) = signal.claim();
    drop(unused);
  }
}

#[doc = "One-shot notification for one polling task. The sender takes the registered waker or lets the registering task observe SENT. Waker callbacks always run outside the slot lock."]
#[derive(Default)]
pub struct Signal {
  state: AtomicU8,
  waiter: Mutex<Option<Waker>>,
}

impl Signal {
  const IDLE: u8 = 0;
  const REGISTERING: u8 = 1;
  const SENT: u8 = 2;

  #[doc = "Only a task in REGISTERING holds the slot. Swapping IDLE for SENT permanently excludes registration."]
  fn claim(&self) -> Result<Option<Waker>, Never> {
    Ok(match self.state.swap(Self::SENT, Ordering::SeqCst) {
      Self::IDLE => self.waiter.try_lock().and_then(|mut slot| slot.take()),
      _ => None,
    })
  }

  pub fn send(&self) -> Result<(), Never> {
    let Ok(waiting) = self.claim();

    match waiting {
      Some(waker) => waker.wake(),
      None => {}
    }

    Ok(())
  }

  pub fn watch(&self, waker: &Waker) -> Result<Poll<()>, Never> {
    let next = waker.clone();

    match self.state.compare_exchange(
      Self::IDLE,
      Self::REGISTERING,
      Ordering::SeqCst,
      Ordering::SeqCst,
    ) {
      Ok(_) => {}
      Err(Self::SENT) => return Ok(Poll::Ready(())),
      Err(_concurrent_registration) => {
        next.wake();
        return Ok(Poll::Pending);
      }
    }

    let previous = self.waiter.lock().replace(next);
    let registered = self.state.compare_exchange(
      Self::REGISTERING,
      Self::IDLE,
      Ordering::SeqCst,
      Ordering::SeqCst,
    );
    drop(previous);

    Ok(match registered {
      Ok(_) => Poll::Pending,
      Err(_sent_during_registration) => {
        let unused = self.waiter.lock().take();
        drop(unused);
        Poll::Ready(())
      }
    })
  }
}
