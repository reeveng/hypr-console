//! Supervise scoped async connection attempts using the shared retry policy.

use console_core_time::Duration;

use console_core_iteration::{Step, iterate_async};
use console_core_never::Never;

use crate::state::{Next, Supervision};
use crate::{Classified, Exit, StopReason, Supervisor, WorkerEvent};

use console_core_effect_runtime::Effect;

impl Supervisor {
  #[doc = "Open and serve a resource in a fresh scope per attempt. A successful open reports readiness."]
  #[doc = "The current clock drives backoff. Interruption drains the attempt before reporting that it stopped."]
  pub fn boot<A, E, R>(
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
    Effect::with_scoped_input(
      (open, serve, observe),
      move |driver, (connect, run_service, report)| {
        Box::pin(async move {
          let Ok(clock) = driver.clock();
          let Ok(began) = clock.elapsed();
          let Ok(mut supervision) = Supervision::new(self, began);
          let timer = &clock;
          let initial = (&mut supervision, Duration::ZERO);
          let Ok((exit, reason)) = iterate_async(initial, |(policy, delay)| async move {
            match driver.run(Effect::sleep(delay)).await {
              Exit::Success(()) => {}
              Exit::Failure(cause) => {
                let Ok(reason) = StopReason::during_wait(&cause);
                return Ok::<_, Never>(Step::Halt((Exit::Failure(cause), reason)));
              }
            }

            let Ok(()) = policy.begin();
            let ready = &mut *policy;
            let ended = driver
              .run_scoped_then(connect.clone(), move |connection| {
                let Ok(now) = timer.elapsed();
                let Ok(()) = ready.ready(now, report);
                run_service(connection)
              })
              .await;
            let Ok(next) = policy.ended(&ended, || timer.elapsed(), report);

            Ok(match next {
              Next::Retry(gap) => Step::Again((policy, gap)),
              Next::Stop(reason) => Step::Halt((ended, reason)),
            })
          })
          .await;

          let Ok(()) = supervision.stopped(&exit, reason, report);
          exit
        })
      },
    )
  }
}
