//! Scoped child completion. The scheduler retains the cleanup obligation
//! while the consumer owns one right to join.

#![forbid(unsafe_code)]

use console_core_effect_latch::Cancel;
use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;
use console_program_lifetime::{Cause, Defect, Exit};
use core::task::{Context, Poll, Waker};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

enum FiberState<A, E> {
  Running(Vec<Waker>),
  Completed(Exit<A, E>),
  Joined,
}

#[doc = "A scoped child's result can be joined once. The scope owns the child."]
#[must_use]
pub struct Fiber<A, E> {
  state: Arc<Mutex<FiberState<A, E>>>,
  cancel: Cancel,
}

impl<A, E> Fiber<A, E> {
  pub fn interrupt(&self) -> Result<(), Never> {
    self.cancel.interrupt()
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
  Running,
  Completed,
  Joined,
}

pub fn status<A, E>(fiber: &Fiber<A, E>) -> Result<Status, Never> {
  let state = fiber.state.lock();
  Ok(match &*state {
    FiberState::Running(_) => Status::Running,
    FiberState::Completed(_) => Status::Completed,
    FiberState::Joined => Status::Joined,
  })
}

pub fn poll_join<A, E>(fiber: &Fiber<A, E>, cx: &Context<'_>) -> Poll<Exit<A, E>> {
  poll_exit(&fiber.state, cx)
}

#[doc = "The driver passes the handle to the caller, the one-shot publisher to the"]
#[doc = "child and the cleanup obligation to the enclosing scope."]
pub struct Endpoints<A, E> {
  pub fiber: Fiber<A, E>,
  pub publisher: Publisher<A, E>,
  pub completion: Box<dyn ChildCompletion<E> + Send>,
}

pub struct Publisher<A, E>(Arc<Mutex<FiberState<A, E>>>);

impl<A, E> Publisher<A, E> {
  pub fn publish(self, exit: Exit<A, E>) -> Result<(), Never> {
    let previous = core::mem::replace(&mut *self.0.lock(), FiberState::Completed(exit));

    match previous {
      FiberState::Running(waiters) => {
        for waker in waiters {
          waker.wake();
        }
      }
      FiberState::Completed(_) | FiberState::Joined => {}
    }

    Ok(())
  }
}

pub fn endpoints<A: Send + 'static, E: Send + 'static>(
  cancel: Cancel,
) -> Result<Endpoints<A, E>, Never> {
  let state = Arc::new(Mutex::new(FiberState::Running(Vec::new())));
  let completed = Arc::clone(&state);
  let remaining = Arc::clone(&state);
  Ok(Endpoints {
    fiber: Fiber { state, cancel },
    publisher: Publisher(completed),
    completion: Box::new(remaining),
  })
}

fn register_waiter(waiters: &mut Vec<Waker>, waker: &Waker) -> Result<(), Never> {
  match waiters.iter_mut().find(|waiting| waiting.will_wake(waker)) {
    Some(registered) => registered.clone_from(waker),
    None => waiters.push(waker.clone()),
  }

  Ok(())
}

fn poll_exit<A, E>(shared: &Mutex<FiberState<A, E>>, cx: &Context<'_>) -> Poll<Exit<A, E>> {
  let mut state = shared.lock();

  match &mut *state {
    FiberState::Running(waiters) => {
      let Ok(()) = register_waiter(waiters, cx.waker());
      Poll::Pending
    }
    FiberState::Joined => Poll::Ready(Exit::Failure(Cause::Die(Defect::ClosedScope))),
    FiberState::Completed(_) => match core::mem::replace(&mut *state, FiberState::Joined) {
      FiberState::Completed(exit) => Poll::Ready(exit),
      FiberState::Running(_) | FiberState::Joined => Poll::Pending,
    },
  }
}

pub trait ChildCompletion<E> {
  fn joined(&self) -> Result<Option<()>, Never>;

  fn unjoined(self: Box<Self>) -> Exit<(), E>;
}

impl<A, E> ChildCompletion<E> for Arc<Mutex<FiberState<A, E>>> {
  fn joined(&self) -> Result<Option<()>, Never> {
    Ok(match &*self.lock() {
      FiberState::Joined => Some(()),
      FiberState::Running(_) | FiberState::Completed(_) => None,
    })
  }

  fn unjoined(self: Box<Self>) -> Exit<(), E> {
    let outcome = core::mem::replace(&mut *self.lock(), FiberState::Joined);

    match outcome {
      FiberState::Completed(exit) => after_interruption(exit),
      FiberState::Joined => Exit::Success(()),
      FiberState::Running(_) => Exit::Failure(Cause::Die(Defect::ClosedScope)),
    }
  }
}

#[must_use]
pub fn discard<A, E>(value: A) -> Exit<(), E> {
  match catch_unwind(AssertUnwindSafe(|| drop(value))) {
    Ok(()) => Exit::Success(()),
    Err(payload) => Exit::Failure(Cause::Die(Defect::Panic(payload))),
  }
}

#[must_use]
pub fn after_interruption<A, E>(exit: Exit<A, E>) -> Exit<(), E> {
  match exit {
    Exit::Success(value) => discard(value),
    Exit::Failure(Cause::Interrupt) => Exit::Success(()),
    Exit::Failure(cause) => Exit::Failure(cause),
  }
}
