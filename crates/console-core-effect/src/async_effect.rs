//! Structured host effects. Each run owns its fibers and drives cleanup before publishing its exit.

mod body;
mod clock;
mod deferred;
mod layer;
mod scope;
mod supervision;

use core::future::{Future, poll_fn};
use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use core::time::Duration;
use std::boxed::Box;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::task::Wake;
use std::thread;

use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_schedules::{Decision, Elapsed};
use console_core_synchronization::nonpoison::Mutex;

use crate::{Cause, Classified, Defect, Exit, Recovery, Schedule};

pub use body::{AsyncClock, yield_now};
pub use clock::TestClock;
pub use deferred::{Completer, Deferred, deferred};
pub use layer::AsyncLayer;
pub use scope::Fiber;
use scope::{Scope, race, registered, scoped};

type FutureBox<A> = Pin<Box<dyn Future<Output = A> + Send>>;
type Task<A, E> = FutureBox<Exit<A, E>>;
type Recipe<A, E, R> = dyn Fn(ContextOf<E, R>) -> Task<A, E> + Send + Sync;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the root execution owns the scope. Its scheduled children share the scope and environment until its cleanup finishes"
  )
)]
struct ContextOf<E, R> {
  services: Arc<R>,
  clock: clock::Clock,
  cancel: Arc<Cancel>,
  scope: Arc<Scope<E>>,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "cloning only lends the existing service and scope to another task of this execution"
  )
)]
impl<E, R> Clone for ContextOf<E, R> {
  fn clone(&self) -> Self {
    let Ok(context) = self.with_services(Arc::clone(&self.services));

    context
  }
}

impl<E, R> ContextOf<E, R> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "projection preserves the root scope and cancellation token while lending the selected service to its children"
    )
  )]
  fn with_services<S>(&self, services: Arc<S>) -> Result<ContextOf<E, S>, Never> {
    Ok(ContextOf {
      services,
      clock: self.clock.clone(),
      cancel: Arc::clone(&self.cancel),
      scope: Arc::clone(&self.scope),
    })
  }
}

#[derive(Default)]
enum Cancellation {
  #[default]
  Running,
  Waiting(Waker),
  Interrupted,
}

#[derive(Default)]
struct Cancel(Mutex<Cancellation>);

impl Cancel {
  fn interrupt(&self) -> Result<(), Never> {
    let previous = core::mem::replace(&mut *self.0.lock(), Cancellation::Interrupted);

    match previous {
      Cancellation::Waiting(waker) => waker.wake(),
      Cancellation::Interrupted | Cancellation::Running => {}
    }

    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the driver needs the standard Poll protocol to register a waker and observe cancellation"
    )
  )]
  fn watch(&self, waker: &Waker) -> Poll<()> {
    let mut state = self.0.lock();

    match &mut *state {
      Cancellation::Interrupted => Poll::Ready(()),
      Cancellation::Waiting(waiter) => {
        waiter.clone_from(waker);
        Poll::Pending
      }
      Cancellation::Running => {
        *state = Cancellation::Waiting(waker.clone());
        Poll::Pending
      }
    }
  }
}

fn poll_with<'a, S, T>(
  state: &'a mut S,
  mut poll: impl FnMut(&mut S, &mut Context<'_>) -> Poll<T> + 'a,
) -> Result<impl Future<Output = T> + 'a, Never> {
  Ok(poll_fn(move |cx| poll(state, cx)))
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the task delivers its typed Exit when polled"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the driver and its caller hold the two ends of the interrupt signal while the task is running"
  )
)]
fn interruptible<A, E>(cancel: Arc<Cancel>, work: Task<A, E>) -> Task<A, E>
where
  A: Send + 'static,
  E: Send + 'static,
{
  guarded(work, Some(cancel))
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the guarded task reports both polling and cleanup failures through its typed Exit"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the caller can interrupt the task while the driver owns and polls it"
  )
)]
fn guarded<A, E>(work: Task<A, E>, cancel: Option<Arc<Cancel>>) -> Task<A, E>
where
  A: Send + 'static,
  E: Send + 'static,
{
  let mut pending = Some(work);
  Box::pin(poll_fn(move |cx| {
    poll_guarded(&mut pending, cancel.as_deref(), cx)
  }))
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the future protocol yields Pending or a typed Exit"
  )
)]
fn poll_guarded<A, E>(
  pending: &mut Option<Task<A, E>>,
  cancel: Option<&Cancel>,
  cx: &mut Context<'_>,
) -> Poll<Exit<A, E>> {
  let polled_task = pending.as_mut();
  let polled = catch_unwind(AssertUnwindSafe(move || {
    match cancel.map(|token| token.watch(cx.waker())) {
      Some(Poll::Ready(())) => return Poll::Ready(Exit::Failure(Cause::Interrupt)),
      Some(Poll::Pending) | None => {}
    }

    match polled_task {
      Some(future) => future.as_mut().poll(cx),
      None => Poll::Ready(Exit::Failure(Cause::Die(Defect::ClosedScope))),
    }
  }));

  let exit = match polled {
    Ok(Poll::Pending) => return Poll::Pending,
    Ok(Poll::Ready(done)) => done,
    Err(payload) => Exit::Failure(Cause::Die(Defect::Panic(payload))),
  };

  let dropped = pending.take();
  let cleanup = discard(dropped);
  Poll::Ready(combine(exit, cleanup))
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Exit carries both work and finalizer causes"
  )
)]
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
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Exit carries the original and finalizer causes"
  )
)]
fn combine_failure<A, E>(work: Cause<E>, finalizer: Exit<(), E>) -> Exit<A, E> {
  Exit::Failure(match finalizer {
    Exit::Success(()) => work,
    Exit::Failure(cleanup) => Cause::Sequential(Box::new(work), Box::new(cleanup)),
  })
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Exit reports a destructor panic as Defect"
  )
)]
fn discard<A, E>(value: A) -> Exit<(), E> {
  match catch_unwind(AssertUnwindSafe(|| drop(value))) {
    Ok(()) => Exit::Success(()),
    Err(payload) => Exit::Failure(Cause::Die(Defect::Panic(payload))),
  }
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Exit preserves the original result and identifies typed failure"
  )
)]
fn from_result<A, E>(result: Result<A, E>) -> Exit<A, E> {
  match result {
    Ok(value) => Exit::Success(value),
    Err(error) => Exit::Failure(Cause::Fail(error)),
  }
}

#[doc = "A reusable recipe. The future factory runs once per execution or retry attempt."]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "recipes are immutable and may be reused concurrently. Execution owns the mutable state and cleanup"
  )
)]
pub struct Effect<A, E, R = ()>(Arc<Recipe<A, E, R>>);

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "an immutable recipe can be reused while each started execution owns its own state"
  )
)]
impl<A, E, R> Clone for Effect<A, E, R> {
  fn clone(&self) -> Self {
    Self(Arc::clone(&self.0))
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the combinators construct lazy recipes, whose output declares the complete Exit when polled"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "a reusable recipe keeps immutable callbacks alive for each future it starts"
  )
)]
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
    Self(Arc::new(move |context| Box::pin(make(context))))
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
    let factory = Arc::new(make);
    Self::recipe(move |context| {
      let call = Arc::clone(&factory);
      async move {
        interruptible(
          context.cancel,
          Box::pin(async move { call(context.services).await }),
        )
        .await
      }
    })
  }

  pub fn and_then<B>(
    self,
    next: impl Fn(A) -> Effect<B, E, R> + Send + Sync + 'static,
  ) -> Effect<B, E, R>
  where
    B: Send + 'static,
  {
    let continuation = Arc::new(next);
    Effect::recipe(move |context| {
      let work = self.run(context.clone());
      let then = Arc::clone(&continuation);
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
    let mapper = Arc::new(map);
    Effect::recipe(move |context| {
      let work = self.run(context);
      let transform = Arc::clone(&mapper);
      async move {
        match work.await {
          Exit::Success(value) => Exit::Success(transform(value)),
          Exit::Failure(cause) => Exit::Failure(cause),
        }
      }
    })
  }

  #[doc = "Project the service requirement out of a wider, statically typed environment."]
  pub fn requiring<S>(
    self,
    select: impl Fn(&S) -> Arc<R> + Send + Sync + 'static,
  ) -> Effect<A, E, S>
  where
    S: Send + Sync + 'static,
  {
    let selector = Arc::new(select);
    Effect::recipe(move |context: ContextOf<E, S>| {
      let work = self.clone();
      let select_service = Arc::clone(&selector);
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

  #[doc = "Observe the exit after this effect's children and resources have finished."]
  #[doc = "The finalizer runs to completion even when the fiber is interrupted."]
  pub fn on_exit<F>(self, finish: impl Fn(&Exit<A, E>) -> F + Send + Sync + 'static) -> Self
  where
    F: Future<Output = Result<(), E>> + Send + 'static,
  {
    let finalizer = Arc::new(finish);
    Self::recipe(move |context| {
      let work = scoped(self.clone(), context);
      let cleanup = Arc::clone(&finalizer);
      async move {
        let exit = work.await;
        let finalize = match catch_unwind(AssertUnwindSafe(|| cleanup(&exit))) {
          Ok(cleanup_work) => {
            guarded(
              Box::pin(async move { from_result(cleanup_work.await) }),
              None,
            )
            .await
          }
          Err(payload) => Exit::Failure(Cause::Die(Defect::Panic(payload))),
        };
        combine(exit, finalize)
      }
    })
  }

  #[doc = "Each failed attempt closes its own scope before the schedule is consulted."]
  #[doc = "Only a plain typed failure is retried."]
  pub fn retry(self, schedule: Schedule) -> Self {
    self.retry_when(schedule, |_| Recovery::Retryable)
  }

  #[doc = "Retry only typed failures whose classification permits recovery."]
  pub fn retry_classified(self, schedule: Schedule) -> Self
  where
    E: Classified,
  {
    self.retry_when(schedule, |fault| {
      let Ok(classification) = fault.classification();
      classification.recovery
    })
  }

  fn retry_when(
    self,
    schedule: Schedule,
    classify: impl Fn(&E) -> Recovery + Send + Sync + 'static,
  ) -> Self {
    let classification = Arc::new(classify);
    Self::recipe(move |context| {
      let attempt = self.clone();
      let classify_failure = Arc::clone(&classification);
      async move {
        let Ok(mut driver) = schedule.driver();
        let Ok(began) = context.clock.elapsed();

        #[cfg_attr(
          dylint_lib = "explicit054_no_loop",
          expect(
            explicit054_no_loop,
            reason = "each async retry consults the caller's schedule and awaits an interruptible delay before starting another attempt"
          )
        )]
        loop {
          let Ok(trying) = context.clock.elapsed();
          let exit = scoped(attempt.clone(), context.clone()).await;
          let failure = match exit {
            Exit::Failure(Cause::Fail(fault)) => fault,
            Exit::Success(_)
            | Exit::Failure(Cause::Interrupt | Cause::Die(_) | Cause::Sequential(_, _)) => {
              return exit;
            }
          };

          match classify_failure(&failure) {
            Recovery::Fatal => return Exit::Failure(Cause::Fail(failure)),
            Recovery::Retryable => {}
          }

          let Ok(now) = context.clock.elapsed();
          let elapsed = Elapsed {
            total: now.saturating_sub(began),
            this_try: now.saturating_sub(trying),
          };

          match driver.next(elapsed) {
            Ok(Decision::Finished) => return Exit::Failure(Cause::Fail(failure)),
            Ok(Decision::Continue(gap)) => {
              match Effect::sleep(gap).run(context.clone()).await {
                Exit::Success(()) => {}
                Exit::Failure(cause) => return Exit::Failure(cause),
              }

              let Ok(()) = yield_once().await;
            }
          }
        }
      }
    })
  }

  pub fn fork_scoped(self) -> Effect<Fiber<A, E>, E, R> {
    Effect::recipe(move |context| {
      let child = self.clone();
      async move { registered(child, context).await }
    })
  }

  #[doc = "Use the first exit and wait for the other fiber's cleanup."]
  #[doc = "Simultaneous completions are resolved left first."]
  pub fn race(self, other: Self) -> Self {
    Self::recipe(move |context| race(self.clone(), other.clone(), context))
  }

  #[doc = "Interrupt the work at the deadline and produce the supplied typed error after cleanup."]
  pub fn timeout(self, gap: Duration, elapsed: impl Fn() -> E + Send + Sync + 'static) -> Self {
    let timed_out = Arc::new(elapsed);
    let timer = Effect::sleep(gap).and_then(move |()| {
      let make_error = Arc::clone(&timed_out);
      Effect::recipe(move |_| {
        let error = Arc::clone(&make_error);
        async move { Exit::Failure(Cause::Fail(error())) }
      })
    });
    self.race(timer)
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the timer constructs a lazy recipe that reports cancellation through Exit"
  )
)]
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

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "acquisition and release report their typed results at execution time"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the owning scope registers and runs release once. Child tasks may hold an acquired service until they drain"
  )
)]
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
    let release_service = Arc::new(release);
    Self::recipe(move |context| {
      let acquisition = acquire.run(context.clone());
      let release_value = Arc::clone(&release_service);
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
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the caller and driver share an interrupt signal. The driver alone owns the task and cleanup"
  )
)]
pub struct Running<A, E> {
  reply: Deferred<Exit<A, E>>,
  cancel: Arc<Cancel>,
}

impl<A, E> Running<A, E> {
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "interrupt only sends a cancellation signal. Wait reports the typed result after cleanup"
    )
  )]
  pub fn interrupt(&self) {
    let Ok(()) = self.cancel.interrupt();
  }

  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the synchronous driver returns the typed exit after cleanup"
    )
  )]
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
    self.interrupt();
  }
}

struct DriverWake(thread::Thread);

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the standard Wake trait takes Arc receivers so futures can retain and wake the driver"
  )
)]
impl Wake for DriverWake {
  fn wake(self: Arc<Self>) {
    self.0.unpark();
  }

  fn wake_by_ref(self: &Arc<Self>) {
    self.0.unpark();
  }
}

#[doc = "Runs all fibers of each root on one driver thread. A test clock uses the same driver."]
#[doc = "A started root drives its own cleanup even when both the runtime and result handle are dropped."]
#[derive(Clone)]
pub struct Runtime(clock::Clock);

impl Default for Runtime {
  fn default() -> Self {
    let Ok(clock) = clock::Clock::live();

    Self(clock)
  }
}

impl Runtime {
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "selecting a virtual clock is setup; Runtime::start reports startup failure"
    )
  )]
  pub fn with_test_clock(clock: TestClock) -> Self {
    Self(clock::Clock::Test(clock))
  }

  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the calling thread drives the root to its typed Exit, including cleanup"
    )
  )]
  pub fn run<A, E, R>(&self, effect: Effect<A, E, R>, services: R) -> Exit<A, E>
  where
    A: Send + 'static,
    E: Send + 'static,
    R: Send + Sync + 'static,
  {
    let Ok(context) = self.context(services);
    let clock = context.clock.clone();

    drive(scoped(effect, context), DriverWait::Timers(&clock))
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the root and its fibers share the scoped services and cancellation token"
    )
  )]
  fn context<E, R>(&self, services: R) -> Result<ContextOf<E, R>, Never> {
    let Ok(root_clock) = self.0.for_root();

    Ok(ContextOf {
      services: Arc::new(services),
      clock: root_clock,
      cancel: Arc::new(Cancel::default()),
      scope: Arc::new(Scope::default()),
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the runtime owns the scope and services while its returned handle can signal interruption from another thread"
    )
  )]
  pub fn start<A, E, R>(&self, effect: Effect<A, E, R>, services: R) -> io::Result<Running<A, E>>
  where
    A: Send + 'static,
    E: Send + 'static,
    R: Send + Sync + 'static,
  {
    let (send, reply) = deferred();
    let Ok(context) = self.context(services);
    let cancel = Arc::clone(&context.cancel);
    let driver = thread::Builder::new()
      .name(std::string::String::from("console-effect"))
      .spawn(move || {
        let clock = context.clock.clone();
        let exit = drive(scoped(effect, context), DriverWait::Timers(&clock));
        send.complete(exit);
      })?;
    let Ok(()) = console_program_lifetime::threads::let_go(driver);

    Ok(Running { reply, cancel })
  }
}

enum DriverWait<'a> {
  Reply,
  Timers(&'a clock::Clock),
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the executor returns the typed exit after cleanup"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "std::task::Waker requires an Arc for the standard Wake implementation"
  )
)]
fn drive<A, E>(work: impl Future<Output = Exit<A, E>>, waiting: DriverWait<'_>) -> Exit<A, E> {
  let pinned = core::pin::pin!(work);
  let waker = Waker::from(Arc::new(DriverWake(thread::current())));
  let ended = iterate(pinned, |mut task| {
    let mut cx = Context::from_waker(&waker);

    match task.as_mut().poll(&mut cx) {
      Poll::Ready(exit) => Ok(Step::Halt(exit)),
      Poll::Pending => {
        match waiting {
          DriverWait::Reply => thread::park(),
          DriverWait::Timers(clock) => {
            let Ok(()) = clock.park();
          }
        }

        Ok(Step::Again(task))
      }
    }
  });

  match ended {
    Ok(exit) => exit,
    Err(console_core_iteration::Endless) => Exit::Failure(Cause::Die(Defect::ClosedScope)),
  }
}

#[derive(Clone, Copy)]
enum Yield {
  Requested,
  Scheduled,
}

async fn yield_once() -> Result<(), Never> {
  let mut yielded = Yield::Requested;
  let Ok(wait) = poll_with(&mut yielded, |state, cx| match state {
    Yield::Requested => {
      *state = Yield::Scheduled;
      cx.waker().wake_by_ref();
      Poll::Pending
    }
    Yield::Scheduled => Poll::Ready(()),
  });
  wait.await;

  Ok(())
}
