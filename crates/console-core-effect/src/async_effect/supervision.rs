//! Supervise scoped async connection attempts using the shared retry policy.

use core::time::Duration;
use std::sync::Arc;

use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;

use crate::supervisor::state::{Next, Supervision};
use crate::{Cause, Classified, Exit, StopReason, Supervisor, WorkerEvent};

use super::{ContextOf, Effect};

impl Supervisor {
  #[doc = "Open and serve a resource in a fresh scope per attempt. A successful open reports readiness."]
  #[doc = "The current clock drives backoff. Interruption drains the attempt before reporting that it stopped."]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the recipe returns the supervised worker exit after its cleanup"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the attempt callback marks readiness on the same run state that the supervisor advances after cleanup"
    )
  )]
  pub fn supervise<A, E, R>(
    self,
    open: Effect<A, E, R>,
    serve: impl Fn(A) -> Effect<(), E, R> + Send + Sync + 'static,
    observe: impl Fn(WorkerEvent<'_, E>) -> Result<(), Never> + Send + Sync + 'static,
  ) -> Effect<(), E, R>
  where
    A: Send + 'static,
    E: Classified + Send + 'static,
    R: Send + Sync + 'static,
  {
    let service = Arc::new(serve);
    let observer = Arc::new(observe);
    Effect::recipe(move |context: ContextOf<E, R>| {
      let connect = open.clone();
      let run_service = Arc::clone(&service);
      let report = Arc::clone(&observer);
      async move {
        let Ok(began) = context.clock.elapsed();
        let Ok(supervision) = Supervision::new(self, began);
        let state = Arc::new(Mutex::new(supervision));
        let ready = Arc::clone(&state);
        let time = context.clock.clone();
        let recovery = Arc::clone(&report);
        let attempt = connect
          .and_then(move |connection| {
            let Ok(now) = time.elapsed();
            let Ok(()) = ready.lock().ready(now, recovery.as_ref());
            run_service(connection)
          })
          .scoped();

        let mut delay = Duration::ZERO;
        #[cfg_attr(
          dylint_lib = "explicit054_no_loop",
          expect(
            explicit054_no_loop,
            reason = "the schedule and restart budget terminate attempts, and an interrupted sleep terminates promptly"
          )
        )]
        let (exit, reason) = loop {
          match Effect::sleep(delay).run(context.clone()).await {
            Exit::Success(()) => {}
            Exit::Failure(cause @ Cause::Interrupt) => {
              break (Exit::Failure(cause), StopReason::Interrupted);
            }
            Exit::Failure(cause @ (Cause::Fail(_) | Cause::Die(_) | Cause::Sequential(_, _))) => {
              break (Exit::Failure(cause), StopReason::Fatal);
            }
          }

          let Ok(()) = state.lock().begin();
          let ended = attempt.run(context.clone()).await;
          let Ok(next) = state.lock().ended(
            &ended,
            || {
              let Ok(now) = context.clock.elapsed();

              now
            },
            report.as_ref(),
          );

          match next {
            Next::Retry(gap) => {
              delay = gap;
              let Ok(()) = super::yield_once().await;
            }
            Next::Stop(reason) => break (ended, reason),
          }
        };

        let Ok(()) = state.lock().stopped(&exit, reason, report.as_ref());
        exit
      }
    })
  }
}
