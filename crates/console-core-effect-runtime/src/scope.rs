//! Scope ownership, fiber completion, and children-before-resources cleanup.

use core::future::poll_fn;
use core::task::{Context, Poll};
use std::boxed::Box;
use std::sync::Arc;
use std::vec::Vec;

use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;

use super::{Cancel, ContextOf, Effect, Task, combine, guarded, interruptible, poll_with};
use crate::{Cause, Exit};
use console_core_effect_fiber::{
  ChildCompletion, Fiber, after_interruption, endpoints, poll_join,
};

impl<E, R> super::ScopedDriver<E, R> {
  #[doc = r"Consume the child's one result, including any cleanup failure.

```compile_fail,E0382
use console_core_effect_runtime::{Fiber, ScopedDriver};
async fn twice(driver: &ScopedDriver<(), ()>, child: Fiber<u8, ()>) {
  let _first = driver.join(child).await;
  let _again = driver.await_exit(child).await;
}
```"]
  pub async fn join<A>(&self, child: Fiber<A, E>) -> Exit<A, E>
  where
    A: Send + 'static,
    E: Send + 'static,
  {
    match self.await_exit(child).await {
      Exit::Success(exit) => exit,
      Exit::Failure(cause) => Exit::Failure(cause),
    }
  }

  #[doc = r"Observe a child interruption as data. Parent interruption still stops the wait.
The scope drains any child whose result was never collected."]
  pub async fn await_exit<A>(&self, child: Fiber<A, E>) -> Exit<Exit<A, E>, E>
  where
    A: Send + 'static,
    E: Send + 'static,
  {
    poll_fn(|cx| match self.0.cancel.watch(cx.waker()) {
      Ok(Poll::Ready(())) => Poll::Ready(Exit::Failure(Cause::Interrupt)),
      Ok(Poll::Pending) => poll_join(&child, cx).map(Exit::Success),
    })
    .await
  }
}

struct ChildTask<E> {
  cancel: Cancel,
  task: Option<Task<(), E>>,
  completion: Box<dyn ChildCompletion<E> + Send>,
}

impl<E> ChildTask<E> {
  fn poll(&mut self, cx: &mut Context<'_>) -> Result<Poll<()>, Never> {
    Ok(match self.task.as_mut() {
      Some(task) => match task.as_mut().poll(cx) {
        Poll::Pending => Poll::Pending,
        Poll::Ready(_) => {
          self.task = None;
          Poll::Ready(())
        }
      },
      None => Poll::Ready(()),
    })
  }
}

pub(super) struct Scope<E>(Arc<Mutex<OpenScope<E>>>);

impl<E> Clone for Scope<E> {
  fn clone(&self) -> Self {
    Self(Arc::clone(&self.0))
  }
}

struct OpenScope<E> {
  children: Vec<ChildTask<E>>,
  finalizers: Vec<Task<(), E>>,
}

impl<E> Default for Scope<E> {
  fn default() -> Self {
    Self(Arc::new(Mutex::new(OpenScope {
      children: Vec::new(),
      finalizers: Vec::new(),
    })))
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
    context.cancel.clone(),
    Box::pin(async move {
      let cancel = Cancel::default();
      let Ok(child_ends) = endpoints(cancel.clone());
      let work = scoped(
        effect,
        ContextOf {
          cancel: cancel.clone(),
          ..context.clone()
        },
      );
      let child = ChildTask {
        cancel,
        task: Some(Box::pin(async move {
          let exit = work.await;
          let Ok(()) = child_ends.publisher.publish(exit);

          Exit::Success(())
        })),
        completion: child_ends.completion,
      };

      context.scope.0.lock().children.push(child);
      Exit::Success(child_ends.fiber)
    }),
  )
  .await
}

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
  scoped_with(move |environment| effect.run(environment), context)
}

#[must_use]
pub(super) fn scoped_with<'scope, A, E, R, ParentError>(
  run: impl FnOnce(ContextOf<E, R>) -> super::ScopedTask<'scope, A, E> + Send + 'scope,
  context: ContextOf<ParentError, R>,
) -> super::ScopedTask<'scope, A, E>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  let ContextOf {
    services,
    trace,
    clock,
    concurrency,
    cancel,
    scope: _,
  } = context;
  Box::pin(async move {
    let scope = Scope::default();
    let task = guarded(
      run(ContextOf {
        services,
        trace,
        clock,
        concurrency,
        cancel,
        scope: scope.clone(),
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
        Poll::Pending => {
          let Ok(_progress) = poll_children(children, cx);
          Poll::Pending
        }
      }
    });
    let mut result = body_exit.await;
    let (body, mut children) = pending;
    drop(body);

    let Ok(()) = interrupt_and_drain(&mut children).await;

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

async fn interrupt_and_drain<E>(children: &mut Vec<ChildTask<E>>) -> Result<(), Never> {
  for child in children.iter() {
    let Ok(()) = child.cancel.interrupt();
  }

  let Ok(drained) = poll_with(children, |active, cx| {
    let Ok(progress) = poll_children(active, cx);
    progress
  });
  drained.await;
  Ok(())
}

fn poll_children<E>(
  children: &mut Vec<ChildTask<E>>,
  cx: &mut Context<'_>,
) -> Result<Poll<()>, Never> {
  let mut drained = Poll::Ready(());

  let status = &mut drained;
  children.retain_mut(move |child| match child.poll(cx) {
    Ok(Poll::Ready(())) => {
      let Ok(joined) = child.completion.joined();
      joined.is_none()
    }
    Ok(Poll::Pending) => {
      *status = Poll::Pending;
      true
    }
  });

  Ok(drained)
}

enum Selected<A, E> {
  Left(Exit<A, E>),
  Right(Exit<A, E>),
  Interrupted,
}

async fn select_branch<A, E>(
  branches: &mut (Task<A, E>, Task<A, E>),
  parent: &Cancel,
) -> Result<Selected<A, E>, Never> {
  let Ok(first_exit) = poll_with(branches, move |(left, right), cx| {
    match parent.watch(cx.waker()) {
      Ok(Poll::Ready(())) => return Poll::Ready(Selected::Interrupted),
      Ok(Poll::Pending) => {}
    }

    match left.as_mut().poll(cx) {
      Poll::Ready(exit) => Poll::Ready(Selected::Left(exit)),
      Poll::Pending => right.as_mut().poll(cx).map(Selected::Right),
    }
  });

  Ok(first_exit.await)
}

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
  let left_cancel = Cancel::default();
  let right_cancel = Cancel::default();
  let left_branch = scoped(
    first,
    ContextOf {
      cancel: left_cancel.clone(),
      ..context.clone()
    },
  );
  let right_branch = scoped(
    second,
    ContextOf {
      cancel: right_cancel.clone(),
      ..context.clone()
    },
  );
  let mut branches = (left_branch, right_branch);
  let Ok(winner) = select_branch(&mut branches, &context.cancel).await;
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
