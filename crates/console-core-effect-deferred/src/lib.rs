//! A single-use reply channel with asynchronous receipt.

#![forbid(unsafe_code)]

use console_core_effect_latch::{Close, Listener, on_close};
use console_core_synchronization::nonpoison::unpoison;
use core::convert::Infallible;
use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};

#[doc = "Field order closes the only sender before notifying the waiting task."]
#[must_use]
pub struct Completer<T> {
  sender: SyncSender<T>,
  _close: Close,
}

#[doc = "The receiver owns the reply. The mutex keeps Deferred Sync, but polling has exclusive access and never locks."]
#[must_use]
pub struct Deferred<T> {
  closed: Listener,
  receiver: Mutex<Receiver<T>>,
}

#[must_use = "retain both ends to complete and observe the deferred value"]
pub fn deferred<T>() -> Result<(Completer<T>, Deferred<T>), Infallible> {
  let (sender, receiver) = sync_channel(1);
  let Ok((close, closed)) = on_close();

  Ok((
    Completer {
      sender,
      _close: close,
    },
    Deferred {
      closed,
      receiver: Mutex::new(receiver),
    },
  ))
}

impl<T> Completer<T> {
  #[doc = "The single send consumes the producer, so the slot cannot already be full."]
  pub fn send(self, value: T) -> Result<(), Infallible> {
    match self.sender.try_send(value) {
      Ok(()) => {}
      Err(TrySendError::Disconnected(unclaimed) | TrySendError::Full(unclaimed)) => {
        drop(unclaimed)
      }
    }

    Ok(())
  }
}

impl<T> Future for Deferred<T> {
  type Output = Option<T>;

  fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
    let reply = self.get_mut();
    let Ok(finished) = reply.closed.watch(cx.waker());

    match finished {
      Poll::Pending => Poll::Pending,
      Poll::Ready(()) => Poll::Ready(match unpoison(reply.receiver.get_mut()).try_recv() {
        Ok(value) => Some(value),
        Err(TryRecvError::Disconnected | TryRecvError::Empty) => None,
      }),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::task::Waker;

  fn observer() -> Result<(Waker, Receiver<()>), Infallible> {
    let (notify, events) = sync_channel(2);
    let Ok(task) = console_core_effect_latch::notifying(move || {
      assert_eq!(notify.try_send(()), Ok(()));
    });
    Ok((task, events))
  }

  #[test]
  fn an_early_reply_is_owned_by_the_receiver_until_taken() {
    let Ok((sender, mut reply)) = deferred();
    let Ok(()) = sender.send(7);
    let mut context = Context::from_waker(Waker::noop());
    assert_eq!(
      Pin::new(&mut reply).poll(&mut context),
      Poll::Ready(Some(7))
    );
    assert_eq!(Pin::new(&mut reply).poll(&mut context), Poll::Ready(None));
  }

  #[test]
  fn a_late_reply_is_dropped_when_the_receiver_has_retired() {
    let Ok((sender, reply)) = deferred();
    let (token, waiting) = sync_channel::<()>(1);
    drop(reply);
    let Ok(()) = sender.send(token);
    assert_eq!(waiting.try_recv(), Err(TryRecvError::Disconnected));
  }

  #[test]
  fn only_the_last_waiter_is_woken_when_the_sender_closes() {
    let Ok((sender, mut reply)) = deferred::<u32>();
    let Ok((old, first)) = observer();
    let Ok((waker, last)) = observer();

    for task in [old, waker.clone()] {
      assert_eq!(
        Pin::new(&mut reply).poll(&mut Context::from_waker(&task)),
        Poll::Pending
      );
    }

    drop(sender);
    assert_eq!(first.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(last.try_recv(), Ok(()));
    assert_eq!(last.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(
      Pin::new(&mut reply).poll(&mut Context::from_waker(&waker)),
      Poll::Ready(None)
    );
  }

  #[test]
  fn cancelled_receivers_release_their_waiters_while_the_sender_is_alive() {
    let Ok((sender, mut reply)) = deferred::<u32>();
    let Ok((task, waiting)) = observer();
    assert_eq!(
      Pin::new(&mut reply).poll(&mut Context::from_waker(&task)),
      Poll::Pending
    );
    drop(reply);
    drop(task);
    assert_eq!(waiting.try_recv(), Err(TryRecvError::Disconnected));
    let Ok(()) = sender.send(5);
    assert_eq!(waiting.try_recv(), Err(TryRecvError::Disconnected));
  }
}
