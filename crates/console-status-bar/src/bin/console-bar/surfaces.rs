//! Workspace switches and panel visibility use independent compositor workers.
//! A newer workspace tap or panel refresh supersedes an older reply.
//! Each worker handles one request at a time and coalesces bursts into one follow-up.

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};

use console_compositor::{Action, Carrying, DispatchResult, Layer, Workspace, WorkspaceTarget};
use console_concurrency::Latest;
use console_core_atomic_writes::Reader;
use console_core_effect::{Cause, Exit, Fiber, ScopeStatus};
use console_core_places::Locations;
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::latest::{self, State};
pub(super) use console_core_state_machine::refresh::Publish;
use console_core_state_machine::refresh::{self, Refresh};
use console_core_state_machine::{
  EffectDependencies, Machine, Never, Queue, Service, SingleEffectMachine,
};
use console_events_client::ipc::Watch;
use console_operating_system::{Effect, latch};
use console_program_lifetime::threads::ThreadService;
use console_status_bar::state::FocusUpdate;

use super::{
  host::{Services, WorkerServices},
  waking,
};

enum Reply {
  Focus(Option<Workspace>),
  Workspaces(Option<Vec<Workspace>>),
}

#[derive(Default)]
pub(super) struct Observations {
  pub(super) front: FocusUpdate,
  pub(super) workspaces: Option<Vec<Workspace>>,
}

pub(super) struct PanelSnapshot {
  pub(super) layers: Vec<Layer>,
  pub(super) tab: Result<Option<String>, console_onscreen::Error>,
}

pub(super) struct Observer<T> {
  state: refresh::State,
  effects: Queue<refresh::Effect<Option<T>>>,
  worker: Latest,
  answers: Receiver<Option<T>>,
  wake: Option<OwnedFd>,
}

pub(super) fn panels(services: &mut impl Services) -> io::Result<Observer<PanelSnapshot>> {
  let Ok(mut compositor) = services.compositor_reader();
  let Ok(mut files) = services.panel_files();

  Observer::start(
    "bar panel visibility",
    &[Service::Compositor, Service::FileSystem],
    Publish::Latest,
    move || panel_snapshot(&mut compositor, &mut files),
    services,
  )
}

impl<T: Send + 'static> Observer<T> {
  pub(super) fn start(
    name: &'static str,
    services: &'static [Service],
    publish: Publish,
    mut observe: impl FnMut() -> Result<Option<T>, Never> + Send + 'static,
    host: &mut impl WorkerServices,
  ) -> io::Result<Self> {
    let pipe = latch::pipe().run(host.wakeups())?;
    let (replies, answers) = sync_channel(1);
    let worker = Latest::start(name.to_owned(), move || {
      let Ok(answer) = observe();

      match deliver(answer, &replies, &pipe.saying) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::debug!("console-bar: {name} observation delivery: {fault}")
        }
      }

      Ok(())
    })
    .run(host.workers())?;
    let policy = refresh::Policy {
      publish,
      reading: services,
      publishing: &[],
    };
    let Ok(mut effects) = Queue::with_capacity(2);
    let Ok(state) = Refresh::initialize(&policy, None, &mut effects);
    let mut watcher = Self {
      state,
      effects,
      worker,
      answers,
      wake: Some(pipe.waiting),
    };
    let Ok(()) = watcher.refresh();

    Ok(watcher)
  }

  pub(super) fn activity(&self) -> Result<refresh::Activity, Never> {
    self.state.activity()
  }

  pub(super) fn refresh(&mut self) -> Result<(), Never> {
    let Ok(_no_snapshot_yet) = self.advance(refresh::Request::Refresh);

    Ok(())
  }

  pub(super) fn wake(&self) -> Result<Option<BorrowedFd<'_>>, Never> {
    Ok(self.wake.as_ref().map(AsFd::as_fd))
  }

  pub(super) fn observed(
    &mut self,
    wakeups: &mut impl latch::Wakeups,
  ) -> Result<Option<T>, Never> {
    let wake = match &self.wake {
      Some(wake) => wake,
      None => return Ok(None),
    };
    let Ok(()) = latch::drain(wake).run(wakeups);
    let request = match self.answers.try_recv() {
      Ok(snapshot) => refresh::Request::Completed(snapshot),
      Err(TryRecvError::Empty) => return Ok(None),
      Err(TryRecvError::Disconnected) => {
        let Ok(()) = self.stop();
        return Ok(None);
      }
    };

    self.advance(request)
  }

  fn advance(&mut self, request: refresh::Request<Option<T>>) -> Result<Option<T>, Never> {
    let Ok(next) = Refresh::handle(self.state, request, &mut self.effects);
    self.state = next;
    let Ok(effects) = self.effects.drain();
    let mut snapshot = None;
    let mut scheduled = Ok(());

    for effect in effects {
      match effect {
        refresh::Effect::Publish(_, answer) => snapshot = answer,
        refresh::Effect::Read(_) => scheduled = self.worker.schedule(),
      }
    }

    match scheduled {
      Ok(()) => {}
      Err(_stopped) => {
        let Ok(()) = self.stop();
      }
    }

    Ok(snapshot)
  }

  fn stop(&mut self) -> Result<(), Never> {
    let Ok(stopped) = Refresh::handle(self.state, refresh::Request::Stop, &mut self.effects);
    self.state = stopped;
    self.wake = None;
    console_core_logging::warn!("console-bar: observation worker stopped");
    Ok(())
  }
}

fn panel_snapshot(
  compositor: &mut impl console_compositor::socket::Connection,
  files: &mut (impl Locations, impl Reader),
) -> Result<Option<PanelSnapshot>, Never> {
  let Ok(observed) = reading(console_compositor::Layers, compositor);

  match observed {
    Some(layers) => Ok(Some(PanelSnapshot {
      layers,
      tab: console_onscreen::tab().run(files),
    })),
    None => Ok(None),
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
  Read,
  Switch(i64),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Compositor])
  }
}

type Job = Tagged<u64, Work>;
type Response = Tagged<u64, Reply>;
type Listing = Option<Vec<Workspace>>;
type Jobs = latest::Latest<u64, Work, Listing>;

#[derive(Default)]
struct Requests {
  issued: u64,
  state: State<u64, Work>,
}

impl Requests {
  fn submit(&mut self, work: Work) -> Result<Option<Job>, Never> {
    match (work, self.state) {
      (
        Work::Read,
        State::Running {
          pending: Some(_), ..
        },
      ) => return Ok(None),
      (Work::Read, State::Idle | State::Running { pending: None, .. } | State::Stopped)
      | (Work::Switch(_), _) => {}
    }

    self.issued = self.issued.wrapping_add(1);
    let job = Tagged {
      id: self.issued,
      value: work,
    };
    let Ok(effect) = Jobs::apply_to(&mut self.state, latest::Request::Submit(job));

    Ok(match effect {
      Some(latest::Effect::Start(start)) => Some(start),
      None | Some(latest::Effect::Ready(_)) => None,
    })
  }

  fn complete(
    &mut self,
    id: u64,
    value: Listing,
  ) -> Result<Option<latest::Effect<u64, Work, Listing>>, Never> {
    Jobs::apply_to(
      &mut self.state,
      latest::Request::Completed(Tagged { id, value }),
    )
  }

  fn focus(&self, id: u64, front: Option<Workspace>) -> Result<FocusUpdate, Never> {
    let active = match self.state {
      State::Running {
        active,
        pending: None,
      } => active,
      State::Running {
        pending: Some(_), ..
      }
      | State::Idle
      | State::Stopped => return Ok(FocusUpdate::Unchanged),
    };

    Ok(match active.cmp(&id) {
      std::cmp::Ordering::Equal => front.map_or(FocusUpdate::NoWorkspace, FocusUpdate::Workspace),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => FocusUpdate::Unchanged,
    })
  }
}

pub(super) struct Worker {
  requests: Requests,
  asking: SyncSender<Job>,
  answers: Receiver<Response>,
  waking: WorkspaceWake,
  source: WorkspaceSource,
}

enum WorkspaceWake {
  Direct,
  Feed,
  Closed,
}

#[derive(Clone, Copy)]
enum WorkspaceSource {
  Direct,
  Snapshot,
}

#[doc = "Dropping the stop signal precedes dropping the last request sender, which wakes an idle worker."]
struct Stop {
  _signal: SyncSender<()>,
  _requests: SyncSender<Job>,
}

pub(super) struct Direct {
  worker: Worker,
  running: Fiber<Stop, (), io::Error>,
}

impl Direct {
  pub(super) fn start(
    saying: File,
    workspace: Option<&Watch>,
    services: &mut impl Services,
  ) -> io::Result<Self> {
    let Ok(mut compositor) = services.compositor_reader();

    Self::start_with(
      saying,
      workspace,
      services.threads(),
      move |work, replies, wake, stopped| observe(work, replies, wake, stopped, &mut compositor),
    )
  }

  fn start_with(
    saying: File,
    workspace: Option<&Watch>,
    threads: &mut impl ThreadService,
    work: impl FnMut(Job, &SyncSender<Response>, &File, &Receiver<()>) -> Result<(), Cause<io::Error>>
    + Send
    + 'static,
  ) -> io::Result<Self> {
    let (asking, asked) = sync_channel(1);
    let (replies, answers) = sync_channel(2);
    let (signal, stopped) = sync_channel(0);
    let stop = Stop {
      _signal: signal,
      _requests: asking.clone(),
    };
    let running =
      Fiber::start(stop, move || serve(asked, replies, saying, stopped, work)).run(threads)?;
    let waking = workspace
      .as_ref()
      .map_or(WorkspaceWake::Direct, |_| WorkspaceWake::Feed);
    let mut worker = Worker {
      requests: Requests::default(),
      asking,
      answers,
      waking,
      source: WorkspaceSource::Direct,
    };
    let Ok(()) = worker.refresh();

    Ok(Self { worker, running })
  }

  pub(super) fn worker(&mut self) -> Result<&mut Worker, Never> {
    Ok(&mut self.worker)
  }

  pub(super) fn close(self) -> Result<(), Cause<io::Error>> {
    let Self { worker, running } = self;
    let Worker {
      asking, answers, ..
    } = worker;
    drop(asking);

    let ended = running.interrupt();
    drop(answers);

    match ended {
      Exit::Success(()) | Exit::Failure(Cause::Interrupt) => Ok(()),
      Exit::Failure(cause) => Err(cause),
    }
  }
}

impl Worker {
  pub(super) fn refresh(&mut self) -> Result<(), Never> {
    match self.source {
      WorkspaceSource::Direct => self.request(Work::Read),
      WorkspaceSource::Snapshot => Ok(()),
    }
  }

  pub(super) fn switch(&mut self, id: i64) -> Result<(), Never> {
    self.request(Work::Switch(id))
  }

  pub(super) fn wake<'a>(&self, waiting: &'a OwnedFd) -> Result<Option<BorrowedFd<'a>>, Never> {
    Ok(match self.waking {
      WorkspaceWake::Direct | WorkspaceWake::Feed => Some(waiting.as_fd()),
      WorkspaceWake::Closed => None,
    })
  }

  pub(super) fn observed(
    &mut self,
    waiting: &OwnedFd,
    feed: Option<&Watch>,
    wakeups: &mut impl latch::Wakeups,
  ) -> Result<Observations, Never> {
    let mut observed = Observations::default();

    match self.waking {
      WorkspaceWake::Direct | WorkspaceWake::Feed => {}
      WorkspaceWake::Closed => return Ok(observed),
    }

    let Ok(()) = latch::drain(waiting).run(wakeups);

    let Ok(()) = self.drain_direct(feed, &mut observed);
    let Ok(()) = self.read_feed(feed, &mut observed);

    Ok(observed)
  }

  fn drain_direct(
    &mut self,
    feed: Option<&Watch>,
    observed: &mut Observations,
  ) -> Result<(), Never> {
    for _ in 0..2 {
      let answer = match self.answers.try_recv() {
        Ok(answer) => answer,
        Err(TryRecvError::Empty) => break,
        Err(TryRecvError::Disconnected) => {
          let Ok(()) = self.direct_stopped(feed);

          break;
        }
      };
      let Ok(()) = self.receive(answer, observed);
    }

    Ok(())
  }

  fn read_feed(
    &mut self,
    feed: Option<&Watch>,
    observed: &mut Observations,
  ) -> Result<(), Never> {
    let update = feed.and_then(|watch| {
      let Ok(update) = watch.take();

      update
    });

    match (update, self.source) {
      (Some(console_events_client::ipc::Workspace::Fresh { snapshot, .. }), _) => {
        self.source = WorkspaceSource::Snapshot;
        observed.front = match snapshot.front {
          Some(workspace) => FocusUpdate::Workspace(workspace),
          None => FocusUpdate::NoWorkspace,
        };
        observed.workspaces = Some(snapshot.workspaces);
      }
      (Some(console_events_client::ipc::Workspace::Stale), WorkspaceSource::Snapshot) => {
        self.source = WorkspaceSource::Direct;
        let Ok(()) = self.refresh();
      }
      (Some(console_events_client::ipc::Workspace::Stale), WorkspaceSource::Direct)
      | (None, _) => {}
    }

    Ok(())
  }

  fn receive(&mut self, answer: Response, observed: &mut Observations) -> Result<(), Never> {
    match answer.value {
      Reply::Focus(front) => {
        let Ok(update) = self.requests.focus(answer.id, front);

        match (self.source, update) {
          (
            WorkspaceSource::Direct,
            focus @ (FocusUpdate::Workspace(_) | FocusUpdate::NoWorkspace),
          ) => observed.front = focus,
          (WorkspaceSource::Snapshot, _) | (_, FocusUpdate::Unchanged) => {}
        }
      }
      Reply::Workspaces(workspaces) => return self.finish(answer.id, workspaces, observed),
    }

    Ok(())
  }

  fn finish(
    &mut self,
    id: u64,
    workspaces: Listing,
    observed: &mut Observations,
  ) -> Result<(), Never> {
    let Ok(effect) = self.requests.complete(id, workspaces);

    match (effect, self.source) {
      (Some(latest::Effect::Start(job)), _) => return self.send(job),
      (Some(latest::Effect::Ready(reply)), WorkspaceSource::Direct) => {
        observed.workspaces = reply.value
      }
      (Some(latest::Effect::Ready(_)), WorkspaceSource::Snapshot) | (None, _) => {}
    }

    Ok(())
  }

  fn request(&mut self, work: Work) -> Result<(), Never> {
    let Ok(job) = self.requests.submit(work);

    match job {
      Some(start) => self.send(start),
      None => Ok(()),
    }
  }

  fn direct_stopped(&mut self, feed: Option<&Watch>) -> Result<(), Never> {
    match (&self.waking, feed.map(Watch::status)) {
      (WorkspaceWake::Feed, Some(Ok(ScopeStatus::Running))) => {}
      (WorkspaceWake::Feed | WorkspaceWake::Direct | WorkspaceWake::Closed, _) => {
        self.waking = WorkspaceWake::Closed;
      }
    }

    let Ok(_) = Jobs::apply_to(&mut self.requests.state, latest::Request::Stop);
    Ok(())
  }

  fn send(&mut self, job: Job) -> Result<(), Never> {
    match self.asking.try_send(job) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!(
          "console-bar: could not request a compositor refresh: {fault}"
        );
        let Ok(_) = Jobs::apply_to(&mut self.requests.state, latest::Request::Rejected(job.id));
      }
    }

    Ok(())
  }
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit055_no_unbounded_loop",
  expect(
    explicit055_no_unbounded_loop,
    reason = "shutdown drops the request senders so an idle worker wakes and any dequeued request checks cancellation"
  )
)]
fn serve(
  asked: Receiver<Job>,
  replies: SyncSender<Response>,
  waking: File,
  stopped: Receiver<()>,
  mut perform: impl FnMut(
    Job,
    &SyncSender<Response>,
    &File,
    &Receiver<()>,
  ) -> Result<(), Cause<io::Error>>,
) -> Exit<(), io::Error> {
  for work in asked {
    match check_stop(&stopped) {
      Ok(()) => {}
      Err(cause) => return Exit::Failure(cause),
    }

    match perform(work, &replies, &waking, &stopped) {
      Ok(()) => {}
      Err(cause) => return delivery_failed(cause),
    }
  }

  Exit::Failure(Cause::Interrupt)
}

#[must_use]
fn delivery_failed(cause: Cause<io::Error>) -> Exit<(), io::Error> {
  match cause {
    Cause::Interrupt => {}
    Cause::Fail(_) | Cause::Die(_) | Cause::Sequential(_, _) => console_core_logging::debug!(
      "console-bar: compositor observation was not delivered: {cause}"
    ),
  }

  Exit::Failure(cause)
}

fn check_stop(stopped: &Receiver<()>) -> Result<(), Cause<io::Error>> {
  match stopped.try_recv() {
    Err(TryRecvError::Empty) => Ok(()),
    Ok(()) | Err(TryRecvError::Disconnected) => Err(Cause::Interrupt),
  }
}

fn observe(
  job: Job,
  replies: &SyncSender<Response>,
  waking: &File,
  stopped: &Receiver<()>,
  compositor: &mut impl console_compositor::socket::Connection,
) -> Result<(), Cause<io::Error>> {
  let reply = |value| deliver(Tagged { id: job.id, value }, replies, waking).map_err(Cause::Fail);

  let Ok(()) = apply_switch(job.value, compositor);
  check_stop(stopped)?;
  let Ok(native) = compositor.native_control();
  let workspaces = match native {
    Some(at) => native_listing(&at, stopped, &reply)?,
    None => direct_listing(compositor, stopped, &reply)?,
  };

  reply(Reply::Workspaces(workspaces))
}

fn apply_switch(
  work: Work,
  compositor: &mut impl console_compositor::socket::Connection,
) -> Result<(), Never> {
  match work {
    Work::Read => {}
    Work::Switch(id) => {
      let Ok(result) = Action::MoveWorkspace {
        target: WorkspaceTarget::Number(id),
        carrying: Carrying::None,
      }
      .dispatch()
      .run(compositor);

      match result {
        DispatchResult::Success => {}
        DispatchResult::Failure(fault) => {
          console_core_logging::warn!("console-bar: switching workspace: {fault}");
        }
      }
    }
  }

  Ok(())
}

fn native_listing(
  at: &std::path::Path,
  stopped: &Receiver<()>,
  reply: &impl Fn(Reply) -> Result<(), Cause<io::Error>>,
) -> Result<Listing, Cause<io::Error>> {
  let observed = match console_compositor::native::LocalDatagrams::run(
    console_compositor::native::workspace_state(at),
  ) {
    Ok(state) => {
      reply(Reply::Focus(state.active))?;
      Some(state.numbered)
    }
    Err(fault) => {
      console_core_logging::warn!("console-bar: {fault}");
      None
    }
  };

  check_stop(stopped)?;
  Ok(observed)
}

fn direct_listing(
  compositor: &mut impl console_compositor::socket::Connection,
  stopped: &Receiver<()>,
  reply: &impl Fn(Reply) -> Result<(), Cause<io::Error>>,
) -> Result<Listing, Cause<io::Error>> {
  let Ok(front) = reading(console_compositor::ActiveWorkspace, compositor);

  match front {
    Some(answer) => {
      reply(Reply::Focus(answer))?;
    }
    None => {}
  }

  check_stop(stopped)?;
  let Ok(workspaces) = reading(console_compositor::Workspaces, compositor);

  Ok(workspaces)
}

fn deliver<T>(observation: T, replies: &SyncSender<T>, waking: &File) -> io::Result<()> {
  replies.try_send(observation).map_err(|fault| match fault {
    TrySendError::Full(_) => io::Error::from(io::ErrorKind::WouldBlock),
    TrySendError::Disconnected(_) => io::Error::from(io::ErrorKind::BrokenPipe),
  })?;
  waking::pulse(waking)?;

  Ok(())
}

fn reading<Q: console_compositor::Question>(
  question: Q,
  compositor: &mut impl console_compositor::socket::Connection,
) -> Result<Option<Q::Reply>, Never> {
  Ok(match console_compositor::ask(question).run(compositor) {
    Ok(answer) => Some(answer),
    Err(fault) => {
      console_core_logging::warn!("console-bar: {fault}");

      None
    }
  })
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_time::Duration;
  use std::sync::mpsc::RecvTimeoutError;

  use super::*;
  use crate::{Cannot, host::LocalHost, workspace_feed};
  use console_core_effect::{Runtime, async_effect::TestClock};
  use console_core_state_machine::SingleEffectMachine;
  use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
  use console_program_lifetime::threads::LocalThreads;
  use console_status_bar::panels::{self, Panel, PanelEvent, Panels};
  use console_status_bar::showing::Lit;

  const STARTUP_DEADLINE: console_core_time::Duration = console_core_time::Duration::new(5, 0);

  fn wake_flags(fd: &OwnedFd, timeout: &console_core_time::Duration) -> io::Result<Conditions> {
    let mut watched = [WatchSource::from((fd, Conditions::READABLE))];
    let _count = wait_sources(&mut watched, Some(timeout))?;
    let [descriptor] = watched;

    Ok(descriptor.observed)
  }

  fn assert_both_startup_and_cleanup_failures(ended: Exit<(), Cannot>) -> Result<(), Never> {
    assert!(matches!(
      ended,
      Exit::Failure(Cause::Sequential(startup, cleanup)) if matches!(
        (startup.as_ref(), cleanup.as_ref()),
        (Cause::Fail(Cannot::Screenless), Cause::Fail(Cannot::CompositorWorker(Cause::Fail(fault))))
          if fault.to_string() == "compositor cleanup failed"
      )
    ));

    Ok(())
  }

  #[test]
  fn startup_failure_joins_workers_in_reverse_order_and_keeps_cleanup_failure()
  -> Result<(), Box<dyn std::error::Error>> {
    let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("bar-workspace-feed"),
    )?;
    let socket = directory.join("absent");
    let feed = latch::LocalWakeups::run(latch::pipe())?;
    let direct = latch::LocalWakeups::run(latch::pipe())?;
    let feed_during_close = feed.waiting.try_clone()?;
    let clock = TestClock::default();
    let mut opened = 0_u32;
    let ended = workspace_feed::scoped(
      &mut opened,
      |acquisitions| {
        *acquisitions = acquisitions.within_limits_add(1);
        console_events_client::ipc::LocalEvents::run(Watch::at_with_runtime(
          &socket,
          feed.saying,
          console_events_client::ipc::Trace::Disabled,
          Runtime::with_test_clock(clock),
        ))
        .map(Some)
      },
      |_, context| {
        let Ok(workspace) = context.service();
        Direct::start_with(
          direct.saying,
          workspace.as_ref(),
          &mut LocalThreads::default(),
          move |_, _, wake, stopped| {
            waking::pulse(wake)
              .map_err(io::Error::from)
              .map_err(Cause::Fail)?;
            assert_eq!(
              stopped.recv_timeout(Duration::from_secs(5)),
              Err(RecvTimeoutError::Disconnected)
            );
            let flags = wake_flags(&feed_during_close, &console_core_time::Duration::default())
              .map_err(Cause::Fail)?;
            assert!(
              flags & Conditions::CLOSED != Conditions::CLOSED,
              "the feed must still be alive while the dependent worker stops"
            );

            Err(Cause::Fail(io::Error::other("compositor cleanup failed")))
          },
        )
      },
      |acquisitions, context| {
        let Ok((workspace, _worker)) = context.into_services();
        assert_eq!(*acquisitions, 1);
        assert!(workspace.is_some());
        let feed_ready = wake_flags(&feed.waiting, &STARTUP_DEADLINE).map_err(Cannot::Pipe)?;
        let direct_ready =
          wake_flags(&direct.waiting, &STARTUP_DEADLINE).map_err(Cannot::Pipe)?;
        assert!(feed_ready & Conditions::READABLE == Conditions::READABLE);
        assert!(direct_ready & Conditions::READABLE == Conditions::READABLE);
        assert!(direct_ready & Conditions::CLOSED != Conditions::CLOSED);

        Err(Cannot::Screenless)
      },
    );

    assert_eq!(opened, 1);

    let Ok(()) = assert_both_startup_and_cleanup_failures(ended);
    let direct_closed = wake_flags(&direct.waiting, &console_core_time::Duration::default())?;
    let feed_closed = wake_flags(&feed.waiting, &console_core_time::Duration::default())?;
    assert!(direct_closed & Conditions::CLOSED == Conditions::CLOSED);
    assert!(feed_closed & Conditions::CLOSED == Conditions::CLOSED);

    Ok(())
  }

  #[test]
  fn closing_the_direct_worker_discards_a_queued_switch() -> Result<(), Box<dyn std::error::Error>>
  {
    let pipe = latch::LocalWakeups::run(latch::pipe())?;
    let (started, ready) = sync_channel(1);
    let mut direct = Direct::start_with(
      pipe.saying,
      None,
      &mut LocalThreads::default(),
      move |work, _, _, stopped| {
        assert_eq!(work.value, Work::Read);
        assert_eq!(started.try_send(()), Ok(()));
        assert_eq!(
          stopped.recv_timeout(Duration::from_secs(5)),
          Err(RecvTimeoutError::Disconnected)
        );

        Ok(())
      },
    )?;
    ready.recv_timeout(Duration::from_secs(5))?;
    let Ok(worker) = direct.worker();
    worker.asking.try_send(Tagged {
      id: 2,
      value: Work::Switch(9),
    })?;

    assert!(matches!(direct.close(), Ok(())));

    Ok(())
  }

  #[test]
  fn a_newer_panel_event_discards_the_old_reply_and_coalesces_refreshes()
  -> Result<(), Box<dyn std::error::Error>> {
    let calendar_layer =
      r#"{"eDP-1":{"levels":{"3":[{"namespace":"calendar-panel","w":640,"h":480}]}}}"#;
    let layers = console_compositor::read(console_compositor::Layers, calendar_layer)?;
    let reopened_layers = console_compositor::read(console_compositor::Layers, calendar_layer)?;
    let mut replies = [
      Some(PanelSnapshot {
        layers,
        tab: Ok(None),
      }),
      Some(PanelSnapshot {
        layers: Vec::new(),
        tab: Ok(None),
      }),
      Some(PanelSnapshot {
        layers: reopened_layers,
        tab: Ok(None),
      }),
    ]
    .into_iter();
    let mut worker = Observer::start(
      "test bar panel observation",
      &[Service::Compositor, Service::FileSystem],
      Publish::Latest,
      move || Ok(replies.next().flatten()),
      &mut LocalHost::default(),
    )?;

    let Ok(()) = worker.refresh();
    let Ok(()) = worker.refresh();
    wait_for_layers(&worker)?;
    let Ok(discarded) = worker.observed(&mut latch::LocalWakeups);
    assert!(discarded.is_none());

    check_worker(&mut worker)
  }

  #[cfg(test)]
  fn check_worker(
    worker: &mut Observer<PanelSnapshot>,
  ) -> Result<(), Box<dyn std::error::Error>> {
    wait_for_layers(worker)?;
    let Ok(fresh) = worker.observed(&mut latch::LocalWakeups);
    let closed = fresh.ok_or("missing coalesced panel observation")?;
    let Ok(up) = panels::on_screen(&closed.layers, None);
    let Ok(clocked) = Panels::handle(Panels::default(), PanelEvent::Shown(up));
    assert_eq!(clocked.state.lit(Panel::Calendar), Ok(Lit::No));

    let Ok(()) = worker.refresh();
    wait_for_layers(worker)?;
    let Ok(reopened) = worker.observed(&mut latch::LocalWakeups);
    let opened = reopened.ok_or("missing reopened calendar")?;
    let Ok(visible) = panels::on_screen(&opened.layers, None);
    let Ok(lit) = Panels::handle(clocked.state, PanelEvent::Shown(visible));
    assert_eq!(lit.state.lit(Panel::Calendar), Ok(Lit::Yes));

    Ok(())
  }

  fn wait_for_layers(worker: &Observer<PanelSnapshot>) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(wake) = worker.wake();
    let fd = wake.ok_or("the panel worker stopped")?;
    crate::wait_for_worker(fd, "panel observation did not wake the bar")
  }

  #[test]
  fn a_burst_during_an_observation_requests_one_follow_up() {
    let mut requests = Requests::default();
    let Ok(initial) = requests.submit(Work::Read);
    assert_eq!(
      initial,
      Some(Tagged {
        id: 1,
        value: Work::Read
      })
    );
    assert_eq!(requests.submit(Work::Read), Ok(None));
    assert_eq!(requests.submit(Work::Read), Ok(None));
    let Ok(checked) = requests.complete(1, None);
    assert!(matches!(
      checked,
      Some(latest::Effect::Start(Tagged {
        id: 2,
        value: Work::Read
      }))
    ));
    assert_eq!(requests.focus(1, None), Ok(FocusUpdate::Unchanged));
    let Ok(stale) = requests.complete(1, Some(Vec::new()));
    assert!(stale.is_none());
    let Ok(settled) = requests.complete(2, None);
    assert!(matches!(settled, Some(latest::Effect::Ready(_))));
    assert_eq!(requests.state, State::Idle);
  }

  fn deliver_empty_snapshot(
    id: u64,
    replies: &SyncSender<Response>,
    wake: &File,
  ) -> io::Result<()> {
    deliver(
      Tagged {
        id,
        value: Reply::Focus(None),
      },
      replies,
      wake,
    )?;
    deliver(
      Tagged {
        id,
        value: Reply::Workspaces(Some(Vec::new())),
      },
      replies,
      wake,
    )
  }

  #[test]
  fn an_older_reply_cannot_overwrite_the_latest_tap() -> Result<(), Box<dyn std::error::Error>> {
    let pipe = latch::LocalWakeups::run(latch::pipe())?;
    let (asking, jobs) = sync_channel(1);
    let (replies, answers) = sync_channel(2);
    let mut worker = Worker {
      requests: Requests::default(),
      asking,
      answers,
      waking: WorkspaceWake::Direct,
      source: WorkspaceSource::Direct,
    };
    let Ok(()) = worker.refresh();
    let initial = jobs.try_recv()?;
    let Ok(()) = worker.switch(2);
    let Ok(()) = worker.switch(9);
    let Ok(()) = worker.refresh();

    deliver_empty_snapshot(initial.id, &replies, &pipe.saying)?;
    let Ok(superseded) = worker.observed(&pipe.waiting, None, &mut latch::LocalWakeups);
    assert_eq!(superseded.front, FocusUpdate::Unchanged);
    assert!(superseded.workspaces.is_none());
    let switch = jobs.try_recv()?;
    assert_eq!(switch.value, Work::Switch(9));

    let front = Workspace {
      id: 9,
      named: "9".to_owned(),
      windows: Some(0),
    };
    deliver(
      Tagged {
        id: switch.id,
        value: Reply::Focus(Some(front.clone())),
      },
      &replies,
      &pipe.saying,
    )?;
    let Ok(focused) = worker.observed(&pipe.waiting, None, &mut latch::LocalWakeups);
    assert_eq!(focused.front, FocusUpdate::Workspace(front));
    assert!(
      focused.workspaces.is_none(),
      "focus arrives before the trailing snapshot"
    );

    Ok(())
  }
}
