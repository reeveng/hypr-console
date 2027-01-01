//! One compositor subscription and one capture in flight for workspace clients.

use console_operating_system::unix_stream::LocalSocket;
use console_operating_system_descriptors::{IoCondition, classify_io};
use console_operating_system_waiting::clock::Instant;
use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, Write};
use std::ops::ControlFlow;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use console_compositor::socket::{self, Socket};
use console_compositor::workspace_snapshot::{self, Provider, Snapshot};
use console_operating_system_workers::{LatestValue, WorkerStopped};
use console_core_effect_hosted::reconnect::{Round, Wait, reconnect};
use console_core_effect_hosted::{Cause, Clock, Defect, Exit, LiveClock, acquire_release};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Queue, Service,
};
use console_core_time::monotonic_time;
use console_operating_system::latch;
use console_operating_system_descriptors::{Conditions, Readiness, WatchSource, wait_sources};
use console_operating_system_waiting::clock::SystemMonotonicClock;

use crate::ipc::Workspace;

use console_compositor::native::{Shell, WorkspaceUpdate};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Ticket {
  generation: u64,
  operation: u64,
}

#[derive(Debug, Default, PartialEq)]
enum Phase {
  #[default]
  Offline,
  Exhausted,
  Opening,
  Waiting,
  Fetching {
    ticket: Ticket,
    changed: Modification,
  },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Modification {
  Yes,
  No,
}

#[derive(Default)]
struct State {
  phase: Phase,
  generation: u64,
  revision: u64,
  operation: u64,
}

enum Request {
  Retry,
  Subscribed,
  Modified,
  Captured(Ticket, Snapshot),
  CaptureFailed(Ticket),
  Lost,
}

#[derive(Debug, PartialEq)]
enum Effect {
  Connect,
  Capture(Ticket),
  Publish(Workspace),
  Reconnect,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Connect | Self::Capture(_) | Self::Reconnect => &[Service::Compositor],
      Self::Publish(_) => &[Service::Events],
    })
  }
}

struct Source;

impl State {
  fn fetch(&mut self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    self.operation = match self.operation.checked_add(1) {
      Some(operation) => operation,
      None => return self.exhausted(effects),
    };
    let ticket = Ticket {
      generation: self.generation,
      operation: self.operation,
    };
    self.phase = Phase::Fetching {
      ticket,
      changed: Modification::No,
    };

    effects.offer(Effect::Capture(ticket))
  }
}

#[doc = "Owner = workspace source and its single pending capture"]
#[doc = "Lifetime = 1 capture ticket through reply or disconnection"]
#[doc = "Cost = 2 effects per request"]
#[doc = "Failure = Publish stale on loss and retire the source on counter exhaustion"]
#[doc = "Recovery = Reconnect with a new generation after capture failure"]
#[doc = "Late events = Match both generation and operation before publishing"]
#[doc = "Authorize Initialize by events host -> none"]
#[doc = "Authorize CaptureFailed by capture worker -> Publish, Reconnect"]
#[doc = "Authorize Captured by capture worker -> Publish, Capture"]
#[doc = "Authorize Lost by transport -> Publish"]
#[doc = "Authorize Modified by workspace feed -> Capture, Publish"]
#[doc = "Authorize Retry by reconnect driver -> Connect"]
#[doc = "Authorize Subscribed by compositor connection -> Capture, Publish"]
impl MultiEffectMachine for Source {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _: &(),
    _: Option<State>,
    _: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    Ok(State::default())
  }

  fn handle(
    state: State,
    request: Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    state.advance(request, effects)
  }
}

impl State {
  fn advance(
    mut self,
    request: Request,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<Self, Never> {
    let Ok(()) = match (&self.phase, request) {
      (Phase::Offline, Request::Retry) => {
        self.phase = Phase::Opening;
        effects.offer(Effect::Connect)
      }
      (Phase::Opening, Request::Subscribed) => self.begin_capture(effects),
      (Phase::Opening | Phase::Waiting | Phase::Fetching { .. }, Request::Lost) => {
        self.lost(effects)
      }
      (Phase::Waiting | Phase::Fetching { .. }, event) => self.connected(event, effects),
      (Phase::Exhausted | Phase::Offline | Phase::Opening, _) => Ok(()),
    };
    Ok(self)
  }

  fn begin_capture(&mut self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    self.generation = match self.generation.checked_add(1) {
      Some(generation) => generation,
      None => return self.exhausted(effects),
    };
    self.revision = 0;
    self.fetch(effects)
  }

  fn connected(
    &mut self,
    request: Request,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    match (&mut self.phase, request) {
      (Phase::Waiting, Request::Modified) => self.fetch(effects),
      (Phase::Fetching { changed, .. }, Request::Modified) => {
        *changed = Modification::Yes;
        Ok(())
      }
      (Phase::Fetching { ticket, changed }, Request::Captured(receipt, snapshot)) => {
        let pending = (*ticket, *changed);
        self.complete(receipt, pending, snapshot, effects)
      }
      (Phase::Fetching { ticket, .. }, Request::CaptureFailed(receipt)) => {
        let order = (*ticket).cmp(&receipt);
        self.failed(order, effects)
      }
      (_, _) => Ok(()),
    }
  }

  fn complete(
    &mut self,
    ticket: Ticket,
    (expected, changed): (Ticket, Modification),
    snapshot: Snapshot,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    match ticket.cmp(&expected) {
      Ordering::Equal => self.captured(snapshot, changed, effects),
      Ordering::Less | Ordering::Greater => Ok(()),
    }
  }

  fn failed(
    &mut self,
    order: Ordering,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    match order {
      Ordering::Equal => {
        let Ok(()) = self.lost(effects);
        effects.offer(Effect::Reconnect)
      }
      Ordering::Less | Ordering::Greater => Ok(()),
    }
  }

  fn captured(
    &mut self,
    snapshot: Snapshot,
    changed: Modification,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    self.phase = Phase::Waiting;
    self.revision = match self.revision.checked_add(1) {
      Some(revision) => revision,
      None => return self.exhausted(effects),
    };
    let Ok(()) = effects.offer(Effect::Publish(Workspace::Fresh {
      generation: self.generation,
      revision: self.revision,
      snapshot,
    }));

    match changed {
      Modification::Yes => self.fetch(effects),
      Modification::No => Ok(()),
    }
  }

  fn exhausted(&mut self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    self.phase = Phase::Exhausted;
    effects.offer(Effect::Publish(Workspace::Stale))
  }

  fn lost(&mut self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    self.phase = Phase::Offline;

    effects.offer(Effect::Publish(Workspace::Stale))
  }
}

struct Capture {
  at: Provider,
  ticket: Ticket,
}

struct Captured {
  ticket: Ticket,
  result: Result<(Snapshot, Option<Shell>), workspace_snapshot::Error>,
}

impl Captured {
  fn request(self) -> Result<(Request, Option<Shell>), Never> {
    Ok(match self.result {
      Ok((snapshot, shell)) => (Request::Captured(self.ticket, snapshot), shell),
      Err(fault) => {
        console_core_logging::debug!("capturing workspace snapshot: {fault}");
        (Request::CaptureFailed(self.ticket), None)
      }
    })
  }
}

pub(crate) struct Subscription {
  pub(crate) updates: Receiver<Published>,
}

pub(crate) struct Published {
  pub(crate) shell: Option<Shell>,
  pub(crate) payload: String,
  pub(crate) fresh_at: Option<Instant>,
}

struct Work {
  captured: Receiver<Captured>,
  ready: OwnedFd,
  worker: LatestValue<Capture>,
}

struct Driver {
  state: State,
  effects: Queue<Effect>,
  work: Work,
  updates: SyncSender<Published>,
  wake: File,
  stopping: OwnedFd,
}

impl Subscription {
  pub(crate) fn start(
    wake: File,
  ) -> Result<(Self, crate::sources::Worker), Box<dyn std::error::Error>> {
    let (tell, updates) = sync_channel(4);
    let stop = latch::LocalWakeups::run(latch::pipe())?;
    let work = Work::start()?;
    let Ok(mut effects) = Queue::with_capacity(2);
    let Ok(state) = Source::initialize(&(), None, &mut effects);
    let driver = Driver {
      state,
      effects,
      work,
      updates: tell,
      wake,
      stopping: stop.waiting,
    };
    let Ok(clock) = LiveClock::started();
    let Ok(running) = crate::sources::Worker::new(stop.saying, move || {
      let Ok(resource) = acquire_release(
        |_: &mut ()| Ok(driver),
        |held: Driver, _exit: &Exit<(), crate::ipc::Error>| held.work.close(),
      );
      let ended = resource.scoped(&mut (), |_, source| source.run(&clock));

      match ended {
        Exit::Success(()) => Exit::Success(()),
        Exit::Failure(cause) => {
          let Ok(mapped) = cause.map_error(io::Error::other);

          Exit::Failure(mapped)
        }
      }
    });

    Ok((Self { updates }, running))
  }
}

impl Work {
  fn close(self) -> Result<(), crate::ipc::Error> {
    let Self {
      captured,
      ready,
      worker,
    } = self;
    drop(captured);
    let finished = worker
      .close()
      .map_err(|_failed| io::Error::other("workspace snapshot capture worker failed"));
    drop(ready);

    finished.map_err(crate::ipc::Error::from)
  }

  fn start() -> io::Result<Self> {
    let ready = latch::LocalWakeups::run(latch::pipe())?;
    let (tell, captured) = sync_channel(2);
    let mut wake = ready.saying;
    let worker = console_operating_system_workers::HostWorkers::run(LatestValue::start(
      "workspace snapshot capture".to_owned(),
      move |task: Capture| {
        let result = console_compositor::LocalCompositor::run(task.at.capture());

        match tell.send(Captured {
          ticket: task.ticket,
          result,
        }) {
          Ok(()) => {
            let _notified_or_already_pending = wake.write(&[1]);
          }
          Err(_source_has_ended) => return Ok(()),
        }

        Ok(())
      },
    ))?;

    Ok(Self {
      captured,
      worker,
      ready: ready.waiting,
    })
  }

  fn request(&mut self, at: &Provider, ticket: Ticket) -> io::Result<()> {
    self
      .worker
      .submit(Capture {
        at: at.clone(),
        ticket,
      })
      .map_err(|WorkerStopped| io::Error::from(io::ErrorKind::BrokenPipe))
  }
}

type Failure = Box<dyn std::error::Error>;

enum Turn {
  Continue,
  Retry,
  Stop,
}

impl Driver {
  #[must_use]
  fn run(&mut self, clock: &impl Clock) -> Exit<(), crate::ipc::Error> {
    let subscription = reconnect(
      |worker: &mut Self| match worker.round() {
        Ok(Round::Another) => ControlFlow::Continue(()),
        Ok(Round::Finished) => ControlFlow::Break(Exit::Success(())),
      },
      || clock.elapsed(),
      |worker, gap| {
        let Ok(next) = worker.retry_after(gap);
        next
      },
    );

    match console_core_effect_hosted::portable::Effect::run(subscription, self) {
      Ok(exit) => exit,
      Err(error) => Exit::Failure(Cause::Die(Defect::Iteration(error))),
    }
  }

  fn retry_after(
    &self,
    gap: console_core_time::Duration,
  ) -> Result<ControlFlow<Exit<(), crate::ipc::Error>>, Never> {
    Ok(match crate::ipc::wait_for_stop(&self.stopping, gap) {
      Ok(Wait::Elapsed) => ControlFlow::Continue(()),
      Ok(Wait::Interrupted) => ControlFlow::Break(Exit::Failure(Cause::Interrupt)),
      Err(fault) => ControlFlow::Break(Exit::Failure(Cause::Fail(fault))),
    })
  }

  fn round(&mut self) -> Result<Round, Never> {
    let mut stop = [WatchSource::from((&self.stopping, Conditions::READABLE))];
    let immediately = console_core_time::Duration::new(0, 0);

    match wait_sources(&mut stop, Some(&immediately)) {
      Ok(0) => {}
      Ok(_stopped) => return Ok(Round::Finished),
      Err(_stop_descriptor_failed) => return Ok(Round::Finished),
    }

    Self::round_continued(self)
  }

  fn round_continued(&mut self) -> Result<Round, Never> {
    let ended = self.listen();

    match ended {
      Ok(Round::Finished) => return Ok(Round::Finished),
      Ok(Round::Another) => {}
      Err(fault) => console_core_logging::debug!("workspace snapshot source: {fault}"),
    }

    Ok(match self.run_effects(Request::Lost, None) {
      Ok(_no_new_connection) => Round::Another,
      Err(_cannot_report_the_loss) => Round::Finished,
    })
  }

  fn listen(&mut self) -> Result<Round, Failure> {
    let opened = self.run_effects(Request::Retry, None)?;
    Self::listen_continued(self, opened)
  }

  fn listen_continued(&mut self, opened: Option<UnixStream>) -> Result<Round, Failure> {
    let stream = opened.ok_or("missing connection")?;
    let at = console_compositor::LocalCompositor::run(Provider::session())?;
    match at.initial() {
      Ok(WorkspaceUpdate::Modified) => {
        let _connected = self.run_effects(Request::Subscribed, Some(&at))?;
      }
      Ok(WorkspaceUpdate::Pending | WorkspaceUpdate::Disconnected) => {}
    }

    self.subscribed(stream, &at)
  }

  fn subscribed(&mut self, stream: UnixStream, at: &Provider) -> Result<Round, Failure> {
    let listened = iterate(
      (self, stream, Vec::new()),
      |(driver, mut stream_2, mut frame)| {
        Ok(match driver.turn(&mut stream_2, &mut frame, at) {
          Ok(Turn::Continue) => Step::Again((driver, stream_2, frame)),
          Ok(Turn::Retry) => Step::Halt(Ok(Round::Another)),
          Ok(Turn::Stop) => Step::Halt(Ok(Round::Finished)),
          Err(fault) => Step::Halt(Err(fault)),
        })
      },
    );

    listened.map_err(|Endless| Failure::from(Endless))?
  }

  fn turn(
    &mut self,
    stream: &mut UnixStream,
    frame: &mut Vec<u8>,
    at: &Provider,
  ) -> Result<Turn, Failure> {
    let mut sockets = [
      WatchSource::from((&self.stopping, Conditions::READABLE)),
      WatchSource::from((&*stream, Conditions::READABLE)),
      WatchSource::from((&self.work.ready, Conditions::READABLE)),
    ];

    let admission = console_core_time::Duration::from_secs(2);
    let timeout = match self.state.phase {
      Phase::Opening => Some(&admission),
      Phase::Waiting | Phase::Fetching { .. } => None,
      Phase::Offline | Phase::Exhausted => return Ok(Turn::Stop),
    };
    match classify_io(wait_sources(&mut sockets, timeout)) {
      Ok(0) => return Ok(Turn::Retry),
      Ok(_ready) => {}
      Err((IoCondition::Interrupted, _interrupted)) => return Ok(Turn::Continue),
      Err((_condition, error)) => return Err(Failure::from(error)),
    }

    let [stop, events, ready] = sockets.map(|fd| fd.observed);

    self.on_ready(stream, frame, at, [stop, events, ready])
  }

  fn on_ready(
    &mut self,
    stream: &mut UnixStream,
    frame: &mut Vec<u8>,
    at: &Provider,
    [stop, events, ready]: [Conditions; 3],
  ) -> Result<Turn, Failure> {
    match Readiness::from(stop) {
      Readiness::Idle => {}
      Readiness::Ready(_) => return Ok(Turn::Stop),
    }

    match Readiness::from(
      events & (Conditions::CLOSED | Conditions::FAILED | Conditions::INVALID),
    ) {
      Readiness::Idle => {}
      Readiness::Ready(_) => return Ok(Turn::Retry),
    }

    self.process_stream(stream, frame, at, (events, ready))
  }

  fn process_stream(
    &mut self,
    stream: &mut UnixStream,
    frame: &mut Vec<u8>,
    at: &Provider,
    (events, ready): (Conditions, Conditions),
  ) -> Result<Turn, Failure> {
    let next = match Readiness::from(events & Conditions::READABLE) {
      Readiness::Idle => Turn::Continue,
      Readiness::Ready(_) => self.read_changes(stream, frame, at)?,
    };

    match next {
      Turn::Continue => self.turn_continue(at, ready),
      Turn::Stop | Turn::Retry => Ok(next),
    }
  }

  fn turn_continue(&mut self, at: &Provider, ready: Conditions) -> Result<Turn, Failure> {
    match Readiness::from(ready) {
      Readiness::Idle => {}
      Readiness::Ready(_) => self.finish_captures(at)?,
    }

    Ok(Turn::Continue)
  }

  fn read_changes(
    &mut self,
    stream: &UnixStream,
    frame: &mut Vec<u8>,
    at: &Provider,
  ) -> Result<Turn, Failure> {
    let request = match at.update(stream, frame)? {
      WorkspaceUpdate::Disconnected => return Ok(Turn::Retry),
      WorkspaceUpdate::Pending => return Ok(Turn::Continue),
      WorkspaceUpdate::Modified => match self.state.phase {
        Phase::Opening => Request::Subscribed,
        Phase::Waiting | Phase::Fetching { .. } => Request::Modified,
        Phase::Exhausted | Phase::Offline => return Ok(Turn::Stop),
      },
    };
    let _connected = self.run_effects(request, Some(at))?;
    Ok(Turn::Continue)
  }

  fn finish_captures(&mut self, at: &Provider) -> Result<(), Failure> {
    let Ok(()) = latch::LocalWakeups::run(latch::drain(&self.work.ready));

    for _result in 0..2 {
      let completed = match self.work.captured.try_recv() {
        Ok(completed) => completed,
        Err(std::sync::mpsc::TryRecvError::Empty) => break,
        Err(fault @ std::sync::mpsc::TryRecvError::Disconnected) => {
          return Err(Failure::from(fault));
        }
      };
      let Ok((request, shell)) = completed.request();
      let _no_new_connection = self.apply(request, Some(at), shell)?;
    }

    Ok(())
  }

  fn run_effects(
    &mut self,
    request: Request,
    at: Option<&Provider>,
  ) -> Result<Option<UnixStream>, Box<dyn std::error::Error>> {
    self.apply(request, at, None)
  }

  fn apply(
    &mut self,
    request: Request,
    at: Option<&Provider>,
    shell: Option<Shell>,
  ) -> Result<Option<UnixStream>, Failure> {
    let Ok(state) = Source::handle(std::mem::take(&mut self.state), request, &mut self.effects);
    self.state = state;
    let Ok(effects) = self.effects.drain();
    let mut connected = None;
    let mut output = Output {
      shell,
      work: &mut self.work,
      at,
      updates: &self.updates,
      wake: &mut self.wake,
    };

    for effect in effects {
      output.perform(effect, &mut connected)?;
    }

    match self.state.phase {
      Phase::Exhausted => Err(Failure::from("workspace identity exhausted")),
      Phase::Offline | Phase::Opening | Phase::Waiting | Phase::Fetching { .. } => Ok(connected),
    }
  }

  fn run_connect() -> Result<UnixStream, Box<dyn std::error::Error>> {
    let path = console_compositor::LocalCompositor::run(socket::socket(Socket::Events))?;
    let stream = console_operating_system::Effect::run(
      console_operating_system::unix_stream::connect(&path),
      &mut LocalSocket,
    )?;
    stream.set_nonblocking(true)?;
    Ok(stream)
  }
}

struct Output<'a> {
  shell: Option<Shell>,
  work: &'a mut Work,
  at: Option<&'a Provider>,
  updates: &'a SyncSender<Published>,
  wake: &'a mut File,
}

impl Output<'_> {
  fn perform(
    &mut self,
    effect: Effect,
    connected: &mut Option<UnixStream>,
  ) -> Result<(), Failure> {
    match effect {
      Effect::Connect => {
        let stream = Driver::run_connect()?;
        *connected = Some(stream);
        Ok(())
      }
      Effect::Capture(ticket) => self.capture(ticket),
      Effect::Publish(workspace) => {
        publish(self.updates, self.wake, workspace, self.shell.take())
      }
      Effect::Reconnect => Err(Failure::from("a workspace capture failed")),
    }
  }

  fn capture(&mut self, ticket: Ticket) -> Result<(), Failure> {
    let at = self.at.ok_or("missing compositor request socket")?;
    self.work.request(at, ticket).map_err(Failure::from)
  }
}

fn publish(
  updates: &SyncSender<Published>,
  wake: &mut File,
  workspace: Workspace,
  shell: Option<Shell>,
) -> Result<(), Failure> {
  let fresh_at = match workspace {
    Workspace::Stale => None,
    Workspace::Fresh { .. } => {
      let Ok(now) = SystemMonotonicClock::run(monotonic_time());
      Some(now)
    }
  };
  let payload = serde_json::to_string(&workspace)?;
  updates.send(Published {
    payload,
    fresh_at,
    shell: fresh_at.and(shell),
  })?;

  match wake.write(&[1]) {
    Ok(_notified) => Ok(()),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(Failure::from(fault)),
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[must_use]
  fn sample() -> Result<Snapshot, Never> {
    Ok(Snapshot {
      focused: None,
      layers: Vec::new(),
      front: None,
      workspaces: Vec::new(),
      clients: Vec::new(),
      monitors: Vec::new(),
    })
  }

  #[test]
  fn exhausted_counters_retire_the_source_without_reusing_an_identity() {
    let ticket = Ticket {
      generation: 1,
      operation: 1,
    };
    let Ok(snapshot) = sample();
    let fetching = Phase::Fetching {
      ticket,
      changed: Modification::No,
    };

    for (state, request) in [
      (
        State {
          phase: Phase::Opening,
          generation: u64::MAX,
          ..State::default()
        },
        Request::Subscribed,
      ),
      (
        State {
          phase: Phase::Waiting,
          operation: u64::MAX,
          ..State::default()
        },
        Request::Modified,
      ),
      (
        State {
          phase: fetching,
          revision: u64::MAX,
          ..State::default()
        },
        Request::Captured(ticket, snapshot),
      ),
    ] {
      let Ok(retired) = Source::transition(state, request);
      assert_eq!(retired.effects, [Effect::Publish(Workspace::Stale)]);
      assert_eq!(retired.state.phase, Phase::Exhausted);
      let Ok(late) = Source::transition(retired.state, Request::Retry);
      assert!(late.effects.is_empty());
    }
  }

  #[test]
  fn only_the_current_generation_can_publish_after_reconnect() {
    let Ok(snapshot) = sample();
    let Ok(initial) = Source::initial_transition(&(), None);
    let Ok(opening) = Source::transition(initial.state, Request::Retry);
    assert_eq!(opening.effects, [Effect::Connect]);
    let Ok(first) = Source::transition(opening.state, Request::Subscribed);
    let first_id = Ticket {
      generation: 1,
      operation: 1,
    };
    assert_eq!(first.effects, [Effect::Capture(first_id)]);
    let Ok(lost) = Source::transition(first.state, Request::Lost);
    assert_eq!(lost.effects, [Effect::Publish(Workspace::Stale)]);

    let Ok(reopening) = Source::transition(lost.state, Request::Retry);
    let Ok(second) = Source::transition(reopening.state, Request::Subscribed);
    let second_id = Ticket {
      generation: 2,
      operation: 2,
    };
    assert_eq!(second.effects, [Effect::Capture(second_id)]);
    let Ok(too_late) =
      Source::transition(second.state, Request::Captured(first_id, snapshot.clone()));
    assert!(too_late.effects.is_empty());
    let Ok(old_fault) = Source::transition(too_late.state, Request::CaptureFailed(first_id));
    assert!(old_fault.effects.is_empty());

    let Ok(ready) = Source::transition(
      old_fault.state,
      Request::Captured(second_id, snapshot.clone()),
    );
    assert_eq!(
      ready.effects,
      [Effect::Publish(Workspace::Fresh {
        generation: 2,
        revision: 1,
        snapshot: snapshot.clone()
      })]
    );
  }

  #[test]
  fn an_active_capture_failure_marks_the_snapshot_stale_before_reconnecting() {
    let Ok(initial) = Source::initial_transition(&(), None);
    let Ok(opening) = Source::transition(initial.state, Request::Retry);
    let Ok(active) = Source::transition(opening.state, Request::Subscribed);
    let ticket = Ticket {
      generation: 1,
      operation: 1,
    };
    assert_eq!(active.effects, [Effect::Capture(ticket)]);
    let Ok(failed) = Source::transition(active.state, Request::CaptureFailed(ticket));
    assert_eq!(failed.state.phase, Phase::Offline);
    assert_eq!(
      failed.effects,
      [Effect::Publish(Workspace::Stale), Effect::Reconnect]
    );
    let Ok(retry) = Source::transition(failed.state, Request::Retry);
    assert_eq!(retry.state.phase, Phase::Opening);
    assert_eq!(retry.effects, [Effect::Connect]);
  }

  #[test]
  fn changes_during_capture_request_one_more_capture() {
    let Ok(snapshot) = sample();
    let Ok(initial) = Source::initial_transition(&(), None);
    let Ok(opening) = Source::transition(initial.state, Request::Retry);
    let Ok(first) = Source::transition(opening.state, Request::Subscribed);
    let Ok(changed) = Source::transition(first.state, Request::Modified);
    let Ok(changed_again) = Source::transition(changed.state, Request::Modified);
    assert!(matches!(
      (changed.effects.len(), changed_again.effects.len()),
      (0, 0)
    ));
    let first_id = Ticket {
      generation: 1,
      operation: 1,
    };
    let Ok(ready) = Source::transition(
      changed_again.state,
      Request::Captured(first_id, snapshot.clone()),
    );
    assert_eq!(
      ready.effects,
      [
        Effect::Publish(Workspace::Fresh {
          generation: 1,
          revision: 1,
          snapshot: snapshot.clone()
        }),
        Effect::Capture(Ticket {
          generation: 1,
          operation: 2
        })
      ]
    );
  }
}
