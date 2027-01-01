//! Structured host effects. Each run owns its fibers and drives cleanup before publishing its exit.

#![forbid(unsafe_code)]

mod body;
mod collection;
mod composition;
mod diagnostics;
mod layer;
mod scope;
mod testing;
mod tracing;

pub use testing::{DriveError, TestDriver};
pub use tracing::TraceContext;

use console_core_time::{Duration, DurationArithmetic};
use core::future::{Future, poll_fn};
use core::num::NonZeroU32;
use core::ops::ControlFlow;
use core::pin::Pin;
use core::task::{Context, Poll};
use std::boxed::Box;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread;
use std::vec::Vec;

use console_core_arithmetic::WithinLimitsAdd;
pub use console_core_effect_latch::Signal;
use console_core_effect_latch::{Cancel, Interrupted};
use console_core_effect_scheduler::{DriverWait, drive, poll_with, yield_once};
use console_core_failures::{Classified, Recovery};
use console_core_iteration::{Step, iterate_async};
use console_core_never::Never;
use console_core_schedules::{Cursor, Decision, Elapsed, Policy};
use console_core_state_machine::portable;
pub use console_program_lifetime::{Cause, Defect, Exit};
use console_operating_system_waiting::clock::LiveClock;

pub use body::{AsyncClock, yield_now};
pub use collection::{Concurrency, PendingEffects};
pub use console_core_effect_clock::TestClock;
pub use console_core_effect_deferred::{Completer, Deferred, deferred};
pub use console_core_effect_fiber::Fiber;
use console_core_effect_fiber::{discard, poll_join};
pub use layer::AsyncLayer;
use scope::{Scope, race, registered, scoped};

type ScopedTask<'scope, A, E> = Pin<Box<dyn Future<Output = Exit<A, E>> + Send + 'scope>>;
type Task<A, E> = ScopedTask<'static, A, E>;
type Recipe<A, E, R> = dyn Fn(ContextOf<E, R>) -> Task<A, E> + Send + Sync;

#[doc = "Access to the effect runtime inside a structured, interruptible scope."]
pub struct ScopedDriver<E, R>(ContextOf<E, R>);

#[derive(Clone, Copy)]
pub enum JoinMode {
  #[doc = "Collect published replies immediately, including an empty batch."]
  Ready,
  #[doc = "Suspend until a reply arrives or no children remain."]
  Wait,
}

enum JoinProgress<E> {
  Polling,
  Failed(Cause<E>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repetition {
  pub completed: u64,
  pub elapsed: Duration,
  pub last_delay: Option<Duration>,
}

struct Attempts<C> {
  driver: C,
  began: Duration,
  completed: u64,
  last_delay: Option<Duration>,
}

enum ScheduledRun {
  Continue,
  Finish,
}

impl From<bool> for ScheduledRun {
  fn from(again: bool) -> Self {
    match again {
      true => Self::Continue,
      false => Self::Finish,
    }
  }
}

impl ScheduledRun {
  fn next(
    self,
    driver: &mut impl Cursor,
    elapsed: impl FnOnce() -> Elapsed,
  ) -> Result<Decision, Never> {
    match self {
      Self::Continue => driver.advance(elapsed()),
      Self::Finish => Ok(Decision::Finished),
    }
  }
}

impl<E, R> ScopedDriver<E, R>
where
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  #[doc = "Use the same time origin as the scope's timers and retry schedules."]
  pub fn clock(&self) -> Result<AsyncClock, Never> {
    Ok(AsyncClock(self.0.clock.clone()))
  }

  pub async fn run<A: Send + 'static>(&self, effect: Effect<A, E, R>) -> Exit<A, E> {
    effect.run(self.0.clone()).await
  }

  #[doc = "Acquire and serve in a fresh scope. The continuation may borrow the caller's state until cleanup finishes."]
  pub async fn run_scoped_then<A, B>(
    &self,
    open: Effect<A, E, R>,
    serve: impl FnOnce(A) -> Effect<B, E, R> + Send,
  ) -> Exit<B, E>
  where
    A: Send + 'static,
    B: Send + 'static,
  {
    scope::scoped_with(
      move |context| {
        Box::pin(async move {
          match open.run(context.clone()).await {
            Exit::Success(value) => serve(value).run(context).await,
            Exit::Failure(cause) => Exit::Failure(cause),
          }
        })
      },
      self.0.clone(),
    )
    .await
  }

  #[doc = "Collect all replies currently available, retaining pending fibers."]
  pub async fn join_ready<A: Send + 'static>(
    &self,
    fibers: &mut Vec<Fiber<A, E>>,
    mode: JoinMode,
  ) -> Exit<Vec<A>, E> {
    let Ok(batch) = poll_with(fibers, |pending, cx| self.poll_ready(pending, mode, cx));

    batch.await
  }

  fn poll_ready<A: Send + 'static>(
    &self,
    pending: &mut Vec<Fiber<A, E>>,
    mode: JoinMode,
    cx: &Context<'_>,
  ) -> Poll<Exit<Vec<A>, E>> {
    match self.0.cancel.watch(cx.waker()) {
      Ok(Poll::Ready(())) => return Poll::Ready(Exit::Failure(Cause::Interrupt)),
      Ok(Poll::Pending) => {}
    }

    let Ok((progress, answers)) = Self::collect_ready(pending, cx);

    match (progress, mode, answers.as_slice(), pending.as_slice()) {
      (JoinProgress::Failed(fault), _, _, _) => {
        Poll::Ready(combine_failure(fault, discard(answers)))
      }
      (JoinProgress::Polling, JoinMode::Wait, [], [_, ..]) => Poll::Pending,
      (JoinProgress::Polling, _, _, _) => Poll::Ready(Exit::Success(answers)),
    }
  }

  fn collect_ready<A: Send + 'static>(
    pending: &mut Vec<Fiber<A, E>>,
    cx: &Context<'_>,
  ) -> Result<(JoinProgress<E>, Vec<A>), Never> {
    let mut progress = JoinProgress::Polling;
    let mut answers = Vec::new();
    let status = &mut progress;
    let collected = &mut answers;
    pending.retain(move |fiber| {
      match status {
        JoinProgress::Failed(_) => return true,
        JoinProgress::Polling => {}
      }

      match poll_join(fiber, cx) {
        Poll::Ready(Exit::Success(value)) => {
          collected.push(value);
          false
        }
        Poll::Ready(Exit::Failure(fault)) => {
          *status = JoinProgress::Failed(fault);
          false
        }
        Poll::Pending => true,
      }
    });

    Ok((progress, answers))
  }
}

struct ContextOf<E, R> {
  services: Arc<R>,
  trace: TraceContext,
  clock: console_core_effect_clock::Clock,
  concurrency: NonZeroU32,
  cancel: Cancel,
  scope: Scope<E>,
}

impl<E, R> Clone for ContextOf<E, R> {
  fn clone(&self) -> Self {
    let Ok(context) = self.with_services(self.services.clone());

    context
  }
}

impl<E, R> ContextOf<E, R> {
  fn with_services<S>(&self, services: Arc<S>) -> Result<ContextOf<E, S>, Never> {
    Ok(ContextOf {
      services,
      trace: self.trace.clone(),
      clock: self.clock.clone(),
      concurrency: self.concurrency,
      cancel: self.cancel.clone(),
      scope: self.scope.clone(),
    })
  }
}

#[must_use]
fn interruptible<A, E>(cancel: Cancel, work: Task<A, E>) -> Task<A, E>
where
  A: Send + 'static,
  E: Send + 'static,
{
  guarded(work, Some(cancel))
}

#[must_use]
fn guarded<'scope, A, E>(
  work: ScopedTask<'scope, A, E>,
  cancel: Option<Cancel>,
) -> ScopedTask<'scope, A, E>
where
  A: Send + 'static,
  E: Send + 'static,
{
  let mut pending = Some(work);
  Box::pin(poll_fn(move |cx| {
    poll_guarded(&mut pending, cancel.as_ref(), cx)
  }))
}

fn poll_guarded<A, E>(
  pending: &mut Option<ScopedTask<'_, A, E>>,
  cancel: Option<&Cancel>,
  cx: &mut Context<'_>,
) -> Poll<Exit<A, E>> {
  let exit = match try_poll(pending.as_mut(), cancel, cx) {
    Ok(Poll::Pending) => return Poll::Pending,
    Ok(Poll::Ready(done)) => done,
    Err(payload) => Exit::Failure(Cause::Die(Defect::Panic(payload))),
  };

  let dropped = pending.take();
  let cleanup = discard(dropped);
  Poll::Ready(combine(exit, cleanup))
}

fn try_poll<A, E>(
  task: Option<&mut ScopedTask<'_, A, E>>,
  cancel: Option<&Cancel>,
  cx: &mut Context<'_>,
) -> thread::Result<Poll<Exit<A, E>>> {
  catch_unwind(AssertUnwindSafe(move || {
    match cancel.map(|token| token.watch(cx.waker())) {
      Some(Ok(Poll::Ready(()))) => return Poll::Ready(Exit::Failure(Cause::Interrupt)),
      Some(Ok(Poll::Pending)) | None => {}
    }

    match task {
      Some(future) => future.as_mut().poll(cx),
      None => Poll::Ready(Exit::Failure(Cause::Die(Defect::ClosedScope))),
    }
  }))
}

#[must_use]
fn combine<A, E>(exit: Exit<A, E>, finalizer: Exit<(), E>) -> Exit<A, E> {
  match (exit, finalizer) {
    (work_exit, Exit::Success(())) => work_exit,
    (Exit::Success(value), Exit::Failure(cleanup)) => combine_failure(cleanup, discard(value)),
    (Exit::Failure(work), Exit::Failure(cleanup)) => {
      combine_failure(work, Exit::Failure(cleanup))
    }
  }
}

#[must_use]
fn combine_failure<A, E>(work: Cause<E>, finalizer: Exit<(), E>) -> Exit<A, E> {
  Exit::Failure(match finalizer {
    Exit::Success(()) => work,
    Exit::Failure(cleanup) => Cause::Sequential(Box::new(work), Box::new(cleanup)),
  })
}

#[must_use]
fn from_result<A, E>(result: Result<A, E>) -> Exit<A, E> {
  match result {
    Ok(value) => Exit::Success(value),
    Err(error) => Exit::Failure(Cause::Fail(error)),
  }
}

#[doc = "A reusable recipe. The future factory runs once per execution or retry attempt."]
#[must_use]
pub struct Effect<Value, Error, Dependency = ()>(Arc<Recipe<Value, Error, Dependency>>);

impl<A, E, R> Clone for Effect<A, E, R> {
  fn clone(&self) -> Self {
    Self(Arc::clone(&self.0))
  }
}

impl<A, E, R> Effect<A, E, R>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  fn recipe<F>(make: impl Fn(ContextOf<E, R>) -> F + Send + Sync + 'static) -> Self
  where
    F: Future<Output = Exit<A, E>> + Send + 'static,
  {
    Self::boxed_recipe(move |context| Box::pin(make(context)))
  }

  fn boxed_recipe(make: impl Fn(ContextOf<E, R>) -> Task<A, E> + Send + Sync + 'static) -> Self {
    Self(Arc::new(make))
  }

  #[doc = "Keep the immutable input alive for each execution, including a finalizer that outlives the recipe which registered it."]
  fn recipe_with<T, F>(
    input: T,
    make: impl Fn(ContextOf<E, R>, Arc<T>) -> F + Send + Sync + 'static,
  ) -> Self
  where
    T: Send + Sync + 'static,
    F: Future<Output = Exit<A, E>> + Send + 'static,
  {
    let shared = Arc::new(input);
    Self::recipe(move |context| make(context, Arc::clone(&shared)))
  }

  #[must_use]
  fn run(&self, context: ContextOf<E, R>) -> Task<A, E> {
    (self.0)(context)
  }

  #[doc = "Wrap an interruptible Rust future that uses the provided services."]
  pub fn from_async<F>(make: impl Fn(Arc<R>) -> F + Send + Sync + 'static) -> Self
  where
    F: Future<Output = Result<A, E>> + Send + 'static,
  {
    Self::from_exit(move |services| {
      let work = make(services);
      async move { from_result(work.await) }
    })
  }

  pub fn from_exit<F>(make: impl Fn(Arc<R>) -> F + Send + Sync + 'static) -> Self
  where
    F: Future<Output = Exit<A, E>> + Send + 'static,
  {
    Self::recipe_with(make, move |context, call| async move {
      interruptible(
        context.cancel,
        Box::pin(async move { call(context.services).await }),
      )
      .await
    })
  }

  pub fn and_then<B>(
    self,
    next: impl Fn(A) -> Effect<B, E, R> + Send + Sync + 'static,
  ) -> Effect<B, E, R>
  where
    B: Send + 'static,
  {
    Effect::recipe_with(next, move |context, then| {
      let work = self.run(context.clone());
      async move {
        match work.await {
          Exit::Success(value) => then(value).run(context).await,
          Exit::Failure(cause) => Exit::Failure(cause),
        }
      }
    })
  }

  pub fn map<B>(self, map: impl Fn(A) -> B + Send + Sync + 'static) -> Effect<B, E, R>
  where
    B: Send + 'static,
  {
    Effect::recipe_with(map, move |context, transform| {
      let work = self.run(context);
      async move {
        match work.await {
          Exit::Success(value) => Exit::Success(transform(value)),
          Exit::Failure(cause) => Exit::Failure(cause),
        }
      }
    })
  }

  /// Bind a service without running the recipe. Each run has its own scope
  /// and shares the supplied service with other runs of this recipe.
  pub fn provide(self, service: R) -> Effect<A, E> {
    AsyncLayer::value(service).provide(self)
  }

  #[doc = "Project the service requirement out of a wider, statically typed environment."]
  pub fn requiring<S>(
    self,
    select: impl Fn(&S) -> Arc<R> + Send + Sync + 'static,
  ) -> Effect<A, E, S>
  where
    S: Send + Sync + 'static,
  {
    Effect::recipe_with(select, move |context: ContextOf<E, S>, select_service| {
      let work = self.clone();
      async move {
        let Ok(selected) = context.with_services(select_service(&context.services));

        work.run(selected).await
      }
    })
  }

  #[doc = "Interrupt and await children, then release this scope's resources in reverse order."]
  #[doc = "Unobserved child failures are appended to the scope's exit."]
  pub fn scoped(self) -> Self {
    Self::recipe(move |context| scoped(self.clone(), context))
  }

  #[doc = "Each failed attempt closes its own scope before the schedule is consulted."]
  #[doc = "Only a plain typed failure is retried."]
  pub fn retry(self, schedule: impl Policy) -> Self {
    self.retry_when(schedule, |_| Recovery::Retryable)
  }

  #[doc = "Retry only typed failures whose classification permits recovery."]
  pub fn retry_classified(self, schedule: impl Policy) -> Self
  where
    E: Classified,
  {
    self.retry_when(schedule, |fault| {
      let Ok(classification) = fault.classification();
      classification.recovery
    })
  }

  #[doc = "Retry plain typed failures selected by the supplied recovery policy."]
  pub fn retry_when(
    self,
    schedule: impl Policy,
    classify: impl Fn(&E) -> Recovery + Send + Sync + 'static,
  ) -> Self {
    self.run_scheduled(schedule, None, Self::propagate, move |exit| match exit {
      Exit::Failure(Cause::Fail(error)) => match classify(error) {
        Recovery::Retryable => ScheduledRun::Continue,
        Recovery::Fatal => ScheduledRun::Finish,
      },
      Exit::Success(_)
      | Exit::Failure(Cause::Interrupt | Cause::Die(_) | Cause::Sequential(_, _)) => {
        ScheduledRun::Finish
      }
    })
  }

  #[doc = "Run once, then repeat after each success while the schedule continues."]
  #[doc = "Every iteration closes its scope. Return the final value or the first failure."]
  pub fn repeat(self, schedule: impl Policy) -> Self {
    self.repeat_while(schedule, |_| true)
  }

  #[doc = "Delay even the first run. A policy with no steps returns None without invoking the job."]
  pub fn schedule(self, schedule: impl Policy) -> Effect<Option<A>, E, R> {
    self.map(Some).run_scheduled(
      schedule,
      Some(|| None),
      Effect::propagate,
      |exit| match exit {
        Exit::Success(_) => ScheduledRun::Continue,
        Exit::Failure(_) => ScheduledRun::Finish,
      },
    )
  }

  pub fn repeat_until(
    self,
    schedule: impl Policy,
    done: impl Fn(&A) -> bool + Send + Sync + 'static,
  ) -> Self {
    self.repeat_while(schedule, move |answer| !done(answer))
  }

  pub fn repeat_while(
    self,
    schedule: impl Policy,
    again: impl Fn(&A) -> bool + Send + Sync + 'static,
  ) -> Self {
    self.run_scheduled(schedule, None, Self::propagate, move |exit| match exit {
      Exit::Success(answer) => ScheduledRun::from(again(answer)),
      Exit::Failure(_) => ScheduledRun::Finish,
    })
  }

  #[doc = "Recover a plain typed failure once, after the attempt releases its resources."]
  pub fn repeat_or_else(
    self,
    schedule: impl Policy,
    fallback: impl Fn(E, Repetition) -> Self + Send + Sync + 'static,
  ) -> Self {
    self.run_scheduled(
      schedule,
      None,
      move |error, meta| Ok(fallback(error, meta)),
      |exit| match exit {
        Exit::Success(_) => ScheduledRun::Continue,
        Exit::Failure(_) => ScheduledRun::Finish,
      },
    )
  }

  fn propagate(error: E, _meta: Repetition) -> Result<Self, E> {
    Err(error)
  }

  fn run_scheduled(
    self,
    schedule: impl Policy,
    empty: Option<fn() -> A>,
    recover: impl Fn(E, Repetition) -> Result<Self, E> + Send + Sync + 'static,
    decide: impl Fn(&Exit<A, E>) -> ScheduledRun + Send + Sync + 'static,
  ) -> Self {
    Self::recipe_with((decide, recover), move |context, next_step| {
      let attempt = self.clone();
      async move {
        let Ok(mut driver) = schedule.begin();
        let Ok(began) = context.clock.elapsed();
        let last_delay = match Self::initial_delay(&mut driver, empty, &context).await {
          Ok(ControlFlow::Break(value)) => return Exit::Success(value),
          Ok(ControlFlow::Continue(delay)) => delay,
          Err(cause) => return Exit::Failure(cause),
        };
        let start = Attempts {
          driver,
          began,
          completed: 0,
          last_delay,
        };
        let (policy_for_exit, on_failure) = &*next_step;
        let result = iterate_async(start, |state| {
          attempt.run_attempt(state, &context, policy_for_exit, on_failure)
        })
        .await;

        match result {
          Ok(exit) => exit,
          Err(cause) => Exit::Failure(cause),
        }
      }
    })
  }

  async fn initial_delay(
    driver: &mut impl Cursor,
    empty: Option<fn() -> A>,
    context: &ContextOf<E, R>,
  ) -> Result<ControlFlow<A, Option<Duration>>, Cause<E>> {
    let no_value = match empty {
      None => return Ok(ControlFlow::Continue(None)),
      Some(make) => make,
    };
    let Ok(first) = driver.advance(Elapsed {
      total: Duration::ZERO,
      this_try: Duration::ZERO,
    });

    match first {
      Decision::Finished => Ok(ControlFlow::Break(no_value())),
      Decision::Continue(gap) => {
        Self::pause(gap, context).await?;
        Ok(ControlFlow::Continue(Some(gap)))
      }
    }
  }

  async fn run_attempt<C: Cursor>(
    &self,
    mut state: Attempts<C>,
    context: &ContextOf<E, R>,
    decide: &impl Fn(&Exit<A, E>) -> ScheduledRun,
    recover: &impl Fn(E, Repetition) -> Result<Self, E>,
  ) -> Result<Step<Attempts<C>, Exit<A, E>>, Cause<E>> {
    let Ok(trying) = context.clock.elapsed();
    let exit = scoped(self.clone(), context.clone()).await;
    let Ok(decision) = decide(&exit).next(&mut state.driver, || {
      let Ok(now) = context.clock.elapsed();
      Elapsed {
        total: now.within_limits_subtract(state.began),
        this_try: now.within_limits_subtract(trying),
      }
    });

    match decision {
      Decision::Finished => Self::finish_schedule(exit, state, context, recover)
        .await
        .map(Step::Halt),
      Decision::Continue(gap) => {
        Self::between_attempts(exit, gap, context).await?;
        state.completed = state.completed.within_limits_add(1);
        state.last_delay = Some(gap);
        Ok(Step::Again(state))
      }
    }
  }

  async fn finish_schedule<C: Cursor>(
    exit: Exit<A, E>,
    state: Attempts<C>,
    context: &ContextOf<E, R>,
    recover: &impl Fn(E, Repetition) -> Result<Self, E>,
  ) -> Result<Exit<A, E>, Cause<E>> {
    let failure = match exit {
      Exit::Failure(Cause::Fail(error)) => error,
      Exit::Success(_)
      | Exit::Failure(Cause::Interrupt | Cause::Die(_) | Cause::Sequential(_, _)) => {
        return Ok(exit);
      }
    };
    let Ok(now) = context.clock.elapsed();
    let meta = Repetition {
      completed: state.completed,
      elapsed: now.within_limits_subtract(state.began),
      last_delay: state.last_delay,
    };
    let recovery = recover(failure, meta).map_err(Cause::Fail)?;
    context
      .cancel
      .check()
      .map_err(|Interrupted| Cause::Interrupt)?;
    Ok(recovery.run(context.clone()).await)
  }

  async fn between_attempts(
    exit: Exit<A, E>,
    gap: Duration,
    context: &ContextOf<E, R>,
  ) -> Result<(), Cause<E>> {
    match discard(exit) {
      Exit::Success(()) => {}
      Exit::Failure(cause) => return Err(cause),
    }

    Self::pause(gap, context).await
  }

  async fn pause(gap: Duration, context: &ContextOf<E, R>) -> Result<(), Cause<E>> {
    let wait = Effect::sleep(gap).with_span("schedule.wait");

    match wait.run(context.clone()).await {
      Exit::Success(()) => {}
      Exit::Failure(cause) => return Err(cause),
    }

    Ok(())
  }

  pub fn fork_scoped(self) -> Effect<Fiber<A, E>, E, R> {
    Effect::recipe(move |context| {
      let child = self.clone();
      async move { registered(child, context).await }
    })
  }

  #[doc = r"Each run starts a fresh scoped child and consumes its result once."]
  pub fn fork_join(self) -> Self {
    Self::with_scoped_driver(move |driver| {
      let start = self.clone().fork_scoped();
      Box::pin(async move {
        match driver.run(start).await {
          Exit::Success(child) => driver.join(child).await,
          Exit::Failure(cause) => Exit::Failure(cause),
        }
      })
    })
  }

  #[doc = "Drive a custom scheduler whose children are drained on exit."]
  pub fn with_scoped_driver(
    make: impl for<'scope> Fn(
      &'scope ScopedDriver<E, R>,
    ) -> Pin<Box<dyn Future<Output = Exit<A, E>> + Send + 'scope>>
    + Send
    + Sync
    + 'static,
  ) -> Self {
    Self::with_scoped_input(make, |driver, run| run(driver))
  }

  #[doc = "Borrow immutable recipe inputs for the duration of a run. Children drain before the scope releases its resources."]
  pub fn with_scoped_input<T: Send + Sync + 'static>(
    input: T,
    make: impl for<'scope> Fn(
      &'scope ScopedDriver<E, R>,
      &'scope T,
    ) -> Pin<Box<dyn Future<Output = Exit<A, E>> + Send + 'scope>>
    + Send
    + Sync
    + 'static,
  ) -> Self {
    Self::recipe_with((input, make), move |context, body| async move {
      let driver = ScopedDriver(context);
      (body.1)(&driver, &body.0).await
    })
    .scoped()
  }

  #[doc = "Drive a bounded sequence of effectful steps with one live continuation."]
  #[doc = "Each step receives the number of turns available after it."]
  pub fn unfold_bounded<S>(
    initial: S,
    budget: NonZeroU32,
    step: impl Fn(S, u32) -> Effect<ControlFlow<A, S>, E, R> + Send + Sync + 'static,
    exhausted: impl Fn() -> E + Send + Sync + 'static,
  ) -> Self
  where
    S: Clone + Send + Sync + 'static,
  {
    Self::recipe_with((step, exhausted), move |context, actions| {
      let mut state = initial.clone();
      async move {
        let (advance, budget_fault) = actions.as_ref();

        for remaining in (0..budget.get()).rev() {
          match advance(state, remaining).run(context.clone()).await {
            Exit::Success(ControlFlow::Break(value)) => return Exit::Success(value),
            Exit::Success(ControlFlow::Continue(next)) => state = next,
            Exit::Failure(fault) => return Exit::Failure(fault),
          }
        }

        Exit::Failure(Cause::Fail(budget_fault()))
      }
    })
  }

  #[doc = "Use the first exit and wait for the other fiber's cleanup."]
  #[doc = "Simultaneous completions are resolved left first."]
  pub fn race(self, other: Self) -> Self {
    Self::recipe(move |context| race(self.clone(), other.clone(), context))
  }

  #[doc = "Interrupt the work at the deadline and produce the supplied typed error after cleanup."]
  pub fn timeout(self, gap: Duration, elapsed: impl Fn() -> E + Send + Sync + 'static) -> Self {
    let timer = Self::fail(elapsed).delay(gap);
    self.race(timer)
  }
}

impl<E, R> Effect<(), E, R>
where
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  pub fn sleep(gap: Duration) -> Self {
    Self::recipe(move |context| async move {
      let clock = context.clock;
      interruptible(
        context.cancel,
        Box::pin(async move {
          let Ok(delay) = clock.sleep(gap);
          delay.await;

          Exit::Success(())
        }),
      )
      .await
    })
  }
}

impl<A, E, R> Effect<Arc<A>, E, R>
where
  A: Send + Sync + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  #[doc = "Share an acquired value with children of this scope and release it once."]
  pub fn acquire_release<F>(
    acquire: Effect<A, E, R>,
    release: impl Fn(Arc<A>) -> F + Send + Sync + 'static,
  ) -> Self
  where
    F: Future<Output = Result<(), E>> + Send + 'static,
  {
    Self::recipe_with(release, move |context, release_value| {
      let acquisition = acquire.run(context.clone());
      async move {
        match acquisition.await {
          Exit::Success(value) => {
            let shared = Arc::new(value);
            let owned = Arc::clone(&shared);
            let cleanup = Box::pin(async move { from_result(release_value(owned).await) });
            let Ok(()) = context.scope.finalize(cleanup);

            Exit::Success(shared)
          }
          Exit::Failure(cause) => Exit::Failure(cause),
        }
      }
    })
  }
}

#[doc = "Owns a root fiber until it publishes the exit after cleanup."]
#[must_use]
pub struct Running<A, E> {
  reply: Deferred<Exit<A, E>>,
  cancel: Cancel,
}

impl<A, E> Running<A, E> {
  pub fn interrupt(&self) -> Result<(), Never> {
    self.cancel.interrupt()
  }

  #[doc = r"Waiting consumes the right to collect the root exit.

```compile_fail,E0382
use console_core_effect_runtime::Running;
fn twice(running: Running<(), ()>) {
  let _first = running.wait();
  let _second = running.wait();
}
```"]
  #[must_use]
  pub fn wait(self) -> Exit<A, E> {
    drive(self, DriverWait::Reply)
  }
}

impl<A, E> Future for Running<A, E> {
  type Output = Exit<A, E>;

  fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
    Pin::new(&mut self.reply).poll(cx).map(|reply| match reply {
      Some(exit) => exit,
      None => Exit::Failure(Cause::Die(Defect::ClosedScope)),
    })
  }
}

impl<A, E> Drop for Running<A, E> {
  fn drop(&mut self) {
    let Ok(()) = self.interrupt();
  }
}

#[doc = "Runs all fibers of each root on one driver thread. A test clock uses the same driver."]
#[doc = "A started root drives its own cleanup even when both the runtime and result handle are dropped."]
#[derive(Clone)]
pub struct Runtime(console_core_effect_clock::Clock, TraceContext);

impl Default for Runtime {
  fn default() -> Self {
    let Ok(clock) = console_core_effect_clock::Clock::live();

    Self(clock, TraceContext::default())
  }
}

impl From<TestClock> for Runtime {
  fn from(clock: TestClock) -> Self {
    Self(
      console_core_effect_clock::Clock::Test(clock),
      TraceContext::default(),
    )
  }
}

impl Runtime {
  #[must_use]
  pub fn run<A, E, R>(&self, effect: Effect<A, E, R>, services: R) -> Exit<A, E>
  where
    A: Send + 'static,
    E: Send + 'static,
    R: Send + Sync + 'static,
  {
    let Ok(context) = self.context::<E, R>(services);
    let clock = context.clock.clone();

    drive(scoped(effect, context), DriverWait::Timers(&clock))
  }

  fn context<E, R>(&self, services: R) -> Result<ContextOf<E, R>, Never> {
    let Ok(root_clock) = self.0.for_root();

    Ok(ContextOf {
      services: Arc::new(services),
      trace: self.1.clone(),
      clock: root_clock,
      concurrency: NonZeroU32::MIN,
      cancel: Cancel::default(),
      scope: Scope::default(),
    })
  }

  pub fn start<A, E, R>(&self, effect: Effect<A, E, R>, services: R) -> io::Result<Running<A, E>>
  where
    A: Send + 'static,
    E: Send + 'static,
    R: Send + Sync + 'static,
  {
    let Ok((send, reply)) = deferred();
    let Ok(context) = self.context::<E, R>(services);
    let cancel = context.cancel.clone();
    let builder = thread::Builder::new().name(std::string::String::from("console-effect"));
    let thread = console_program_lifetime::threads::spawn(builder, move || {
      let clock = context.clock.clone();
      let exit = drive(scoped(effect, context), DriverWait::Timers(&clock));
      let Ok(()) = send.send(exit);
    });
    let driver = console_program_lifetime::threads::LocalThreads::run(thread)?;
    let Ok(()) = console_program_lifetime::threads::let_go(driver);

    Ok(Running { reply, cancel })
  }
}
