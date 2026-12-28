//! One compositor subscription and one capture in flight for workspace clients.

use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system::unix_stream::LocalSocket;
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, Read, Write};
use std::ops::ControlFlow;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Instant;

use console_compositor::socket::{self, Socket};
use console_compositor::workspace_snapshot::{self, QueryPlan, Snapshot};
use console_concurrency::{LatestValue, WorkerStopped};
use console_core_effect::{Cause, Clock, Exit, LiveClock, acquire_release};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_core_reconnect::{Round, Wait, retry_with};
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service};
use console_core_time::monotonic_time;
use console_operating_system::latch;
use console_operating_system_descriptors::{Conditions, Readiness, WatchSource, wait_sources};
use console_waiting::clock::SystemMonotonicClock;

use crate::ipc::Workspace;

const INPUT_BYTES: u64 = 16 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Ticket {
  generation: u64,
  operation: u64,
}

#[derive(Debug, Default, PartialEq)]
enum Phase {
  #[default]
  Offline,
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
  fn fetch(&mut self, effects: &mut Queue<Effect>) -> Result<(), Never> {
    self.operation = self.operation.within_limits_add(1);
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

impl Machine for Source {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<State>, _: &mut Queue<Effect>) -> Result<State, Never> {
    Ok(State::default())
  }

  fn handle(state: State, request: Request, effects: &mut Queue<Effect>) -> Result<State, Never> {
    state.advance(request, effects)
  }
}

impl State {
  fn advance(mut self, request: Request, effects: &mut Queue<Effect>) -> Result<Self, Never> {
    match (&mut self.phase, request) {
      (Phase::Offline, Request::Retry) => {
        self.phase = Phase::Opening;
        let Ok(()) = effects.offer(Effect::Connect);
      }
      (Phase::Opening, Request::Subscribed) => {
        self.generation = self.generation.within_limits_add(1);
        self.revision = 0;
        let Ok(()) = self.fetch(effects);
      }
      (Phase::Waiting, Request::Modified) => {
        let Ok(()) = self.fetch(effects);
      }
      (Phase::Fetching { changed, .. }, Request::Modified) => *changed = Modification::Yes,
      (Phase::Fetching { ticket, changed }, Request::Captured(receipt, snapshot)) => {
        let current = (*ticket == receipt).then_some(*changed);

        match current {
          Some(changed_2) => {
            let Ok(()) = self.captured(snapshot, changed_2, effects);
          }
          None => {}
        }
      }
      (Phase::Fetching { ticket, .. }, Request::CaptureFailed(receipt)) => {
        match (*ticket).cmp(&receipt) {
          Ordering::Equal => {
            let Ok(()) = self.lost(effects);
            let Ok(()) = effects.offer(Effect::Reconnect);
          }
          Ordering::Less | Ordering::Greater => {}
        }
      }
      (Phase::Opening | Phase::Waiting | Phase::Fetching { .. }, Request::Lost) => {
        let Ok(()) = self.lost(effects);
      }
      (_, _) => {}
    }

    Ok(self)
  }

  fn captured(
    &mut self,
    snapshot: Snapshot,
    changed: Modification,
    effects: &mut Queue<Effect>,
  ) -> Result<(), Never> {
    self.phase = Phase::Waiting;
    self.revision = self.revision.within_limits_add(1);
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

  fn lost(&mut self, effects: &mut Queue<Effect>) -> Result<(), Never> {
    self.phase = Phase::Offline;

    effects.offer(Effect::Publish(Workspace::Stale))
  }
}

struct Capture {
  at: PathBuf,
  ticket: Ticket,
}

struct Captured {
  ticket: Ticket,
  result: Result<Snapshot, workspace_snapshot::Error>,
}

pub(crate) struct Subscription {
  pub(crate) updates: Receiver<Published>,
}

pub(crate) struct Published {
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
    let worker = console_concurrency::HostWorkers::run(LatestValue::start(
      "workspace snapshot capture".to_owned(),
      move |task: Capture| {
        let result = console_compositor::LocalCompositor::run(workspace_snapshot::capture_at(
          &task.at,
          QueryPlan::Batch,
        ))
        .map(|(snapshot, _timing)| snapshot);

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

  fn request(&mut self, at: &Path, ticket: Ticket) -> io::Result<()> {
    self
      .worker
      .submit(Capture {
        at: at.to_path_buf(),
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
    let Ok(ended) = retry_with(
      self,
      |worker| match worker.round() {
        Ok(Round::Another) => ControlFlow::Continue(()),
        Ok(Round::Finished) => ControlFlow::Break(Ok(())),
      },
      || clock.elapsed(),
      |worker, gap| match crate::ipc::wait_for_stop(&worker.stopping, gap) {
        Ok(Wait::Elapsed) => ControlFlow::Continue(()),
        Ok(Wait::Interrupted) => ControlFlow::Break(Err(Cause::Interrupt)),
        Err(fault) => ControlFlow::Break(Err(Cause::Fail(fault))),
      },
    );

    match ended {
      Some(Err(cause)) => Exit::Failure(cause),
      Some(Ok(())) | None => Exit::Success(()),
    }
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
    let Ok(native) =
      socket::Connection::native_control(&mut console_compositor::LocalCompositor::default());
    let at = match native {
      Some(endpoint) => endpoint,
      None => console_compositor::LocalCompositor::run(socket::socket(Socket::Requests))?,
    };
    let _no_new_connection = self.run_effects(Request::Subscribed, Some(&at))?;

    self.subscribed(stream, &at)
  }

  fn subscribed(&mut self, stream: UnixStream, at: &Path) -> Result<Round, Failure> {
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
    at: &Path,
  ) -> Result<Turn, Failure> {
    let mut sockets = [
      WatchSource::from((&self.stopping, Conditions::READABLE)),
      WatchSource::from((&*stream, Conditions::READABLE)),
      WatchSource::from((&self.work.ready, Conditions::READABLE)),
    ];

    match classify_io(wait_sources(&mut sockets, None)) {
      Ok(_ready) => {}
      Err((IoCondition::Interrupted, _interrupted)) => return Ok(Turn::Continue),
      Err((_condition, error)) => return Err(Failure::from(error)),
    }

    let [stop, events, ready] = sockets.map(|fd| fd.observed);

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

    match Readiness::from(events & Conditions::READABLE) {
      Readiness::Idle => {}
      Readiness::Ready(_) => {
        let changed = self.read_changes(stream, frame, at)?;

        match changed {
          Turn::Continue => {}
          Turn::Retry => return Ok(Turn::Retry),
          Turn::Stop => return Ok(Turn::Stop),
        }
      }
    }

    self.turn_continue(at, ready)
  }

  fn turn_continue(&mut self, at: &Path, ready: Conditions) -> Result<Turn, Failure> {
    match Readiness::from(ready) {
      Readiness::Idle => {}
      Readiness::Ready(_) => self.finish_captures(at)?,
    }

    Ok(Turn::Continue)
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the driver switched this stream to nonblocking before registering it"
    )
  )]
  fn read_changes(
    &mut self,
    stream: &mut UnixStream,
    frame: &mut Vec<u8>,
    at: &Path,
  ) -> Result<Turn, Failure> {
    let mut buffer = [0_u8; 8192];
    let observed = match stream.read(&mut buffer) {
      Ok(0) => return Ok(Turn::Retry),
      Ok(bytes) => buffer.get(..bytes).ok_or("read beyond buffer")?,
      Err(fault) => {
        let kind = fault.kind();

        let retry = matches!(kind, io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock);

        return retry
          .then_some(Turn::Continue)
          .ok_or_else(|| Failure::from(fault));
      }
    };
    let update = Self::read_changes_for_update(frame, at, observed)?;

    self.read_update(at, update)
  }

  fn read_changes_for_update(
    frame: &mut Vec<u8>,
    at: &Path,
    observed: &[u8],
  ) -> Result<Modification, Failure> {
    Ok(match at.extension().and_then(std::ffi::OsStr::to_str) {
      Some("control") => Modification::Yes,
      Some(_) | None => changed(frame, observed)?,
    })
  }

  fn read_update(&mut self, at: &Path, update: Modification) -> Result<Turn, Failure> {
    match update {
      Modification::Yes => {
        let _no_new_connection = self.run_effects(Request::Modified, Some(at))?;
      }
      Modification::No => {}
    }

    Ok(Turn::Continue)
  }

  fn finish_captures(&mut self, at: &Path) -> Result<(), Failure> {
    let Ok(()) = latch::LocalWakeups::run(latch::drain(&self.work.ready));

    for _result in 0..2 {
      let completed = match self.work.captured.try_recv() {
        Ok(completed) => completed,
        Err(std::sync::mpsc::TryRecvError::Empty) => break,
        Err(fault @ std::sync::mpsc::TryRecvError::Disconnected) => {
          return Err(Failure::from(fault));
        }
      };
      let request = match completed.result {
        Ok(snapshot) => Request::Captured(completed.ticket, snapshot),
        Err(fault) => {
          console_core_logging::debug!("capturing workspace snapshot: {fault}");

          Request::CaptureFailed(completed.ticket)
        }
      };
      let _no_new_connection = self.run_effects(request, Some(at))?;
    }

    Ok(())
  }

  fn run_effects(
    &mut self,
    request: Request,
    at: Option<&Path>,
  ) -> Result<Option<UnixStream>, Box<dyn std::error::Error>> {
    let Ok(state) = Source::handle(std::mem::take(&mut self.state), request, &mut self.effects);
    self.state = state;
    let Ok(effects) = self.effects.drain();
    let mut connected = None;

    for effect in effects {
      match effect {
        Effect::Connect => {
          let stream = Self::run_connect()?;
          connected = Some(stream);
        }
        Effect::Capture(ticket) => {
          let at_2 = at.ok_or("missing compositor request socket")?;
          self.work.request(at_2, ticket)?;
        }
        Effect::Publish(workspace) => {
          publish(&self.updates, &mut self.wake, workspace)?;
        }
        Effect::Reconnect => return Err(Failure::from("a workspace capture failed")),
      }
    }

    Ok(connected)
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

fn publish(
  updates: &SyncSender<Published>,
  wake: &mut File,
  workspace: Workspace,
) -> Result<(), Failure> {
  let fresh_at = match workspace {
    Workspace::Stale => None,
    Workspace::Fresh { .. } => {
      let Ok(now) = SystemMonotonicClock::run(monotonic_time());
      Some(now)
    }
  };
  let payload = serde_json::to_string(&workspace)?;
  updates.send(Published { payload, fresh_at })?;

  publish_continued(updates, wake, workspace)
}

fn publish_continued(
  updates: &SyncSender<Published>,
  wake: &mut File,
  workspace: Workspace,
) -> Result<(), Failure> {
  let _ = (&updates, &workspace);

  match wake.write(&[1]) {
    Ok(_notified) => Ok(()),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(Failure::from(fault)),
    },
  }
}

fn changed(frame: &mut Vec<u8>, bytes: &[u8]) -> io::Result<Modification> {
  let mut update = Modification::No;

  for part in bytes.split_inclusive(|byte| *byte == b'\n') {
    let Ok(total) = fixed_index(frame.len().within_limits_add(part.len()));

    match total.cmp(&INPUT_BYTES) {
      Ordering::Greater => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          "compositor event too large",
        ));
      }
      Ordering::Less | Ordering::Equal => frame.extend_from_slice(part),
    }

    match part.last() {
      Some(b'\n') => {
        let Ok(()) = changed_for_part(frame, &mut update);
      }
      Some(_) | None => {}
    }
  }

  Ok(update)
}

fn changed_for_part(
  frame: &mut Vec<u8>,
  update: &mut Modification,
) -> core::result::Result<(), Never> {
  let Ok(observed) = event_changed(frame);
  *update = match (*update, observed) {
    (Modification::Yes, _) | (_, Modification::Yes) => Modification::Yes,
    (Modification::No, Modification::No) => Modification::No,
  };
  frame.clear();
  Ok(())
}

fn event_changed(frame: &[u8]) -> Result<Modification, Never> {
  let word = frame.split(|byte| *byte == b'>').next();

  Ok(match word {
    Some(
      b"workspacev2"
      | b"focusedmon"
      | b"createworkspacev2"
      | b"destroyworkspacev2"
      | b"moveworkspacev2"
      | b"renameworkspace"
      | b"activespecial"
      | b"openwindow"
      | b"closewindow"
      | b"movewindowv2"
      | b"windowtitlev2"
      | b"pin"
      | b"changefloatingmode"
      | b"fullscreen"
      | b"monitoraddedv2"
      | b"monitorremovedv2"
      | b"configreloaded",
    ) => Modification::Yes,
    Some(_) | None => Modification::No,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[must_use]
  fn sample() -> Result<Snapshot, Never> {
    Ok(Snapshot {
      front: None,
      workspaces: Vec::new(),
      clients: Vec::new(),
      monitors: Vec::new(),
    })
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

  #[test]
  fn a_split_compositor_event_is_consumed_once() -> io::Result<()> {
    let mut partial = Vec::new();
    let first = changed(&mut partial, b"work")?;
    assert_eq!(first, Modification::No);
    let second = changed(&mut partial, b"spacev2>>2,terminal\nopenlayer>>bar\n")?;
    assert_eq!(second, Modification::Yes);
    assert!(partial.is_empty());

    Ok(())
  }
}
