//! An actor runs a state machine on one worker. The caller receives the
//! effects of its request and runs them on the appropriate thread.
//!
//! [`boot`] uses a rendezvous mailbox. [`boot_buffered`] reserves a bounded
//! queue. To avoid waiting for admission, use [`Actor::try_submit`] with
//! [`Completions`]. Each accepted submission reserves one completion slot
//! until the caller reads the reply. A full inbox or mailbox returns the
//! request and produces no completion.
//!
//! [`Supervision`] validates the proposed state before publishing any effects
//! or saving a snapshot. A [`Fatal`] decision stops the worker. The triggering
//! request gets [`SendError::Stopped`], queued requests get [`SendError::Closed`]
//! and [`Scope::finish`] reports the reason to the owner after joining.
//! A handler panic can restart from the last snapshot once by default.
//! Only a successful restart returns [`SendError::MachineDefect`] with its effects.
//!
//! After admission a synchronous caller waits up to five seconds by default.
//! A request hands off its effects by rendezvous. Losing that handoff ends
//! the worker before it saves the new state. A timed-out read leaves state
//! alone. [`Supervision::reply_timeout`] bounds the reply wait. Admission,
//! handler execution and joining still depend on the worker making progress.
//!
//! [`boot_serializable`] saves changed state when the mailbox runs dry and
//! on an orderly close. An idle mailbox renews its wait without saving again.
//! [`Scope::close`] joins and logs a failure. Use [`Scope::finish`] when the
//! owner needs to act on the reason.

#![forbid(unsafe_code)]

use std::any::type_name;
use std::fmt;
use std::io;
use std::num::NonZeroU16;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel};

use console_core_bytes::Bytes;
use console_core_concurrency::{Failed, Worker};
use console_core_concurrency::{WorkerId, Workers};
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_schema::{Codec, Snapshot};
use console_core_state_machine::{
  MultiEffectMachine, SerializableMachine, SingleEffectMachine, Transition,
};
use console_core_time::Duration;
use console_operating_system_atomic_write_contracts::{Reader, Writer};

mod events;
mod key_value_store;
#[doc = "Uses no services."]
mod mailbox;
#[cfg(test)]
mod mailbox_tests;

use mailbox::{Action, Phase};

pub use events::{Completion, Completions, SubmitError};
pub use key_value_store::{KeyValueStore, PlatformError};

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
const IDLE_WAIT: Duration = Duration::from_secs(60);

#[doc = "A public diagnostic for a state the machine can no longer safely use."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fatal(pub &'static str);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
  Fatal(Fatal),
  RestartLimit,
  ReplyAbandoned,
  WorkerDefect,
}

impl fmt::Display for StopReason {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Fatal(Fatal(reason)) => write!(to, "the actor stopped: {reason}"),
      Self::RestartLimit => to.write_str("the actor exhausted its restart budget"),
      Self::ReplyAbandoned => {
        to.write_str("the caller left before receiving the actor's effects")
      }
      Self::WorkerDefect => to.write_str("the actor failed outside request handling"),
    }
  }
}

impl std::error::Error for StopReason {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendError<E> {
  Closed,
  TimedOut,
  Stopped(StopReason),
  MachineDefect(Vec<E>),
}

impl<E> fmt::Display for SendError<E> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      SendError::Closed => to.write_str("the actor has ended"),
      SendError::TimedOut => to.write_str("the actor did not reply before the deadline"),
      SendError::Stopped(reason) => reason.fmt(to),
      SendError::MachineDefect(_) => {
        to.write_str("the machine fell handling the request and was started again")
      }
    }
  }
}

impl<E: fmt::Debug> std::error::Error for SendError<E> {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
  Closed,
  TimedOut,
}

impl fmt::Display for ReadError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Closed => to.write_str("the actor's read channel closed"),
      Self::TimedOut => to.write_str("the actor did not answer the read before the deadline"),
    }
  }
}

impl std::error::Error for ReadError {}

#[derive(Debug)]
pub enum BootError {
  Thread(std::io::ErrorKind),
  Stopped(StopReason),
  Store(PlatformError),
}

impl fmt::Display for BootError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      BootError::Thread(kind) => write!(to, "the actor's thread would not start: {kind}"),
      BootError::Stopped(reason) => reason.fmt(to),
      BootError::Store(fault) => write!(
        to,
        "what the actor saved last will not be read, so it was not started over it: {fault}"
      ),
    }
  }
}

impl std::error::Error for BootError {}

type Reply<E> = Result<Vec<E>, SendError<E>>;

enum ReplyTo<E> {
  Waiting(SyncSender<Reply<E>>),
  Event(events::EventReply<E>),
}

type Read<S> = Box<dyn FnOnce(&S) + Send>;

enum Envelope<M: MultiEffectMachine> {
  Send(M::Request, ReplyTo<M::Effect>),
  Read(Read<M::State>),
  End,
}

pub struct Actor<M: MultiEffectMachine> {
  worker: WorkerId,
  mailbox: SyncSender<Envelope<M>>,
  reply_timeout: Duration,
}

#[doc = "Return the machine's external work to the caller when this request runs."]
#[must_use = "the mailbox is untouched until the effect runs"]
pub fn send<'a, M: MultiEffectMachine + 'a>(
  request: M::Request,
) -> impl Effect<Vec<M::Effect>, SendError<M::Effect>, &'a Actor<M>> {
  move |actor: &mut &'a Actor<M>| actor.send(request)
}

#[doc = "Read a bounded projection on the supplied actor's worker."]
#[must_use = "the mailbox is untouched until the effect runs"]
pub fn project<'a, M: MultiEffectMachine + 'a, T: Send + 'static>(
  select: impl FnOnce(&M::State) -> Result<T, Never> + Send + 'static,
) -> impl Effect<T, ReadError, &'a Actor<M>> {
  move |actor: &mut &'a Actor<M>| actor.project(select)
}

impl<M: MultiEffectMachine> Clone for Actor<M> {
  fn clone(&self) -> Self {
    Actor {
      worker: self.worker,
      mailbox: self.mailbox.clone(),
      reply_timeout: self.reply_timeout,
    }
  }
}

impl<M: MultiEffectMachine> Actor<M> {
  pub fn worker_id(&self) -> Result<WorkerId, Never> {
    Ok(self.worker)
  }

  pub fn send(&self, request: M::Request) -> Result<Vec<M::Effect>, SendError<M::Effect>> {
    let (reply, replied) = sync_channel(0);
    let offered = self
      .mailbox
      .send(Envelope::Send(request, ReplyTo::Waiting(reply)));
    offered.map_err(|_ended| SendError::Closed)?;
    let answer = replied.recv_timeout(self.reply_timeout);

    match answer {
      Ok(outcome) => outcome,
      Err(RecvTimeoutError::Disconnected) => Err(SendError::Closed),
      Err(RecvTimeoutError::Timeout) => Err(SendError::TimedOut),
    }
  }

  pub fn get(&self) -> Result<M::State, ReadError>
  where
    M::State: Clone + Send + 'static,
  {
    self.project(|state| Ok(state.clone()))
  }

  #[doc = "Read just the required fields in one mailbox turn. The projection must"]
  #[doc = "be bounded, free of I/O and never call back into the actor."]
  #[doc = "Only the selected value crosses threads. If the projection unwinds,"]
  #[doc = "its reply channel closes and the actor keeps the current state."]
  pub fn project<T: Send + 'static>(
    &self,
    select: impl FnOnce(&M::State) -> Result<T, Never> + Send + 'static,
  ) -> Result<T, ReadError> {
    let (reply, replied) = sync_channel(1);
    let read: Read<M::State> = Box::new(move |state: &M::State| {
      let Ok(value) = select(state);

      let sent = reply.send(value);

      match sent {
        Ok(()) => {}
        Err(_reader_gone) => console_core_logging::warn!(
          "{}: the reader ended before its state was returned",
          type_name::<M>()
        ),
      }
    });

    let offered = self.mailbox.send(Envelope::Read(read));
    offered.map_err(|_ended| ReadError::Closed)?;
    let answer = replied.recv_timeout(self.reply_timeout);

    answer.map_err(|fault| match fault {
      RecvTimeoutError::Disconnected => ReadError::Closed,
      RecvTimeoutError::Timeout => ReadError::TimedOut,
    })
  }
}

pub struct Scope {
  end: Box<dyn FnOnce() -> Result<(), Never> + Send>,
  worker: Worker,
  outcome: Receiver<Result<(), StopReason>>,
}

impl Scope {
  fn start<M: MultiEffectMachine + 'static>(
    ending: SyncSender<Envelope<M>>,
    work: impl FnOnce() -> Result<(), StopReason> + Send + 'static,
    workers: &impl Workers<StartError = io::Error>,
  ) -> Result<Self, BootError>
  where
    M::Request: Send,
    M::Effect: Send,
  {
    let (report, outcome) = sync_channel(1);
    let worker = workers
      .start("console actor".to_owned(), move || {
        let result = work();
        let _reported_or_owner_gone = report.try_send(result);
      })
      .map_err(|fault| BootError::Thread(fault.kind()))?;
    let end = Box::new(move || {
      let _sent_or_already_stopped = ending.send(Envelope::End);
      Ok(())
    });

    Ok(Self {
      end,
      worker,
      outcome,
    })
  }

  #[doc = "Ask the actor to close and join it even if it has already stopped."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn finish<Dependency: Workers>(self) -> impl Effect<(), StopReason, Dependency> {
    move |workers: &mut Dependency| {
      let Ok(()) = (self.end)();
      workers
        .join(self.worker)
        .map_err(|Failed| StopReason::WorkerDefect)?;
      let outcome = self.outcome.try_recv();

      match outcome {
        Ok(exit) => exit,
        Err(TryRecvError::Disconnected | TryRecvError::Empty) => Err(StopReason::WorkerDefect),
      }
    }
  }

  #[doc = "Join and log failures for owners that need no further recovery decision."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn close<Dependency: Workers>(self) -> impl Effect<(), Never, Dependency> {
    move |workers: &mut Dependency| {
      let outcome = self.finish().run(workers);

      match outcome {
        Ok(()) => {}
        Err(reason) => console_core_logging::warn!("{reason}"),
      }

      Ok(())
    }
  }
}

pub struct Booted<M: MultiEffectMachine> {
  pub actor: Actor<M>,
  pub scope: Scope,
  pub effects: Vec<M::Effect>,
}

#[doc = "Supply a bounded, pure state check for initialization, restart and each"]
#[doc = "request. A fatal decision never spends a restart. The restart allowance"]
#[doc = "covers the mailbox's whole lifetime, including nonconsecutive panics."]
pub struct Supervision<M: MultiEffectMachine> {
  pub validate: fn(&M::State) -> Result<(), Fatal>,
  pub max_restarts: u32,
  #[doc = "Deadline for a synchronous reply after the mailbox accepts the request."]
  pub reply_timeout: Duration,
}

impl<M: MultiEffectMachine> Default for Supervision<M> {
  fn default() -> Self {
    Self {
      validate: |_| Ok(()),
      max_restarts: 1,
      reply_timeout: REPLY_TIMEOUT,
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn boot<M, Dependency>(input: M::Input) -> impl Effect<Booted<M>, BootError, Dependency>
where
  M: MultiEffectMachine<
      Input: Send + 'static,
      State: Send + 'static,
      Request: Send + 'static,
      Effect: Send + 'static,
    > + 'static,
  Dependency: Workers<StartError = io::Error>,
{
  Supervision::<M>::default().boot(input)
}

#[must_use = "this effect does nothing until it is run"]
pub fn boot_buffered<M, Dependency>(
  input: M::Input,
  mailbox_capacity: NonZeroU16,
) -> impl Effect<Booted<M>, BootError, Dependency>
where
  M: MultiEffectMachine<
      Input: Send + 'static,
      State: Send + 'static,
      Request: Send + 'static,
      Effect: Send + 'static,
    > + 'static,
  Dependency: Workers<StartError = io::Error>,
{
  Supervision::<M>::default().boot_buffered(input, mailbox_capacity)
}

#[doc = "The actor clones the file service, restores its snapshot, and moves that service to its worker for subsequent saves."]
#[must_use = "this effect does nothing until it is run"]
pub fn boot_serializable<M, Dependency, Files>(
  input: M::Input,
  store: KeyValueStore,
  key: &str,
) -> impl Effect<Booted<M>, BootError, (Dependency, Files)>
where
  M: SerializableMachine<
      Input: Send + 'static,
      State: Send + 'static,
      Request: Send + 'static,
      Effect: Send + 'static,
    > + 'static,
  Dependency: Workers<StartError = io::Error>,
  Files: Reader + Writer + Clone + Send + 'static,
{
  Supervision::<M>::default().boot_serializable(input, store, key)
}

impl<M> Supervision<M>
where
  M: MultiEffectMachine<
      Input: Send + 'static,
      State: Send + 'static,
      Request: Send + 'static,
      Effect: Send + 'static,
    > + 'static,
{
  #[must_use = "this effect does nothing until it is run"]
  pub fn boot<Dependency: Workers<StartError = io::Error>>(
    self,
    input: M::Input,
  ) -> impl Effect<Booted<M>, BootError, Dependency> {
    move |workers: &mut Dependency| start(self, input, Forgets, 0, workers)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn boot_buffered<Dependency: Workers<StartError = io::Error>>(
    self,
    input: M::Input,
    mailbox_capacity: NonZeroU16,
  ) -> impl Effect<Booted<M>, BootError, Dependency> {
    move |workers: &mut Dependency| start(self, input, Forgets, mailbox_capacity.get(), workers)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn boot_serializable<Dependency, Files>(
    self,
    input: M::Input,
    store: KeyValueStore,
    key: &str,
  ) -> impl Effect<Booted<M>, BootError, (Dependency, Files)>
  where
    M: SerializableMachine,
    Dependency: Workers<StartError = io::Error>,
    Files: Reader + Writer + Clone + Send + 'static,
  {
    move |(workers, files): &mut (Dependency, Files)| {
      let mut snapshot_files = files.clone();
      let last = store
        .get(key)
        .run(&mut snapshot_files)
        .map_err(BootError::Store)?;

      start::<M, _>(
        self,
        input,
        Saves {
          store,
          key: key.to_string(),
          last,
          files: snapshot_files,
        },
        0,
        workers,
      )
    }
  }
}

fn start<M, K>(
  policy: Supervision<M>,
  input: M::Input,
  keeper: K,
  mailbox_capacity: u16,
  workers: &impl Workers<StartError = io::Error>,
) -> Result<Booted<M>, BootError>
where
  M: MultiEffectMachine<
      Input: Send + 'static,
      State: Send + 'static,
      Request: Send + 'static,
      Effect: Send + 'static,
    > + 'static,
  K: Keeper<M>,
{
  let actor = Serving {
    input,
    keeper,
    policy,
  };
  let reply_timeout = actor.policy.reply_timeout;
  let Transition { state, effects } = actor.initialize().map_err(BootError::Stopped)?;
  let Ok(slots) = index(mailbox_capacity);
  let (mailbox, received) = sync_channel(slots);
  let scope = Scope::start(
    mailbox.clone(),
    move || serve(actor, state, received),
    workers,
  )?;
  let Ok(id) = scope.worker.id();

  Ok(Booted {
    actor: Actor {
      mailbox,
      worker: id,
      reply_timeout,
    },
    scope,
    effects,
  })
}

struct Serving<M: MultiEffectMachine, K> {
  input: M::Input,
  keeper: K,
  policy: Supervision<M>,
}

fn serve<M: MultiEffectMachine, K: Keeper<M>>(
  mut serving: Serving<M, K>,
  initialized: M::State,
  received: Receiver<Envelope<M>>,
) -> Result<(), StopReason> {
  let mut state = initialized;
  let Ok(arrivals) = Arrivals::new(received);

  for action in arrivals {
    match action {
      Action::Idle => {}
      Action::Save => {
        let Ok(()) = serving.keeper.idle(&state);
      }
      Action::Handle(request, reply) => {
        let next = serving.handle(state, request, reply)?;
        state = next;
      }
      Action::Project(read) => {
        let Ok(()) = read_state::<M>(&state, read);
      }
      Action::Close(refused) => {
        drop(refused);
        break;
      }
    }
  }

  let Ok(()) = serving.keeper.idle(&state);
  Ok(())
}

fn read_state<M: MultiEffectMachine>(
  state: &M::State,
  read: Read<M::State>,
) -> Result<(), Never> {
  match catch_unwind(AssertUnwindSafe(|| read(state))) {
    Ok(()) => {}
    Err(_defect) => console_core_logging::warn!(
      "{}: the reader fell; the actor keeps its state",
      type_name::<M>()
    ),
  }

  Ok(())
}

impl<M: MultiEffectMachine, K: Keeper<M>> Serving<M, K> {
  fn initialize(&self) -> Result<Transition<M::State, M::Effect>, StopReason> {
    let turn = catch_unwind(AssertUnwindSafe(|| {
      let Ok(previous) = self.keeper.previous();
      let Ok(turn) = M::initial_transition(&self.input, previous);
      turn
    }))
    .map_err(|_defect| StopReason::WorkerDefect)?;
    self.checked(turn)
  }

  fn checked(
    &self,
    turn: Transition<M::State, M::Effect>,
  ) -> Result<Transition<M::State, M::Effect>, StopReason> {
    let validation = catch_unwind(AssertUnwindSafe(|| (self.policy.validate)(&turn.state)))
      .map_err(|_defect| StopReason::WorkerDefect)?;
    validation.map_err(StopReason::Fatal)?;
    Ok(turn)
  }

  fn handle(
    &mut self,
    state: M::State,
    request: M::Request,
    reply: ReplyTo<M::Effect>,
  ) -> Result<M::State, StopReason> {
    let outcome = catch_unwind(AssertUnwindSafe(move || M::transition(state, request)));
    let decision = match outcome {
      Ok(Ok(turn)) => self
        .checked(turn)
        .map(|checked| (checked.state, Ok(checked.effects))),
      Err(defect) => {
        let text = defect
          .downcast_ref::<&str>()
          .copied()
          .or_else(|| defect.downcast_ref::<String>().map(String::as_str));
        let reason = match text {
          Some(reason) => reason,
          None => "panic carried no text",
        };
        console_core_logging::error!("{}: request handling panicked: {reason}", type_name::<M>());
        self.restart()
      }
    };

    match decision {
      Ok((next, answer)) => {
        deliver(reply, answer)?;
        Ok(next)
      }
      Err(reason) => {
        let _reported_or_sender_gone = deliver(reply, Err(SendError::Stopped(reason)));
        Err(reason)
      }
    }
  }

  fn restart(&mut self) -> Result<(M::State, Reply<M::Effect>), StopReason> {
    let remaining = self
      .policy
      .max_restarts
      .checked_sub(1)
      .ok_or(StopReason::RestartLimit)?;
    self.policy.max_restarts = remaining;
    let turn = self.initialize()?;
    Ok((turn.state, Err(SendError::MachineDefect(turn.effects))))
  }
}

fn deliver<E>(reply: ReplyTo<E>, answer: Reply<E>) -> Result<(), StopReason> {
  match reply {
    ReplyTo::Waiting(waiting) => waiting
      .send(answer)
      .map_err(|_gone| StopReason::ReplyAbandoned),
    ReplyTo::Event(completing) => completing.finish(answer),
  }
}

struct Arrivals<M: MultiEffectMachine> {
  received: Receiver<Envelope<M>>,
  phase: Phase,
}

impl<M: MultiEffectMachine> Arrivals<M> {
  fn new(received: Receiver<Envelope<M>>) -> Result<Self, Never> {
    let Ok(initial) = Self::initialize(&(), None);
    Ok(Self {
      received,
      phase: initial.state,
    })
  }

  fn receive(&self) -> Result<Envelope<M>, TryRecvError> {
    match self.phase {
      Phase::Closed => Err(TryRecvError::Disconnected),
      Phase::Polling => self.received.try_recv(),
      Phase::Waiting => {
        let arrival = self.received.recv_timeout(IDLE_WAIT);

        arrival.map_err(|fault| match fault {
          RecvTimeoutError::Disconnected => TryRecvError::Disconnected,
          RecvTimeoutError::Timeout => TryRecvError::Empty,
        })
      }
    }
  }
}

impl<M: MultiEffectMachine> Iterator for Arrivals<M> {
  type Item = Action<M>;

  fn next(&mut self) -> Option<Action<M>> {
    let observed = self.receive();
    let Ok(action) = Self::apply_to(&mut self.phase, observed);
    action
  }
}

trait Keeper<M: MultiEffectMachine>: Send + 'static {
  fn previous(&self) -> Result<Option<M::State>, Never>;

  fn idle(&mut self, state: &M::State) -> Result<(), Never>;
}

struct Forgets;

impl<M: MultiEffectMachine> Keeper<M> for Forgets {
  fn previous(&self) -> Result<Option<M::State>, Never> {
    Ok(None)
  }

  fn idle(&mut self, _state: &M::State) -> Result<(), Never> {
    Ok(())
  }
}

struct Saves<Files> {
  store: KeyValueStore,
  key: String,
  last: Option<Bytes>,
  files: Files,
}

impl<M: SerializableMachine, Files: Writer + Send + 'static> Keeper<M> for Saves<Files> {
  fn previous(&self) -> Result<Option<M::State>, Never> {
    Ok(match &self.last {
      None => None,
      Some(bytes) => match Snapshot::<M>::SCHEMA.decode(bytes) {
        Ok(state) => Some(state),
        Err(fault) => {
          console_core_logging::warn!(
            "{}: what was saved will not be read, so it starts fresh: {fault}",
            self.key
          );

          None
        }
      },
    })
  }

  fn idle(&mut self, state: &M::State) -> Result<(), Never> {
    let bytes = match Snapshot::<M>::SCHEMA.encode(state) {
      Ok(encoded) => Bytes::from(encoded),
      Err(fault) => {
        console_core_logging::warn!("{}: snapshot encoding failed: {fault}", self.key);
        return Ok(());
      }
    };
    let saved = self
      .last
      .as_ref()
      .map(|last| last.as_ref().cmp(bytes.as_ref()));

    match saved {
      Some(std::cmp::Ordering::Equal) => {}
      Some(std::cmp::Ordering::Less | std::cmp::Ordering::Greater) | None => {
        let written = self.store.set(&self.key, &bytes).run(&mut self.files);

        match written {
          Ok(()) => self.last = Some(bytes),
          Err(fault) => {
            console_core_logging::warn!("{}: the state was not saved: {fault}", self.key)
          }
        }
      }
    }

    Ok(())
  }
}
