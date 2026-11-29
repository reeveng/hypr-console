//! A single-use reply channel with asynchronous receipt.

use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::sync::Arc;

use console_core_synchronization::nonpoison::Mutex;

enum State<T> {
  Pending(Option<Waker>),
  Ready(T),
  Closed,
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
pub struct Completer<T>(Arc<Mutex<State<T>>>);

#[doc = "The receiving side. Dropping it discards any reply."]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the sender and receiver share exactly one reply slot across threads"
  )
)]
pub struct Deferred<T>(Arc<Mutex<State<T>>>);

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
#[must_use]
pub fn deferred<T>() -> (Completer<T>, Deferred<T>) {
  let state = Arc::new(Mutex::new(State::Pending(None)));

  (Completer(Arc::clone(&state)), Deferred(state))
}

impl<T> Completer<T> {
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "completion consumes the sender. A dropped receiver has already relinquished its reply"
    )
  )]
  pub fn complete(self, value: T) {
    let waiter = {
      let mut state = self.0.lock();

      match &mut *state {
        State::Pending(waker) => {
          let waiting = waker.take();
          *state = State::Ready(value);
          waiting
        }
        State::Ready(_) | State::Closed => None,
      }
    };

    match waiter {
      Some(waker) => waker.wake(),
      None => {}
    }
  }
}

impl<T> Drop for Completer<T> {
  fn drop(&mut self) {
    let waiter = {
      let mut state = self.0.lock();

      match &mut *state {
        State::Pending(waker) => {
          let waiting = waker.take();
          *state = State::Closed;
          waiting
        }
        State::Ready(_) | State::Closed => None,
      }
    };

    match waiter {
      Some(waker) => waker.wake(),
      None => {}
    }
  }
}

impl<T> Future for Deferred<T> {
  type Output = Option<T>;

  fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
    let mut state = self.0.lock();

    match &mut *state {
      State::Pending(waker) => {
        *waker = Some(cx.waker().clone());
        Poll::Pending
      }
      State::Ready(_) | State::Closed => match core::mem::replace(&mut *state, State::Closed) {
        State::Ready(value) => Poll::Ready(Some(value)),
        State::Closed | State::Pending(_) => Poll::Ready(None),
      },
    }
  }
}

impl<T> Drop for Deferred<T> {
  fn drop(&mut self) {
    let previous = core::mem::replace(&mut *self.0.lock(), State::Closed);
    drop(previous);
  }
}
