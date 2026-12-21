//! A single-use reply channel with asynchronous receipt.

use super::Signal;
use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll};
use std::sync::{Arc, Weak};

use console_core_synchronization::nonpoison::Mutex;

struct Reply<T> {
  value: Mutex<Option<T>>,
  finished: Signal,
}

#[doc = "The sending side of a single reply. Dropping it wakes the receiver."]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the sender and receiver share exactly one reply slot across threads"
  )
)]
pub struct Completer<T>(Weak<Reply<T>>);

#[doc = "The receiving side. Dropping it discards any reply."]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the sender and receiver share exactly one reply slot across threads"
  )
)]
pub struct Deferred<T>(Arc<Reply<T>>);

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "reply construction only creates the endpoints. The receiver distinguishes delivery from closure"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "each endpoint needs the same one-shot reply slot so either end can close the exchange independently"
  )
)]
#[must_use = "retain both ends to complete and observe the deferred value"]
pub fn deferred<T>() -> (Completer<T>, Deferred<T>) {
  let state = Arc::new(Reply {
    value: Mutex::new(None),
    finished: Signal::default(),
  });

  (Completer(Arc::downgrade(&state)), Deferred(state))
}

impl<T> Completer<T> {
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "completion consumes the sender. A dropped receiver has already relinquished its reply"
    )
  )]
  #[doc = "Consuming the sender signals completion after releasing the reply slot."]
  pub fn complete(self, value: T) {
    match self.0.upgrade() {
      Some(reply) => *reply.value.lock() = Some(value),
      None => {}
    }
  }
}

impl<T> Drop for Completer<T> {
  fn drop(&mut self) {
    match self.0.upgrade() {
      Some(reply) => {
        let Ok(()) = reply.finished.send();
      }
      None => {}
    }
  }
}

impl<T> Future for Deferred<T> {
  type Output = Option<T>;

  fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
    self
      .0
      .finished
      .watch(cx.waker())
      .map(|()| self.0.value.lock().take())
  }
}

#[cfg(test)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "std::task::Wake requires Arc and these tests observe which task retained the registration"
  )
)]
mod tests {
  use super::*;
  use std::sync::atomic::{AtomicU32, Ordering};
  use std::task::{Wake, Waker};

  #[derive(Default)]
  struct Counter(AtomicU32);

  impl Wake for Counter {
    fn wake(self: Arc<Self>) {
      self.0.fetch_add(1, Ordering::SeqCst);
    }
  }

  #[test]
  fn only_the_last_waiter_is_woken_when_the_sender_closes() {
    let (sender, mut reply) = deferred::<u32>();
    let first = Arc::new(Counter::default());
    let last = Arc::new(Counter::default());
    let waker = Waker::from(Arc::clone(&last));

    for task in [Waker::from(Arc::clone(&first)), waker.clone()] {
      assert_eq!(
        Pin::new(&mut reply).poll(&mut Context::from_waker(&task)),
        Poll::Pending
      );
    }

    drop(sender);
    assert_eq!(first.0.load(Ordering::SeqCst), 0);
    assert_eq!(last.0.load(Ordering::SeqCst), 1);
    assert_eq!(
      Pin::new(&mut reply).poll(&mut Context::from_waker(&waker)),
      Poll::Ready(None)
    );
  }

  #[test]
  fn cancelled_receivers_release_their_waiters_while_the_sender_is_alive() {
    let (sender, mut reply) = deferred::<u32>();
    let waiting = Arc::new(Counter::default());
    let task = Waker::from(Arc::clone(&waiting));
    assert_eq!(
      Pin::new(&mut reply).poll(&mut Context::from_waker(&task)),
      Poll::Pending
    );
    drop(reply);
    drop(task);
    assert_eq!(Arc::strong_count(&waiting), 1);
    sender.complete(5);
    assert_eq!(waiting.0.load(Ordering::SeqCst), 0);
  }
}
