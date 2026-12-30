use std::collections::{BTreeMap, btree_map::Entry};
use std::io;
use std::sync::mpsc::SyncSender;

use console_concurrency::{HostWorkers, Worker, WorkerState, Workers};
use console_core_never::Never;
use console_program_contract::{Answer, ExitStatus, Fork, Task};
use console_program_lifetime::{Insistence, Interruption};
use console_program_runtime::Effect;
use console_program_runtime::commands::{self, Streams};
use console_program_runtime::{Invocation, ReplyStatus};

use super::Arrived;
use super::commands::{Linux, finished};
use console_operating_system_process_supervision_local::{Forked, LocalSignals, ProcessHandle};

#[derive(Default)]
pub(super) struct Tasks {
  live: BTreeMap<Task, Running>,
  retirement: Retirement,
}

#[derive(Default)]
enum Retirement {
  #[default]
  Idle,
  AwaitingExit(Worker),
}

impl Retirement {
  fn join(&mut self) -> Result<(), Never> {
    match std::mem::take(self) {
      Self::Idle => Ok(()),
      Self::AwaitingExit(worker) => joined(worker),
    }
  }

  fn progress(&mut self) -> Result<WorkerState, Never> {
    let worker = match self {
      Self::Idle => return Ok(WorkerState::Finished),
      Self::AwaitingExit(worker) => worker,
    };
    let Ok(state) = worker.state();

    match state {
      WorkerState::Pending => {}
      WorkerState::Finished => {
        let Ok(()) = self.join();
      }
    }

    Ok(state)
  }
}

struct Running {
  invocation: Invocation,
  cancellation: ProcessHandle,
  interruption: Interruption,
  worker: Worker,
}

impl Tasks {
  pub(super) fn start<E: Send + 'static>(
    &mut self,
    called: &str,
    platform: &mut Linux,
    fork: &Fork,
    invocation: Invocation,
    replies: &SyncSender<Arrived<E>>,
  ) -> Result<(), Answer> {
    let slot = match self.live.entry(fork.job) {
      Entry::Vacant(slot) => slot,
      Entry::Occupied(_) => {
        let fault = io::Error::other(format!("job {:?} is already running", fork.job));
        let Ok(answer) = refused(called, fork, &fault);

        return Err(answer);
      }
    };
    let running = match start(platform, fork, invocation, replies) {
      Ok(running) => running,
      Err(fault) => {
        let Ok(answer) = refused(called, fork, &fault);

        return Err(answer);
      }
    };
    slot.insert(running);

    Ok(())
  }

  pub(super) fn interrupt(&mut self, job: &Task) -> Result<(), Never> {
    match self.live.get_mut(job) {
      Some(running) => {
        let Ok((insistence, interruption)) = running.interruption.again();
        let Ok(_reached) = LocalSignals::run(running.cancellation.interrupt(insistence));

        running.interruption = interruption;
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  pub(super) fn landed(
    &mut self,
    invocation: Invocation,
    answer: Answer,
  ) -> Result<Answer, Never> {
    let running = match self.live.entry(invocation.job) {
      Entry::Occupied(entry) => {
        let Ok(status) = entry.get().invocation.matches_reply(invocation, answer.job);

        match status {
          ReplyStatus::Accepted => {}
          ReplyStatus::Stale => return Ok(answer),
        }

        entry.remove()
      }
      Entry::Vacant(_) => return Ok(answer),
    };

    let Ok(()) = self.retirement.join();
    self.retirement = Retirement::AwaitingExit(running.worker);
    let Ok(status) = match running.interruption {
      Interruption::None => Ok(answer.status),
      Interruption::Requested | Interruption::Insisting => answer.status.after_interrupting(),
    };

    Ok(Answer { status, ..answer })
  }

  #[doc = "A worker sends its answer just before returning. Reserve one handle until it exits."]
  pub(super) fn progress(&mut self) -> Result<WorkerState, Never> {
    self.retirement.progress()
  }

  pub(super) fn finish(&mut self) -> Result<(), Never> {
    let running = std::mem::take(&mut self.live);

    for job in running.values() {
      let Ok(_reached) = LocalSignals::run(job.cancellation.interrupt(Insistence::Insist));
    }

    for job in running.into_values() {
      let Ok(()) = joined(job.worker);
    }

    self.retirement.join()
  }
}

fn refused(called: &str, fork: &Fork, fault: &io::Error) -> Result<Answer, Never> {
  let Ok(name) = fork.command.program.name();
  let detail = format!("{name} did not start: {fault}");

  console_core_logging::warn!("{called}: {detail}");

  Ok(Answer {
    job: Some(fork.job),
    command: fork.command.clone(),
    output: String::new(),
    error_output: detail,
    status: ExitStatus::Failure(None),
  })
}

fn joined(worker: Worker) -> Result<(), Never> {
  match console_concurrency::Workers::join(&HostWorkers::default(), worker) {
    Ok(()) => {}
    Err(_panicked) => console_core_logging::error!("the process worker stopped unexpectedly"),
  }

  Ok(())
}

fn start<E: Send + 'static>(
  platform: &mut Linux,
  fork: &Fork,
  identity: Invocation,
  replies: &SyncSender<Arrived<E>>,
) -> io::Result<Running> {
  let invocation = commands::resolve(&fork.command).run(platform)?;
  let child = super::commands::fork(&invocation, Streams::COLLECT).run(platform)?;
  let cancellation = child.cancellation()?;
  let worker = HostWorkers::run(collect(child, fork.clone(), identity, replies.clone()))?;

  Ok(Running {
    invocation: identity,
    cancellation,
    interruption: Interruption::None,
    worker,
  })
}

#[must_use = "this effect does nothing until it is run"]
fn collect<E: Send + 'static, Dependency: Workers>(
  child: Forked,
  fork: Fork,
  identity: Invocation,
  replies: SyncSender<Arrived<E>>,
) -> impl Effect<Worker, Dependency::StartError, Dependency> {
  move |workers: &mut Dependency| {
    workers.start("program process output".to_string(), move || {
      let Ok(()) = report(child, fork, identity, replies);
    })
  }
}

fn report<E>(
  child: Forked,
  fork: Fork,
  identity: Invocation,
  replies: SyncSender<Arrived<E>>,
) -> Result<(), Never> {
  let answer = match finished(child, None) {
    Ok(completion) => Answer {
      job: Some(fork.job),
      command: fork.command,
      output: completion.output,
      error_output: completion.error_output,
      status: completion.status,
    },
    Err(fault) => Answer {
      job: Some(fork.job),
      command: fork.command,
      output: String::new(),
      error_output: fault.to_string(),
      status: ExitStatus::Failure(None),
    },
  };

  match replies.send(Arrived::Reply(identity, answer)) {
    Ok(()) => {}
    Err(_stopped) => {
      console_core_logging::trace!("the program stopped before its job reply arrived")
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use console_core_time::Duration;
  use std::sync::mpsc::sync_channel;

  use console_core_external_programs::Program;
  use console_core_state_machine::{EffectCollector, MultiEffectMachine};
  use console_program_contract::{
    Command, Effect, Event, Exit, JobId, JobOwner, Subscription, Timer,
  };
  use console_program_runtime::{ExecutionError, Limit, Platform, Subscribed, Wake, execute};

  use super::super::{Arrived, Clock, Inbox, Linux, Pure, Timing, commands, subscription};
  use super::*;

  #[test]
  fn an_inbox_probe_leaves_an_unfinished_sender_owned_until_shutdown() {
    let Ok(id) = console_concurrency::WorkerId::from_bits(1);
    let (sent, received) = sync_channel(1);
    let Ok(worker) = Worker::new(id, move || {
      sent.try_send(()).map_err(|_| console_concurrency::Failed)
    });
    let mut jobs = Tasks {
      retirement: Retirement::AwaitingExit(worker),
      ..Tasks::default()
    };
    assert_eq!(jobs.progress(), Ok(WorkerState::Pending));
    assert_eq!(
      received.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Empty)
    );
    assert_eq!(jobs.finish(), Ok(()));
    assert_eq!(received.try_recv(), Ok(()));
    assert_eq!(jobs.progress(), Ok(WorkerState::Finished));
  }

  #[derive(Clone, Copy)]
  enum End {
    Stop,
    Error,
  }

  const INVALID: Timer = Timer {
    name: "invalid",
    interval: Duration::ZERO,
  };

  struct Shutdown;

  #[doc = "Owner = The shutdown test runtime owns both child jobs and their reply channel."]
  #[doc = "Lifetime = 1 test run ending by stop or timer rejection"]
  #[doc = "Cost = 2 forks and one terminal instruction"]
  #[doc = "Failure = The invalid timer forces the runtime error path."]
  #[doc = "Recovery = The runtime closes the inbox and joins both jobs on exit."]
  #[doc = "Late events = No event after initialization can request new work."]
  #[doc = "Authorize Initialize by shutdown test -> Fork, Stop, Subscribe"]
  #[doc = "Authorize Opened by runtime -> none"]
  #[doc = "Authorize Modified by runtime -> none"]
  #[doc = "Authorize Tick by runtime -> none"]
  #[doc = "Authorize Written by runtime -> none"]
  #[doc = "Authorize Chosen by runtime -> none"]
  #[doc = "Authorize Stopping by runtime -> none"]
  #[doc = "Authorize Replied by runtime -> none"]
  #[doc = "Authorize Custom by runtime -> none"]
  #[doc = "Forbid Custom, Interrupt, Notify, Print, Prompt, Run, Spawn, Stream, Unsubscribe, Write"]
  impl MultiEffectMachine for Shutdown {
    type Input = End;
    type State = ();
    type Request = Event<Never>;
    type Effect = Effect<Never>;

    #[cfg_attr(
      dylint_lib = "explicit043_no_unmatched_listen",
      expect(
        explicit043_no_unmatched_listen,
        reason = "the zero interval is rejected before subscription and exercises error cleanup"
      )
    )]
    fn initialize(
      end: &End,
      _previous: Option<()>,
      effects: &mut impl EffectCollector<Self::Effect>,
    ) -> Result<(), Never> {
      let Ok(sleeping) = Command::external(Program::Sleep, &["600"]);
      let Ok(finished) = Command::external(Program::True, &[]);

      for (id, command) in [(JobId(1), sleeping), (JobId(2), finished)] {
        let Ok(()) = effects.offer(Effect::Fork(Fork {
          job: Task {
            owner: JobOwner("shutdown test"),
            id,
          },
          command,
        }));
      }

      effects.offer(match end {
        End::Stop => Effect::Stop(Exit::Success),
        End::Error => Effect::Subscribe(Subscription::Timer(INVALID)),
      })
    }

    fn handle(
      (): (),
      _event: Event<Never>,
      _effects: &mut impl EffectCollector<Self::Effect>,
    ) -> Result<(), Never> {
      Ok(())
    }
  }

  #[test]
  fn shutdown_reaps_running_jobs_and_workers_on_both_exit_paths()
  -> Result<(), Box<dyn std::error::Error>> {
    for end in [End::Stop, End::Error] {
      let (forking, arrived) = sync_channel(1);

      forking.send(Arrived::Ended(Exit::Success))?;

      let Ok(subscriber) = subscription::LocalSubscriptions::run(subscription::connect(&[]));
      let Ok((subscriptions, _pool)) = subscriber.split();
      let mut interpreter = Pure;
      let Ok(commands) = commands::Linux::new(Timing::Inherited);
      let Ok(clock) = Clock::started();
      let mut platform = Linux {
        called: "shutdown test",
        interpreter: &mut interpreter,
        subscriptions,
        inbox: Inbox::Open {
          receiver: arrived,
          sender: forking,
          listening: Subscribed::No,
        },
        jobs: Tasks::default(),
        commands,
        clock,
      };

      match end {
        End::Stop => {
          let ended = console_program_runtime::Effect::run(
            execute::<Shutdown, _>(&end, Limit::Unbounded),
            &mut platform,
          )?;

          assert_eq!(ended.exit, Exit::Success);
        }
        End::Error => assert_eq!(
          console_program_runtime::Effect::run(
            execute::<Shutdown, _>(&end, Limit::Unbounded),
            &mut platform
          ),
          Err(ExecutionError::InvalidTimer(INVALID))
        ),
      }

      assert!(matches!(platform.inbox, Inbox::Closed));
      let Ok(()) = platform.start();
      assert!(matches!(platform.listening(), Ok(Subscribed::No)));
      assert!(matches!(platform.receive(None), Ok(Wake::Disconnected)));
      assert!(platform.jobs.live.is_empty());
      assert!(matches!(platform.jobs.retirement, Retirement::Idle));
    }

    Ok(())
  }
}
