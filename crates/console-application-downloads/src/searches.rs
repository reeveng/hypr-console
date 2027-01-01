//! The subprocesses and accepted results owned by one open Downloads card.

use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};

use console_core_concurrency_actors::Actor;
use console_operating_system_workers::{Failed, HostWorkers, Worker};
use console_core_effect::portable::Effect;
use console_core_effect::{Step, iterate_effect};
use console_core_iteration::Endless;
use console_core_never::Never;
use console_core_state_machine::{SingleEffectMachine, SingleTransition};
use console_operating_system::program_lifetime::{Forked, ProcessIdentity};
use console_operating_system::program_runtime::commands::{self, Linux, Timing};
use console_program_contract::{Command, ExitStatus};
use console_program_lifetime::Insistence;
use console_program_runtime::commands::{Completion, Streams};

use crate::looking::{self, Looked};
use crate::standing::{
  Downloads, DownloadsEffect, DownloadsEvent, FIND, Search, SearchFailure, SearchId,
};
use crate::store::{self, Kind, Scratch};

#[doc = "Uses no services."]
mod lifecycle;

use lifecycle::{Destination, Key, Lifecycle, State};

#[derive(Clone)]
pub(crate) struct Searches(SyncSender<Request>);

pub(crate) struct SearchOwner(Supervisor);

#[derive(Default)]
enum Supervisor {
  Running {
    sending: SyncSender<Request>,
    worker: Worker,
  },
  #[default]
  Stopped,
}

struct Start {
  panel: Actor<Downloads>,
  tab: u32,
  kind: Kind,
  query: Search,
}

enum Request {
  Start(Start),
  Cancel { tab: u32, id: SearchId },
  Ready,
  Close,
}

#[derive(Default)]
struct Workers {
  jobs: Vec<Task>,
}

struct Task {
  key: Key,
  identity: ProcessIdentity,
  worker: Worker,
  received: Receiver<Result<Looked, SearchFailure>>,
}

impl Task {
  fn cancel(&self) -> Result<(), Never> {
    let Ok(_reached) = console_operating_system::program_lifetime::LocalSignals::run(
      self.identity.interrupt(Insistence::Insist),
    );

    Ok(())
  }
}

impl Searches {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn open<Dependency: console_operating_system_workers::Workers<StartError = std::io::Error>>()
  -> impl console_operating_system_workers::Effect<(Self, SearchOwner), std::io::Error, Dependency> {
    |executor: &mut Dependency| {
      let (sending, requests) = sync_channel(16);
      let wake = sending.clone();
      let worker = executor.start("downloads search supervisor".to_owned(), move || {
        let Ok(()) = boot(requests, &wake);
      })?;

      Ok((
        Searches(sending.clone()),
        SearchOwner(Supervisor::Running { sending, worker }),
      ))
    }
  }

  pub(crate) fn start(
    &self,
    panel: &Actor<Downloads>,
    tab: u32,
    kind: Kind,
    query: Search,
  ) -> Result<(), Never> {
    let Ok(()) = requested(
      &self.0,
      Request::Start(Start {
        panel: panel.clone(),
        tab,
        kind,
        query,
      }),
    );

    console_panel_user_interface::frames::tell(console_panel_user_interface::frames::Notice::Rows)
  }

  pub(crate) fn cancel(&self, tab: u32, id: SearchId) -> Result<(), Never> {
    requested(&self.0, Request::Cancel { tab, id })
  }
}

impl SearchOwner {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn close<Executor: console_operating_system_workers::Workers>(
    mut self,
  ) -> impl console_operating_system_workers::Effect<(), Never, Executor> {
    move |workers: &mut Executor| self.stop_worker(workers)
  }

  fn stop_worker(&mut self, workers: &impl console_operating_system_workers::Workers) -> Result<(), Never> {
    match std::mem::take(&mut self.0) {
      Supervisor::Running { sending, worker } => {
        let Ok(()) = requested(&sending, Request::Close);

        joined(worker, workers)
      }
      Supervisor::Stopped => Ok(()),
    }
  }
}

impl Drop for SearchOwner {
  fn drop(&mut self) {
    let Ok(()) = console_core_state_machine::portable::run_on_drop(
      |owner: &mut Self| owner.stop_worker(&HostWorkers::default()),
      self,
      "fallback shutdown must stop and join the search supervisor if the card did not close explicitly",
    );
  }
}

fn requested(sending: &SyncSender<Request>, request: Request) -> Result<(), Never> {
  match sending.send(request) {
    Ok(()) => {}
    Err(_closed) => console_core_logging::debug!("downloads: the search manager has stopped"),
  }

  Ok(())
}

fn boot(requests: Receiver<Request>, wake: &SyncSender<Request>) -> Result<(), Never> {
  let Ok(initial) = Lifecycle::initialize(&(), None);

  supervise(initial.state, &requests, wake).run(&mut Workers::default())
}

#[doc = "The open card owns the mailbox and all jobs until Close. Receiving one"]
#[doc = "command also polls each worker once so a coalesced wake cannot lose a reply."]
#[must_use = "run the supervisor to service the open card"]
fn supervise(
  initial: State,
  requests: &Receiver<Request>,
  wake: &SyncSender<Request>,
) -> impl Effect<(), Never, Workers> {
  move |workers: &mut Workers| {
    let turns = iterate_effect(initial, |state| receive(state, requests, wake));

    match turns.run(workers) {
      Ok(state) => {
        let Ok(_closed) = drive(state, lifecycle::Request::Close, wake).run(workers);
        Ok(())
      }
      Err(Endless) => {
        console_core_logging::error!("downloads: the search driver ended before shutdown");
        workers.close()
      }
    }
  }
}

#[must_use = "run the turn to receive a request and poll workers"]
fn receive(
  state: State,
  requests: &Receiver<Request>,
  wake: &SyncSender<Request>,
) -> impl Effect<Step<State, State>, Endless, Workers> {
  move |workers: &mut Workers| {
    let input = match requests.recv() {
      Ok(Request::Start(Start {
        panel,
        tab,
        kind,
        query,
      })) => Some(lifecycle::Request::Start {
        key: Key { tab, id: query.id },
        destination: Destination { panel, kind },
        word: query.word,
      }),
      Ok(Request::Cancel { tab, id }) => Some(lifecycle::Request::Cancel(Key { tab, id })),
      Ok(Request::Ready) => None,
      Ok(Request::Close) | Err(std::sync::mpsc::RecvError) => return Ok(Step::Halt(state)),
    };

    let Ok(next) = workers.update(state, input, wake);
    let Ok(step) = continue_searches(next);
    Ok(step)
  }
}

fn continue_searches(state: State) -> Result<Step<State, State>, Never> {
  Ok(match state {
    State::Open(_) => Step::Again(state),
    State::Closed => Step::Halt(state),
  })
}

#[doc = "Only a failed launch can issue an immediate reply. Its Finished turn"]
#[doc = "can publish once. A longer chain violates the lifecycle contract."]
#[must_use = "run the transition to apply worker effects"]
fn drive(
  current: State,
  input: lifecycle::Request,
  wake: &SyncSender<Request>,
) -> impl Effect<State, Never, Workers> {
  move |workers: &mut Workers| {
    let mut turn = (current, input);

    for _ in 0..2 {
      let Ok(step) = workers.advance(turn, wake);

      match step {
        Step::Again(next) => turn = next,
        Step::Halt(finished) => return Ok(finished),
      }
    }

    console_core_logging::error!("downloads: too many immediate search replies");
    let Ok(()) = workers.close();
    Ok(State::Closed)
  }
}

impl Workers {
  fn advance(
    &mut self,
    (state, request): (State, lifecycle::Request),
    wake: &SyncSender<Request>,
  ) -> Result<Step<(State, lifecycle::Request), State>, Never> {
    let Ok(permission) = lifecycle::Permission::for_request(&state, &request);
    let Ok(proposed) = Lifecycle::handle(state, request);
    let (updated, work) = match proposed.authorize(|next, effect| permission.check(next, effect))
    {
      Ok(SingleTransition {
        state: next,
        effect: Some(pending),
      }) => (next, pending),
      Ok(SingleTransition {
        state: next,
        effect: None,
      }) => return Ok(Step::Halt(next)),
      Err(lifecycle::Denied) => {
        console_core_logging::error!("downloads: invalid search transition for {permission:?}");
        let Ok(()) = self.close();
        return Ok(Step::Halt(State::Closed));
      }
    };

    let Ok(reply) = self.perform(work, wake);
    Ok(match reply {
      Some(report) => Step::Again((updated, report)),
      None => Step::Halt(updated),
    })
  }

  fn update(
    &mut self,
    state: State,
    input: Option<lifecycle::Request>,
    wake: &SyncSender<Request>,
  ) -> Result<State, Never> {
    let mut current = match input {
      Some(command) => {
        let Ok(next) = drive(state, command, wake).run(self);
        next
      }
      None => state,
    };
    let Ok(finished) = self.finished();

    for report in finished {
      let Ok(next) = drive(current, report, wake).run(self);
      current = next;
    }

    Ok(current)
  }

  fn perform(
    &mut self,
    effect: lifecycle::Effect,
    wake: &SyncSender<Request>,
  ) -> Result<Option<lifecycle::Request>, Never> {
    Ok(match effect {
      lifecycle::Effect::Launch { key, kind, word } => {
        let launched = self.start(key, kind, word, wake);
        return launch_result(key, launched);
      }
      lifecycle::Effect::Interrupt(key) => {
        let Ok(()) = self.cancel(key);

        None
      }
      lifecycle::Effect::Publish {
        key,
        destination,
        result,
      } => {
        let Ok(()) = publish(
          &destination.panel,
          key.tab,
          destination.kind,
          key.id,
          result,
        );

        None
      }
      lifecycle::Effect::ReapAll => {
        let Ok(()) = self.close();

        None
      }
    })
  }

  fn start(
    &mut self,
    key: Key,
    kind: Kind,
    word: String,
    wake: &SyncSender<Request>,
  ) -> std::io::Result<()> {
    let (child, scratch) = start_finder(kind, &word)?;
    let Ok(identity) = child.identity();
    let (completed, received) = sync_channel(1);
    let wake_2 = wake.clone();
    let worker = HostWorkers::run(move |executor: &mut HostWorkers| {
      console_operating_system_workers::Workers::start(executor, "downloads finder".to_owned(), move || {
        let completion = commands::finished(child, None);
        let result = reviewed(completion, &word);
        let Ok(()) = console_operating_system_atomic_writes::LocalFiles::run(scratch.cleanup());

        match completed.send(result) {
          Ok(()) => {
            let Ok(()) = ready(&wake_2);
          }
          Err(_closed) => {
            console_core_logging::trace!("downloads: closed before the search finished")
          }
        }
      })
    })?;

    self.jobs.push(Task {
      key,
      identity,
      worker,
      received,
    });

    Ok(())
  }

  fn cancel(&self, key: Key) -> Result<(), Never> {
    match self.jobs.iter().find(|job| job.key == key) {
      Some(job) => job.cancel(),
      None => Ok(()),
    }
  }

  fn finished(&mut self) -> Result<Vec<lifecycle::Request>, Never> {
    let mut reports = Vec::new();

    for job in std::mem::take(&mut self.jobs) {
      let result = match job.received.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => {
          self.jobs.push(job);

          continue;
        }
        Err(TryRecvError::Disconnected) => Err(SearchFailure::Process(
          "the search worker stopped without an answer".to_string(),
        )),
      };
      let Ok(()) = joined(job.worker, &HostWorkers::default());
      reports.push(lifecycle::Request::Finished {
        key: job.key,
        result,
      });
    }

    Ok(reports)
  }

  fn close(&mut self) -> Result<(), Never> {
    for job in &self.jobs {
      let Ok(()) = job.cancel();
    }

    for job in std::mem::take(&mut self.jobs) {
      let Ok(()) = joined(job.worker, &HostWorkers::default());
    }

    Ok(())
  }
}

fn ready(wake: &SyncSender<Request>) -> Result<(), Never> {
  match wake.try_send(Request::Ready) {
    Ok(()) | Err(TrySendError::Full(_)) => return Ok(()),
    Err(TrySendError::Disconnected(_)) => {
      console_core_logging::trace!("downloads: the search manager has already stopped");
    }
  }

  Ok(())
}

fn joined(worker: Worker, workers: &impl console_operating_system_workers::Workers) -> Result<(), Never> {
  match workers.join(worker) {
    Ok(()) => {}
    Err(Failed) => {
      console_core_logging::error!("downloads: a search worker stopped unexpectedly")
    }
  }

  Ok(())
}

fn start_finder(kind: Kind, word: &str) -> std::io::Result<(Forked, Scratch)> {
  let scratch = Scratch::make("download-search")?;
  let Ok(folder) = scratch.path();
  let at = folder
    .to_str()
    .ok_or_else(|| std::io::Error::other("the search scratch path is not UTF-8"))?;
  let Ok(flag) = kind.flag();
  let Ok(command) = Command::internal(FIND, &[flag, store::REPORT.spelling, at, "--", word]);
  let Ok(mut platform) = Linux::new(Timing::Background);
  let resolve = console_program_runtime::commands::resolve(&command);
  let invocation = console_program_runtime::Effect::run(resolve, &mut platform)?;
  let fork = commands::fork(&invocation, Streams::COLLECT);
  let child = console_program_runtime::Effect::run(fork, &mut platform)?;

  Ok((child, scratch))
}

fn reviewed(
  completion: std::io::Result<Completion>,
  word: &str,
) -> Result<Looked, SearchFailure> {
  let completed = completion.map_err(|fault| SearchFailure::Process(fault.to_string()))?;

  match completed.status {
    ExitStatus::Success => {
      let Ok(looked) = looking::parse(&completed.output);

      match looked.asked.as_str().cmp(word) {
        core::cmp::Ordering::Equal => Ok(looked),
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
          Err(SearchFailure::InvalidReply)
        }
      }
    }
    ExitStatus::Failure(_) | ExitStatus::Interrupt => {
      let detail = completed.error_output.trim();

      reviewed_with_detail(detail)
    }
  }
}

fn reviewed_with_detail(detail: &str) -> Result<Looked, SearchFailure> {
  match detail.len() {
    0 => Err(SearchFailure::Process("the finder stopped".to_string())),
    1.. => Err(SearchFailure::Process(detail.to_string())),
  }
}

fn launch_result(
  key: Key,
  launched: std::io::Result<()>,
) -> Result<Option<lifecycle::Request>, Never> {
  Ok(match launched {
    Ok(()) => None,
    Err(fault) => Some(lifecycle::Request::Finished {
      key,
      result: Err(SearchFailure::Process(fault.to_string())),
    }),
  })
}

fn publish(
  panel: &Actor<Downloads>,
  tab: u32,
  kind: Kind,
  id: SearchId,
  result: Result<Looked, SearchFailure>,
) -> Result<(), Never> {
  let effects = match panel.send(DownloadsEvent::Landed { tab, id, result }) {
    Ok(effects) => effects,
    Err(_closed) => {
      console_core_logging::debug!("downloads: the card closed before its search was accepted");

      return Ok(());
    }
  };

  publish_with_effects(kind, effects)
}

fn publish_with_effects(kind: Kind, effects: Vec<DownloadsEffect>) -> Result<(), Never> {
  for effect in effects {
    match effect {
      DownloadsEffect::Retain(looked) => {
        let Ok(()) = keep_result(kind, &looked);
      }
      DownloadsEffect::Refresh => {
        let Ok(()) = console_panel_user_interface::frames::tell(
          console_panel_user_interface::frames::Notice::Rows,
        );
      }

      DownloadsEffect::Background(_)
      | DownloadsEffect::Replace(_)
      | DownloadsEffect::Notify(_)
      | DownloadsEffect::ForgetTyping
      | DownloadsEffect::Search { .. }
      | DownloadsEffect::Cancel { .. } => {}
    }
  }

  Ok(())
}

fn keep_result(kind: Kind, looked: &Looked) -> Result<(), Never> {
  let Ok(cache) = store::cache();

  match cache {
    Some(at) => match store::keep(&at, kind, looked) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("downloads: keeping the last search: {fault}"),
    },
    None => {}
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_device_external_programs::{ExternalCommand as _, Program};
  use console_core_time::Duration;
  use console_operating_system::program_lifetime::forked;

  #[test]
  fn supervision_is_deferred_and_close_leaves_later_requests_untouched() {
    let (send, requests) = sync_channel(4);
    let (wake, _unused) = sync_channel(1);
    let Ok(first) = Lifecycle::initialize(&(), None);
    let Ok(()) = requested(&send, Request::Ready);
    let Ok(()) = requested(&send, Request::Ready);
    let Ok(()) = requested(&send, Request::Close);
    let Ok(()) = requested(
      &send,
      Request::Cancel {
        tab: 1,
        id: SearchId(4),
      },
    );
    drop(send);
    drop(supervise(first.state, &requests, &wake));
    assert!(matches!(requests.try_recv(), Ok(Request::Ready)));

    let Ok(next) = Lifecycle::initialize(&(), None);
    let Ok(()) = supervise(next.state, &requests, &wake).run(&mut Workers::default());
    assert!(matches!(
      requests.try_recv(),
      Ok(Request::Cancel {
        tab: 1,
        id: SearchId(4)
      })
    ));
  }

  #[test]
  fn a_lost_mailbox_reaps_the_running_job() -> Result<(), Box<dyn std::error::Error>> {
    let (send, requests) = sync_channel(1);
    drop(send);
    let (wake, _unused) = sync_channel(1);
    let key = Key {
      tab: 2,
      id: SearchId(1),
    };
    let (job, stopped) = waiting(key)?;
    let mut workers = Workers { jobs: vec![job] };
    let Ok(initial) = Lifecycle::initialize(&(), None);
    let Ok(()) = supervise(initial.state, &requests, &wake).run(&mut workers);

    assert!(workers.jobs.is_empty());
    let status = stopped.try_recv()?;
    assert_eq!(status, ExitStatus::Failure(None));
    Ok(())
  }

  fn waiting(key: Key) -> std::io::Result<(Task, Receiver<ExitStatus>)> {
    let Ok(mut command) = Program::Sleep.command();
    command.arg("5");
    let child = console_operating_system::Effect::run(forked(), &mut command)?;
    waiting_with_child(key, child)
  }

  fn waiting_with_child(
    key: Key,
    child: Forked,
  ) -> std::io::Result<(Task, Receiver<ExitStatus>)> {
    let Ok(identity) = child.identity();
    let (send, receive) = sync_channel(1);
    let (_unused, received) = sync_channel(1);
    let worker = console_operating_system_workers::Workers::start(
      &HostWorkers::default(),
      "downloads cancellation fixture".to_owned(),
      move || match commands::finished(child, None) {
        Ok(done) => match send.send(done.status) {
          Ok(()) => {}
          Err(_ended) => eprintln!("the fixture ended before its job reported"),
        },
        Err(fault) => eprintln!("the cancellation fixture failed: {fault}"),
      },
    )?;

    Ok((
      Task {
        key,
        identity,
        worker,
        received,
      },
      receive,
    ))
  }

  #[test]
  fn cancellation_is_exact_and_closing_reaps_the_other_searches()
  -> Result<(), Box<dyn std::error::Error>> {
    let booted = console_operating_system_workers::HostWorkers::run(console_core_concurrency_actors::boot::<Downloads, _>(()))?;
    check_search_cancellation(&booted)
  }

  #[cfg(test)]
  fn check_search_cancellation(
    booted: &console_core_concurrency_actors::Booted<Downloads>,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let first_key = Key {
      tab: 0,
      id: SearchId(1),
    };
    let fresh_key = Key {
      tab: 0,
      id: SearchId(2),
    };
    let other_key = Key {
      tab: 1,
      id: SearchId(1),
    };
    let (first, heard_first) = waiting(first_key)?;
    let (fresh, heard_fresh) = waiting(fresh_key)?;
    let (other, heard_other) = waiting(other_key)?;
    let mut workers = Workers {
      jobs: vec![first, fresh, other],
    };
    let Ok(initial) = Lifecycle::initialize(&(), None);
    let mut state = initial.state;
    let (wake, _requests) = sync_channel(1);

    for key in [first_key, fresh_key, other_key] {
      let Ok(launched) = Lifecycle::handle(
        state,
        lifecycle::Request::Start {
          key,
          destination: Destination {
            panel: booted.actor.clone(),
            kind: Kind::Sound,
          },
          word: "fixture".to_string(),
        },
      );
      assert!(matches!(
        launched.effect,
        Some(lifecycle::Effect::Launch { .. })
      ));
      state = launched.state;
    }

    let Ok(cancelling) =
      drive(state, lifecycle::Request::Cancel(first_key), &wake).run(&mut workers);
    let cancelled = heard_first.recv_timeout(Duration::from_secs(2))?;

    assert_eq!(cancelled, ExitStatus::Failure(None));
    assert!(matches!(heard_fresh.try_recv(), Err(TryRecvError::Empty)));
    assert!(matches!(heard_other.try_recv(), Err(TryRecvError::Empty)));

    let Ok(closed) = drive(cancelling, lifecycle::Request::Close, &wake).run(&mut workers);
    assert!(matches!(closed, State::Closed));
    assert!(workers.jobs.is_empty());
    check_heard_other(&heard_fresh, &heard_other)
  }

  #[cfg(test)]
  fn check_heard_other(
    heard_fresh: &Receiver<ExitStatus>,
    heard_other: &Receiver<ExitStatus>,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let followed = heard_fresh.try_recv()?;
    let independent = heard_other.try_recv()?;

    assert_eq!(followed, ExitStatus::Failure(None));
    assert_eq!(independent, ExitStatus::Failure(None));

    Ok(())
  }

  fn launch_request(panel: Actor<Downloads>, key: Key) -> Result<lifecycle::Request, Never> {
    Ok(lifecycle::Request::Start {
      key,
      destination: Destination {
        panel,
        kind: Kind::Sound,
      },
      word: "query".to_string(),
    })
  }

  #[test]
  fn a_launch_requires_the_requested_identity_and_a_running_job()
  -> Result<(), Box<dyn std::error::Error>> {
    let booted = console_operating_system_workers::HostWorkers::run(console_core_concurrency_actors::boot::<Downloads, _>(()))?;
    let key = Key {
      tab: 0,
      id: SearchId(2),
    };
    let Ok(initial) = Lifecycle::initialize(&(), None);
    let Ok(request) = launch_request(booted.actor, key);
    let Ok(launch) = lifecycle::Permission::for_request(&initial.state, &request);
    let Ok(launched) = Lifecycle::handle(initial.state, request);
    let outdated = lifecycle::Permission::Launch(
      Key {
        id: SearchId(1),
        ..key
      },
      Kind::Sound,
    );

    let proposed = launched.effect.as_ref().ok_or("missing launch")?;
    assert_eq!(
      outdated.check(&launched.state, proposed),
      Err(lifecycle::Denied)
    );
    assert_eq!(
      launch.check(&State::Closed, proposed),
      Err(lifecycle::Denied)
    );
    assert_eq!(
      lifecycle::Permission::None.check(&launched.state, proposed),
      Err(lifecycle::Denied)
    );

    let approved = launched
      .authorize(|next, effect| launch.check(next, effect))
      .map_err(|_| "expected launch permission")?;
    let Ok(cancelling) = Lifecycle::handle(approved.state, lifecycle::Request::Cancel(key));

    let issued = approved
      .effect
      .as_ref()
      .ok_or("missing authorized launch")?;
    assert_eq!(
      launch.check(&cancelling.state, issued),
      Err(lifecycle::Denied)
    );
    assert!(
      matches!(cancelling.effect, Some(lifecycle::Effect::Interrupt(target)) if target == key)
    );
    let Ok(again) = Lifecycle::handle(cancelling.state, lifecycle::Request::Cancel(key));
    assert!(again.effect.is_none());

    Ok(())
  }

  #[test]
  fn only_the_pending_search_id_can_publish_a_result() -> Result<(), Box<dyn std::error::Error>> {
    let booted = console_operating_system_workers::HostWorkers::run(console_core_concurrency_actors::boot::<Downloads, _>(()))?;
    let key = Key {
      tab: 0,
      id: SearchId(2),
    };
    let Ok(initial) = Lifecycle::initialize(&(), None);
    let Ok(request) = launch_request(booted.actor, key);
    let Ok(launched) = Lifecycle::handle(initial.state, request);
    let Ok(stale) = Lifecycle::handle(
      launched.state,
      lifecycle::Request::Finished {
        key: Key {
          id: SearchId(1),
          ..key
        },
        result: Err(SearchFailure::InvalidReply),
      },
    );
    assert!(stale.effect.is_none());

    let Ok(first) = Lifecycle::handle(
      stale.state,
      lifecycle::Request::Finished {
        key,
        result: Err(SearchFailure::InvalidReply),
      },
    );
    assert!(
      matches!(first.effect, Some(lifecycle::Effect::Publish { key: published, .. }) if published == key)
    );

    let Ok(duplicate) = Lifecycle::handle(
      first.state,
      lifecycle::Request::Finished {
        key,
        result: Err(SearchFailure::InvalidReply),
      },
    );
    assert!(duplicate.effect.is_none());

    Ok(())
  }
}
