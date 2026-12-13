//! Scope ownership, fiber completion, and children-before-resources cleanup.

use core::future::poll_fn;
use core::task::{Context, Poll, Waker};
use std::boxed::Box;
use std::sync::Arc;
use std::vec::Vec;

use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;

use super::{
  Cancel, ContextOf, Effect, Task, combine, discard, guarded, interruptible, poll_with,
};
use crate::{Cause, Defect, Exit};

enum FiberState<A, E> {
  Running(Vec<Waker>),
  Completed(Exit<A, E>),
  Joined,
}

#[doc = "A scoped child's result can be joined once. The scope owns the child."]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the scope owns and drives the child. The handle can signal interruption and consume the published exit once"
  )
)]
pub struct Fiber<A, E> {
  state: Arc<Mutex<FiberState<A, E>>>,
  cancel: Arc<Cancel>,
}

impl<A, E> Fiber<A, E> {
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "interrupt only signals the child. Join observes its typed exit and cleanup"
    )
  )]
  pub fn interrupt(&self) {
    let Ok(()) = self.cancel.interrupt();
  }
}

impl<A, E> Fiber<A, E>
where
  A: Send + 'static,
  E: Send + 'static,
{
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the batch driver polls each fiber's typed exit"
    )
  )]
  pub(super) fn poll_join(&self, cx: &Context<'_>) -> Poll<Exit<A, E>> {
    poll_exit(&self.state, cx)
  }

  #[doc = "Wait for this child's exit, including its finalizers, and propagate it."]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the recipe can outlive the handle and consumes the shared child outcome at most once"
    )
  )]
  pub fn join<R>(&self) -> Effect<A, E, R>
  where
    R: Send + Sync + 'static,
  {
    let state = Arc::clone(&self.state);
    Effect::recipe(move |context| {
      let child = Arc::clone(&state);
      interruptible(
        context.cancel,
        Box::pin(poll_fn(move |cx| poll_exit(&child, cx))),
      )
    })
  }

  #[doc = "Observe this child's exit as a value so the parent can continue after an interruption."]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the recipe can outlive the handle and observes the shared child outcome at most once"
    )
  )]
  pub fn await_exit<R>(&self) -> Effect<Exit<A, E>, E, R>
  where
    R: Send + Sync + 'static,
  {
    let state = Arc::clone(&self.state);
    Effect::recipe(move |context| {
      let child = Arc::clone(&state);
      interruptible(
        context.cancel,
        Box::pin(poll_fn(move |cx| poll_exit(&child, cx).map(Exit::Success))),
      )
    })
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the standard future protocol communicates wake registration and a typed exit"
  )
)]
fn poll_exit<A, E>(shared: &Mutex<FiberState<A, E>>, cx: &Context<'_>) -> Poll<Exit<A, E>> {
  let mut state = shared.lock();

  match &mut *state {
    FiberState::Running(waiters) => {
      match waiters
        .iter_mut()
        .find(|waiting| waiting.will_wake(cx.waker()))
      {
        Some(registered) => registered.clone_from(cx.waker()),
        None => waiters.push(cx.waker().clone()),
      }

      Poll::Pending
    }
    FiberState::Joined => Poll::Ready(Exit::Failure(Cause::Die(Defect::ClosedScope))),
    FiberState::Completed(_) => match core::mem::replace(&mut *state, FiberState::Joined) {
      FiberState::Completed(exit) => Poll::Ready(exit),
      FiberState::Running(_) | FiberState::Joined => Poll::Pending,
    },
  }
}

fn publish<A, E>(state: &Mutex<FiberState<A, E>>, exit: Exit<A, E>) -> Result<(), Never> {
  let previous = core::mem::replace(&mut *state.lock(), FiberState::Completed(exit));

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

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the child scope and callers share an interrupt signal. The scope owns the child future and its cleanup"
  )
)]
struct ChildTask<E> {
  cancel: Arc<Cancel>,
  task: Option<Task<(), E>>,
  completion: Box<dyn ChildCompletion<E> + Send>,
}

trait ChildCompletion<E> {
  fn joined(&self) -> Result<Option<()>, Never>;

  fn unjoined(self: Box<Self>) -> Exit<(), E>;
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the scope retains the same reply cell as the public fiber handle"
  )
)]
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

impl<E> ChildTask<E> {
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the scheduler uses the standard Poll protocol until the child publishes its exit"
    )
  )]
  fn poll(&mut self, cx: &mut Context<'_>) -> Poll<()> {
    match self.task.as_mut() {
      Some(task) => match task.as_mut().poll(cx) {
        Poll::Pending => Poll::Pending,
        Poll::Ready(_) => {
          self.task = None;
          Poll::Ready(())
        }
      },
      None => Poll::Ready(()),
    }
  }
}

pub(super) struct Scope<E>(Mutex<OpenScope<E>>);

struct OpenScope<E> {
  children: Vec<ChildTask<E>>,
  finalizers: Vec<Task<(), E>>,
}

impl<E> Default for Scope<E> {
  fn default() -> Self {
    Self(Mutex::new(OpenScope {
      children: Vec::new(),
      finalizers: Vec::new(),
    }))
  }
}

impl<E> Scope<E> {
  pub(super) fn finalize(&self, finalizer: Task<(), E>) -> Result<(), Never> {
    self.0.lock().finalizers.push(finalizer);

    Ok(())
  }

  fn collect_children(&self, children: &mut Vec<ChildTask<E>>) -> Result<(), Never> {
    children.append(&mut self.0.lock().children);

    Ok(())
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "registration reports the child or its typed interruption through Exit"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the child publishes one exit for its waiting handle or, if unjoined, for the owning scope"
  )
)]
#[must_use]
pub(super) async fn registered<A, E, R>(
  effect: Effect<A, E, R>,
  context: ContextOf<E, R>,
) -> Exit<Fiber<A, E>, E>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  interruptible(
    Arc::clone(&context.cancel),
    Box::pin(async move {
      let cancel = Arc::new(Cancel::default());
      let state = Arc::new(Mutex::new(FiberState::Running(Vec::new())));
      let completed = Arc::clone(&state);
      let remaining = Arc::clone(&state);
      let work = scoped(
        effect,
        ContextOf {
          cancel: Arc::clone(&cancel),
          ..context.clone()
        },
      );
      let child = ChildTask {
        cancel: Arc::clone(&cancel),
        task: Some(Box::pin(async move {
          let exit = work.await;
          let Ok(()) = publish(&completed, exit);

          Exit::Success(())
        })),
        completion: Box::new(remaining),
      };

      context.scope.0.lock().children.push(child);
      Exit::Success(Fiber { state, cancel })
    }),
  )
  .await
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the scope returns its typed exit only after children and finalizers finish"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the root driver owns scope drainage while tasks register children and finalizers into that scope"
  )
)]
#[must_use]
pub(super) fn scoped<A, E, R, ParentError>(
  effect: Effect<A, E, R>,
  context: ContextOf<ParentError, R>,
) -> Task<A, E>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  let ContextOf {
    services,
    clock,
    concurrency,
    cancel,
    scope: _,
  } = context;
  Box::pin(async move {
    let scope = Arc::new(Scope::default());
    let task = guarded(
      effect.run(ContextOf {
        services,
        clock,
        concurrency,
        cancel,
        scope: Arc::clone(&scope),
      }),
      None,
    );
    let mut pending = (task, Vec::new());
    let open_scope = &scope;
    let Ok(body_exit) = poll_with(&mut pending, move |(body, children), cx| {
      let turn = body.as_mut().poll(cx);
      let Ok(()) = open_scope.collect_children(children);

      match turn {
        Poll::Ready(exit) => Poll::Ready(exit),
        Poll::Pending => match poll_children(children, cx) {
          Poll::Ready(()) | Poll::Pending => Poll::Pending,
        },
      }
    });
    let mut result = body_exit.await;
    let (body, mut children) = pending;
    drop(body);

    for child in &children {
      let Ok(()) = child.cancel.interrupt();
    }

    let Ok(drained) = poll_with(&mut children, |owned, cx| poll_children(owned, cx));
    drained.await;

    for child in children {
      result = combine(result, child.completion.unjoined());
    }

    let finalizers = core::mem::take(&mut scope.0.lock().finalizers);

    for release in finalizers.into_iter().rev() {
      let released = guarded(release, None).await;
      result = combine(result, released);
    }

    result
  })
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the scheduler uses the standard future protocol to poll children until they drain"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit047_no_captured_permission",
  expect(
    explicit047_no_captured_permission,
    reason = "retaining children compacts their shared scheduler array and records readiness for the current poll"
  )
)]
fn poll_children<E>(children: &mut Vec<ChildTask<E>>, cx: &mut Context<'_>) -> Poll<()> {
  let mut drained = Poll::Ready(());

  children.retain_mut(|child| match child.poll(cx) {
    Poll::Ready(()) => {
      let Ok(joined) = child.completion.joined();
      joined.is_none()
    }
    Poll::Pending => {
      drained = Poll::Pending;
      true
    }
  });

  drained
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the winner and loser cleanup report their typed failures through Exit"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "each asynchronous branch needs an interrupt signal that the race uses to drain it on loss"
  )
)]
#[must_use]
pub(super) async fn race<A, E, R>(
  first: Effect<A, E, R>,
  second: Effect<A, E, R>,
  context: ContextOf<E, R>,
) -> Exit<A, E>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  enum Selected<A, E> {
    Left(Exit<A, E>),
    Right(Exit<A, E>),
    Interrupted,
  }

  let left_cancel = Arc::new(Cancel::default());
  let right_cancel = Arc::new(Cancel::default());
  let left_branch = scoped(
    first,
    ContextOf {
      cancel: Arc::clone(&left_cancel),
      ..context.clone()
    },
  );
  let right_branch = scoped(
    second,
    ContextOf {
      cancel: Arc::clone(&right_cancel),
      ..context.clone()
    },
  );
  let mut branches = (left_branch, right_branch);
  let parent = &context.cancel;
  let Ok(first_exit) = poll_with(&mut branches, move |(left, right), cx| {
    match parent.watch(cx.waker()) {
      Poll::Ready(()) => return Poll::Ready(Selected::Interrupted),
      Poll::Pending => {}
    }

    match left.as_mut().poll(cx) {
      Poll::Ready(exit) => Poll::Ready(Selected::Left(exit)),
      Poll::Pending => right.as_mut().poll(cx).map(Selected::Right),
    }
  });
  let winner = first_exit.await;
  let (left_task, right_task) = branches;

  match winner {
    Selected::Left(exit) => {
      let Ok(()) = right_cancel.interrupt();
      combine(exit, after_interruption(right_task.await))
    }
    Selected::Right(exit) => {
      let Ok(()) = left_cancel.interrupt();
      combine(exit, after_interruption(left_task.await))
    }
    Selected::Interrupted => {
      let Ok(()) = left_cancel.interrupt();
      let Ok(()) = right_cancel.interrupt();
      let left_cleanup = async move { after_interruption(left_task.await) };
      let right_cleanup = async move { after_interruption(right_task.await) };
      let mut pending = (
        core::pin::pin!(left_cleanup),
        core::pin::pin!(right_cleanup),
        None,
        None,
      );
      let Ok(cleanup) = poll_with(&mut pending, |(left, right, left_done, right_done), cx| {
        let Ok(()) = record(left_done, left.as_mut(), cx);
        let Ok(()) = record(right_done, right.as_mut(), cx);

        match (left_done.as_ref(), right_done.as_ref()) {
          (Some(_), Some(_)) => Poll::Ready(()),
          (Some(_), None) | (None, Some(_) | None) => Poll::Pending,
        }
      });
      cleanup.await;
      let (_, _, left_exit, right_exit) = pending;

      [left_exit, right_exit]
        .into_iter()
        .flatten()
        .fold(Exit::Failure(Cause::Interrupt), combine)
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Exit preserves every failure other than the interruption that initiated the cleanup"
  )
)]
#[must_use]
fn after_interruption<A, E>(exit: Exit<A, E>) -> Exit<(), E> {
  match exit {
    Exit::Success(value) => discard(value),
    Exit::Failure(Cause::Interrupt) => Exit::Success(()),
    Exit::Failure(cause) => Exit::Failure(cause),
  }
}

fn record<T>(
  slot: &mut Option<T>,
  future: core::pin::Pin<&mut (impl core::future::Future<Output = T> + ?Sized)>,
  cx: &mut Context<'_>,
) -> Result<(), Never> {
  *slot = match slot.take() {
    Some(recorded) => Some(recorded),
    None => match future.poll(cx) {
      Poll::Ready(value) => Some(value),
      Poll::Pending => None,
    },
  };

  Ok(())
}
