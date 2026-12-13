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
use console_core_state_machine::{
  EffectDependencies, Machine, Never, Queue, Service, SingleEffectMachine, SingleTransition,
  Transition,
};
use console_events::ipc::Watch;
use console_operating_system_linux::{Effect, latch};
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

#[derive(Clone, Copy)]
enum ObservationState {
  Idle,
  Reading,
  RefreshPending,
  Stopped,
}

enum ObservationRequest<T> {
  Refresh,
  Answered(Option<T>),
  Stopped,
}

enum ObservationEffect<T> {
  Read(&'static [Service]),
  ReadAndPublish(&'static [Service], T),
  Publish(T),
}

impl<T> EffectDependencies for ObservationEffect<T> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Read(services) | Self::ReadAndPublish(services, _) => services,
      Self::Publish(_) => &[],
    })
  }
}

struct Observe<T>(std::marker::PhantomData<T>);

#[derive(Clone, Copy)]
pub(super) enum Publish {
  Latest,
  Each,
}

#[derive(Clone, Copy)]
struct Observation {
  services: &'static [Service],
  publish: Publish,
}

impl<T> SingleEffectMachine for Observe<T> {
  type Input = Observation;
  type State = ObservationState;
  type Request = (Observation, ObservationRequest<T>);
  type Effect = ObservationEffect<T>;

  fn initialize(
    observation: &Observation,
    _previous: Option<ObservationState>,
  ) -> Result<SingleTransition<ObservationState, ObservationEffect<T>>, Never> {
    Self::handle(
      ObservationState::Idle,
      (*observation, ObservationRequest::Refresh),
    )
  }

  fn handle(
    state: ObservationState,
    (observation, request): (Observation, ObservationRequest<T>),
  ) -> Result<SingleTransition<ObservationState, ObservationEffect<T>>, Never> {
    let Observation { services, publish } = observation;
    let (next, effect) = match (state, request) {
      (ObservationState::Idle, ObservationRequest::Refresh) => (
        ObservationState::Reading,
        Some(ObservationEffect::Read(services)),
      ),
      (ObservationState::RefreshPending, ObservationRequest::Answered(answer)) => (
        ObservationState::Reading,
        Some(match (publish, answer) {
          (Publish::Each, Some(snapshot)) => {
            ObservationEffect::ReadAndPublish(services, snapshot)
          }
          (Publish::Latest, _) | (Publish::Each, None) => ObservationEffect::Read(services),
        }),
      ),
      (
        ObservationState::Reading | ObservationState::RefreshPending,
        ObservationRequest::Refresh,
      ) => (ObservationState::RefreshPending, None),
      (ObservationState::Reading, ObservationRequest::Answered(Some(snapshot))) => (
        ObservationState::Idle,
        Some(ObservationEffect::Publish(snapshot)),
      ),
      (ObservationState::Reading, ObservationRequest::Answered(None))
      | (ObservationState::Idle, ObservationRequest::Answered(_)) => {
        (ObservationState::Idle, None)
      }
      (ObservationState::Stopped, _) | (_, ObservationRequest::Stopped) => {
        (ObservationState::Stopped, None)
      }
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

pub(super) struct Observer<T> {
  state: ObservationState,
  worker: Latest,
  answers: Receiver<Option<T>>,
  observation: Observation,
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
    let observation = Observation { services, publish };
    let mut watcher = Self {
      state: ObservationState::Idle,
      worker,
      answers,
      observation,
      wake: Some(pipe.waiting),
    };
    let Ok(initial) = Observe::initialize(&observation, None);
    let Ok(_no_snapshot_yet) = watcher.perform(initial);

    Ok(watcher)
  }

  pub(super) fn refresh(&mut self) -> Result<(), Never> {
    let Ok(transition) =
      Observe::handle(self.state, (self.observation, ObservationRequest::Refresh));
    let Ok(_no_snapshot_yet) = self.perform(transition);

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
      Ok(snapshot) => ObservationRequest::Answered(snapshot),
      Err(TryRecvError::Empty) => return Ok(None),
      Err(TryRecvError::Disconnected) => ObservationRequest::Stopped,
    };
    let Ok(transition) = Observe::handle(self.state, (self.observation, request));

    self.perform(transition)
  }

  fn perform(
    &mut self,
    transition: SingleTransition<ObservationState, ObservationEffect<T>>,
  ) -> Result<Option<T>, Never> {
    let previously = self.state;
    self.state = transition.state;

    let snapshot = match transition.effect {
      Some(ObservationEffect::Read(_)) => {
        let Ok(()) = self.schedule();

        None
      }
      Some(ObservationEffect::ReadAndPublish(_, snapshot)) => {
        let Ok(()) = self.schedule();

        Some(snapshot)
      }
      Some(ObservationEffect::Publish(snapshot)) => return Ok(Some(snapshot)),
      None => None,
    };

    match (previously, self.state) {
      (
        ObservationState::Idle | ObservationState::Reading | ObservationState::RefreshPending,
        ObservationState::Stopped,
      ) => {
        self.wake = None;
        console_core_logging::warn!("console-bar: observation worker stopped");
      }
      (ObservationState::Stopped, _)
      | (
        _,
        ObservationState::Idle | ObservationState::Reading | ObservationState::RefreshPending,
      ) => {}
    }

    Ok(snapshot)
  }

  fn schedule(&mut self) -> Result<(), Never> {
    match self.worker.schedule() {
      Ok(()) => {}
      Err(_stopped) => {
        let Ok(stopped) =
          Observe::<T>::handle(self.state, (self.observation, ObservationRequest::Stopped));
        self.state = stopped.state;
      }
    }

    Ok(())
  }
}

fn panel_snapshot(
  compositor: &mut impl console_compositor::socket::Connection,
  files: &mut (impl Locations, impl Reader),
) -> Result<Option<PanelSnapshot>, Never> {
  let Ok(observed) = reading(console_compositor::Layers, compositor);

  Ok(match observed {
    Some(layers) => Some(PanelSnapshot {
      layers,
      tab: console_onscreen::tab().run(files),
    }),
    None => None,
  })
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
  #[default]
  Idle,
  Reading,
  RefreshPending,
  SwitchPending(i64),
}

enum Request {
  Refresh,
  Switch(i64),
  Answered,
  Unavailable,
}

impl State {
  fn start(work: Work, effects: &mut Queue<Work>) -> Result<Self, Never> {
    let Ok(()) = effects.offer(work);

    Ok(Self::Reading)
  }
}

impl Machine for State {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    _input: &(),
    _previous: Option<Self>,
    effects: &mut Queue<Work>,
  ) -> Result<Self, Never> {
    Self::start(Work::Read, effects)
  }

  fn handle(state: Self, request: Request, effects: &mut Queue<Work>) -> Result<Self, Never> {
    match (state, request) {
      (Self::Idle, Request::Refresh) => Self::start(Work::Read, effects),
      (Self::Reading | Self::RefreshPending, Request::Refresh) => Ok(Self::RefreshPending),
      (Self::SwitchPending(_), Request::Refresh) => Ok(state),
      (Self::Idle, Request::Switch(id)) => Self::start(Work::Switch(id), effects),
      (Self::Reading | Self::RefreshPending | Self::SwitchPending(_), Request::Switch(id)) => {
        Ok(Self::SwitchPending(id))
      }
      (Self::RefreshPending, Request::Answered) => Self::start(Work::Read, effects),
      (Self::SwitchPending(id), Request::Answered) => Self::start(Work::Switch(id), effects),
      (Self::Idle | Self::Reading, Request::Answered) | (_, Request::Unavailable) => {
        Ok(Self::Idle)
      }
    }
  }
}

pub(super) struct Worker {
  state: State,
  asking: SyncSender<Work>,
  answers: Receiver<Reply>,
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
  _requests: SyncSender<Work>,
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
    work: impl FnMut(Work, &SyncSender<Reply>, &File, &Receiver<()>) -> Result<(), Cause<io::Error>>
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
      state: State::Idle,
      asking,
      answers,
      waking,
      source: WorkspaceSource::Direct,
    };
    let Ok(initial) = State::initial_transition(&(), None);
    let Ok(()) = worker.perform(initial);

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
      WorkspaceSource::Direct => self.request(Request::Refresh),
      WorkspaceSource::Snapshot => Ok(()),
    }
  }

  pub(super) fn switch(&mut self, id: i64) -> Result<(), Never> {
    self.request(Request::Switch(id))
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

    for _ in 0..2 {
      let answer = match self.answers.try_recv() {
        Ok(answer) => answer,
        Err(TryRecvError::Empty) => break,
        Err(TryRecvError::Disconnected) => {
          let Ok(()) = self.direct_stopped(feed);

          break;
        }
      };
      let fresh = matches!(
        (self.state, self.source),
        (State::Reading, WorkspaceSource::Direct)
      )
      .then_some(());

      match answer {
        Reply::Focus(front) => match (fresh, front) {
          (Some(()), Some(workspace)) => observed.front = FocusUpdate::Workspace(workspace),
          (Some(()), None) => observed.front = FocusUpdate::NoWorkspace,
          (None, _) => {}
        },
        Reply::Workspaces(workspaces) => {
          observed.workspaces = fresh.and(workspaces);
          let Ok(()) = self.request(Request::Answered);
        }
      }
    }

    let update = feed.and_then(|watch| {
      let Ok(update) = watch.take();

      update
    });

    match update {
      Some(console_events::ipc::Workspace::Fresh { snapshot, .. }) => {
        self.source = WorkspaceSource::Snapshot;
        observed.front = match snapshot.front {
          Some(workspace) => FocusUpdate::Workspace(workspace),
          None => FocusUpdate::NoWorkspace,
        };
        observed.workspaces = Some(snapshot.workspaces);
      }
      Some(console_events::ipc::Workspace::Stale) => match self.source {
        WorkspaceSource::Snapshot => {
          self.source = WorkspaceSource::Direct;
          let Ok(()) = self.refresh();
        }
        WorkspaceSource::Direct => {}
      },
      None => {}
    }

    Ok(observed)
  }

  fn request(&mut self, request: Request) -> Result<(), Never> {
    let Ok(transition) = State::transition(self.state, request);

    self.perform(transition)
  }

  fn direct_stopped(&mut self, feed: Option<&Watch>) -> Result<(), Never> {
    match (&self.waking, feed.map(Watch::status)) {
      (WorkspaceWake::Feed, Some(Ok(ScopeStatus::Running))) => {}
      (WorkspaceWake::Feed | WorkspaceWake::Direct | WorkspaceWake::Closed, _) => {
        self.waking = WorkspaceWake::Closed;
      }
    }

    self.request(Request::Unavailable)
  }

  fn perform(&mut self, transition: Transition<State, Work>) -> Result<(), Never> {
    self.state = transition.state;

    for work in transition.effects {
      match self.asking.try_send(work) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!(
            "console-bar: could not request a compositor refresh: {fault}"
          );
          let Ok(reset) = State::transition(self.state, Request::Unavailable);

          self.state = reset.state;
        }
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
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the scoped worker reports interruption or a delivery failure through Exit"
  )
)]
fn serve(
  asked: Receiver<Work>,
  replies: SyncSender<Reply>,
  waking: File,
  stopped: Receiver<()>,
  mut perform: impl FnMut(
    Work,
    &SyncSender<Reply>,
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
      Err(cause @ Cause::Interrupt) => return Exit::Failure(cause),
      Err(cause) => {
        console_core_logging::debug!(
          "console-bar: compositor observation was not delivered: {cause}"
        );

        return Exit::Failure(cause);
      }
    }
  }

  Exit::Failure(Cause::Interrupt)
}

fn check_stop(stopped: &Receiver<()>) -> Result<(), Cause<io::Error>> {
  match stopped.try_recv() {
    Err(TryRecvError::Empty) => Ok(()),
    Ok(()) | Err(TryRecvError::Disconnected) => Err(Cause::Interrupt),
  }
}

fn observe(
  work: Work,
  replies: &SyncSender<Reply>,
  waking: &File,
  stopped: &Receiver<()>,
  compositor: &mut impl console_compositor::socket::Connection,
) -> Result<(), Cause<io::Error>> {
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

  check_stop(stopped)?;
  let Ok(native) = compositor.native_control();

  match native {
    Some(at) => {
      let observed = match console_compositor::native::workspace_state(&at) {
        Ok(state) => {
          deliver(Reply::Focus(state.active), replies, waking).map_err(Cause::Fail)?;
          Some(state.numbered)
        }
        Err(fault) => {
          console_core_logging::warn!("console-bar: {fault}");
          None
        }
      };

      check_stop(stopped)?;
      return deliver(Reply::Workspaces(observed), replies, waking).map_err(Cause::Fail);
    }
    ::core::option::Option::None => {}
  }

  let Ok(front) = reading(console_compositor::ActiveWorkspace, compositor);

  match front {
    Some(answer) => {
      deliver(Reply::Focus(answer), replies, waking).map_err(Cause::Fail)?;
    }
    None => {}
  }

  check_stop(stopped)?;
  let Ok(workspaces) = reading(console_compositor::Workspaces, compositor);

  deliver(Reply::Workspaces(workspaces), replies, waking).map_err(Cause::Fail)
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
  use console_core_time::Duration;
  use std::sync::mpsc::RecvTimeoutError;

  use super::*;
  use crate::{Cannot, host::LocalHost, workspace_feed};
  use console_core_effect::{Runtime, async_effect::TestClock};
  use console_program_lifetime::threads::LocalThreads;
  use console_status_bar::panels::{self, Panel, PanelEvent, Panels};
  use console_status_bar::showing::Lit;
  use rustix::event::{PollFd, PollFlags, Timespec, poll};

  const STARTUP_DEADLINE: Timespec = Timespec {
    tv_sec: 5,
    tv_nsec: 0,
  };

  fn wake_flags(fd: &OwnedFd, timeout: &Timespec) -> io::Result<PollFlags> {
    let mut watched = [PollFd::new(fd, PollFlags::IN)];
    let _count = poll(&mut watched, Some(timeout))?;
    let [descriptor] = watched;

    Ok(descriptor.revents())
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
        *acquisitions = acquisitions.saturating_add(1);
        console_events::ipc::LocalEvents::run(Watch::at_with_runtime(
          &socket,
          feed.saying,
          console_events::ipc::Trace::Quiet,
          Runtime::with_test_clock(clock),
        ))
        .map(Some)
      },
      |_, context| {
        let Ok(workspace) = context.service();
        Direct::start_with(
          direct.saying,
          workspace.as_ref(),
          &mut LocalThreads,
          move |_, _, wake, stopped| {
            waking::pulse(wake)
              .map_err(io::Error::from)
              .map_err(Cause::Fail)?;
            assert_eq!(
              stopped.recv_timeout(Duration::from_secs(5)),
              Err(RecvTimeoutError::Disconnected)
            );
            let flags =
              wake_flags(&feed_during_close, &Timespec::default()).map_err(Cause::Fail)?;
            assert!(
              !flags.contains(PollFlags::HUP),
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
        assert!(feed_ready.contains(PollFlags::IN));
        assert!(direct_ready.contains(PollFlags::IN));
        assert!(!direct_ready.contains(PollFlags::HUP));

        Err(Cannot::Screenless)
      },
    );

    assert_eq!(opened, 1);

    let Ok(()) = assert_both_startup_and_cleanup_failures(ended);
    let direct_closed = wake_flags(&direct.waiting, &Timespec::default())?;
    let feed_closed = wake_flags(&feed.waiting, &Timespec::default())?;
    assert!(direct_closed.contains(PollFlags::HUP));
    assert!(feed_closed.contains(PollFlags::HUP));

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
      &mut LocalThreads,
      move |work, _, _, stopped| {
        assert_eq!(work, Work::Read);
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
    worker.asking.try_send(Work::Switch(9))?;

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

    wait_for_layers(&worker)?;
    let Ok(fresh) = worker.observed(&mut latch::LocalWakeups);
    let closed = fresh.ok_or("missing coalesced panel observation")?;
    let Ok(up) = panels::on_screen(&closed.layers, None);
    let Ok(clocked) = Panels::handle(Panels::default(), PanelEvent::Shown(up));
    assert_eq!(clocked.state.lit(Panel::Calendar), Ok(Lit::No));

    let Ok(()) = worker.refresh();
    wait_for_layers(&worker)?;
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
    let mut watched = [PollFd::from_borrowed_fd(fd, PollFlags::IN)];
    let timeout = Timespec {
      tv_sec: 2,
      tv_nsec: 0,
    };

    match poll(&mut watched, Some(&timeout)) {
      Ok(1) => Ok(()),
      Ok(_) => Err(Box::from("panel observation did not wake the bar")),
      Err(fault) => Err(Box::from(fault)),
    }
  }

  #[test]
  fn a_burst_during_an_observation_requests_one_follow_up() {
    let Ok(initial) = State::initial_transition(&(), None);
    assert_eq!(initial.effects, [Work::Read]);

    let Ok(first) = State::transition(initial.state, Request::Refresh);
    let Ok(second) = State::transition(first.state, Request::Refresh);
    assert!(first.effects.is_empty());
    assert!(second.effects.is_empty());

    let Ok(checked) = State::transition(second.state, Request::Answered);
    assert_eq!(checked.effects, [Work::Read]);
    let Ok(settled) = State::transition(checked.state, Request::Answered);
    assert_eq!(settled.state, State::Idle);
    assert!(settled.effects.is_empty());
  }

  #[test]
  fn an_older_reply_cannot_overwrite_the_latest_tap() -> Result<(), Box<dyn std::error::Error>> {
    let pipe = latch::LocalWakeups::run(latch::pipe())?;
    let (asking, jobs) = sync_channel(1);
    let (replies, answers) = sync_channel(2);
    let mut worker = Worker {
      state: State::Reading,
      asking,
      answers,
      waking: WorkspaceWake::Direct,
      source: WorkspaceSource::Direct,
    };
    let Ok(()) = worker.switch(2);
    let Ok(()) = worker.switch(9);
    let Ok(()) = worker.refresh();

    deliver(Reply::Focus(None), &replies, &pipe.saying)?;
    deliver(Reply::Workspaces(Some(Vec::new())), &replies, &pipe.saying)?;
    let Ok(superseded) = worker.observed(&pipe.waiting, None, &mut latch::LocalWakeups);
    assert_eq!(superseded.front, FocusUpdate::Unchanged);
    assert!(superseded.workspaces.is_none());
    assert_eq!(jobs.try_recv(), Ok(Work::Switch(9)));

    let front = Workspace {
      id: 9,
      named: "9".to_owned(),
      windows: Some(0),
    };
    deliver(Reply::Focus(Some(front.clone())), &replies, &pipe.saying)?;
    let Ok(focused) = worker.observed(&pipe.waiting, None, &mut latch::LocalWakeups);
    assert_eq!(focused.front, FocusUpdate::Workspace(front));
    assert!(
      focused.workspaces.is_none(),
      "focus arrives before the trailing snapshot"
    );

    Ok(())
  }
}
