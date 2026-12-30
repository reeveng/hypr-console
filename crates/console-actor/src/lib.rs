//! A machine on a thread of its own, reached by sending it requests.
//!
//! effect's `Actor`, from the same module as its `Machine`: `boot` starts one,
//! `send` hands it a request and waits for what that request decided, and
//! `get` reads the state it holds. What two threads used to share behind a
//! lock -- a panel draws on one and reads its rows on another -- is given one
//! owner instead, so there is nothing to lock and the type of a request says
//! exactly what can reach it. This was `console-panel-user-interface`'s `actor` first, and
//! every card that holds a state still reads the way it did there.
//!
//! **The effects go back to whoever sent the request.** The actor decides and
//! never carries anything out, because the one who asked is the one who knows
//! where an effect can be carried: a panel's are carried on GTK's thread, which
//! is not this one. An earlier draft let a request be sent and forgotten, and
//! its effects were queued where nobody read them -- a machine that decided and
//! was never obeyed.
//!
//! **A request a machine falls under costs the state and nothing else.** The
//! panic is caught, the machine is initialized again -- from where it was last
//! kept, when it is kept -- and the sender is told `MachineDefect` with the
//! effects that put the world back. The mailbox and every handle survive. On a
//! desktop where every piece already starts itself again when it dies, that is
//! the same promise one step smaller.
//!
//! **A mailbox holds nobody.** Every `send` and every `get` waits for its
//! answer, so a request never sat in the mailbox without a thread stopped
//! behind it, and the mailbox never held more than the threads waiting on it.
//! It was an unbounded channel all the same, which said the opposite in its
//! type. It is a rendezvous now: a request is handed over when the actor takes
//! it, so the bound it always had is the one it is written with, and a send
//! that does not wait would have to say what it does while the actor is busy
//! rather than inherit a queue nobody sized.
//!
//! Each reply channel holds one answer. A sender waits for that answer so the
//! effects of an applied request are returned to its caller; closing waits for
//! the final save and the actor's thread to end. An idle actor waits for its
//! next request or the scope's end message.
//!
//! An event loop can use [`boot_buffered`] and [`Actor::try_submit`]. Each
//! actor has a bounded mailbox and each accepted request reserves room in
//! the caller's [`Completions`] queue. The actor publishes its effects or
//! fault there with the caller's identifier. Rejected submissions give the
//! request back. The loop can check for ready events with `try_recv` or wait
//! on its inbox with `recv_timeout` while idle.
//!
//! **A kept machine is saved when nothing is waiting for it.** Not on every
//! request: a held stick sends hundreds a second, and a write synced to the
//! disk for each is a handheld spending its flash on the same few bytes. When
//! the mailbox runs dry the state is written, and only if it differs from what
//! was written last; `Scope::close` writes it once more on the way out.

use std::any::type_name;
use std::fmt;
use std::io;
use std::num::NonZeroU16;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

pub use console_concurrency::{Effect, HostWorkers};
use console_concurrency::{WorkerId, Workers};
use console_core_atomic_writes::Writer;
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_bytes::Bytes;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_parallel_execution::{Failed, Worker};
use console_core_schema::{Codec, Snapshot};
use console_core_state_machine::{
  MultiEffectMachine, Queue, SerializableMachine, SingleEffectMachine,
};

mod events;
mod key_value_store;
#[doc = "Uses no services."]
mod mailbox;
#[cfg(test)]
mod mailbox_tests;

use mailbox::{Action, Phase};

pub use events::{Completion, Completions, SubmitError};
pub use key_value_store::{KeyValueStore, PlatformError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendError<E> {
  Closed,
  MachineDefect(Vec<E>),
}

impl<E> fmt::Display for SendError<E> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      SendError::Closed => to.write_str("the actor has ended"),
      SendError::MachineDefect(_) => {
        to.write_str("the machine fell handling the request and was started again")
      }
    }
  }
}

impl<E: fmt::Debug> std::error::Error for SendError<E> {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed;

impl fmt::Display for Closed {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    to.write_str("the actor has ended")
  }
}

impl std::error::Error for Closed {}

#[derive(Debug)]
pub enum BootError {
  Thread(std::io::ErrorKind),
  Store(PlatformError),
}

impl fmt::Display for BootError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      BootError::Thread(kind) => write!(to, "the actor's thread would not start: {kind}"),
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
}

impl<M: MultiEffectMachine> Clone for Actor<M> {
  fn clone(&self) -> Self {
    Actor {
      worker: self.worker,
      mailbox: self.mailbox.clone(),
    }
  }
}

impl<M: MultiEffectMachine> Actor<M> {
  pub fn worker_id(&self) -> Result<WorkerId, Never> {
    Ok(self.worker)
  }

  pub fn send(&self, request: M::Request) -> Result<Vec<M::Effect>, SendError<M::Effect>> {
    let (reply, replied) = sync_channel(1);

    match self
      .mailbox
      .send(Envelope::Send(request, ReplyTo::Waiting(reply)))
    {
      Ok(()) => {}
      Err(_ended) => return Err(SendError::Closed),
    }

    #[cfg_attr(
      dylint_lib = "explicit057_no_unbounded_wait",
      expect(
        explicit057_no_unbounded_wait,
        reason = "the actor owns the only reply sender and either handles the request, restarts after a panic, or drops the sender; a deadline would abandon effects of a request already applied"
      )
    )]
    let answer = replied.recv();

    match answer {
      Ok(outcome) => outcome,
      Err(_ended) => Err(SendError::Closed),
    }
  }

  pub fn get(&self) -> Result<M::State, Closed>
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
  ) -> Result<T, Closed> {
    let (reply, replied) = sync_channel(1);
    let read: Read<M::State> = Box::new(move |state: &M::State| {
      let Ok(value) = select(state);

      match reply.send(value) {
        Ok(()) => {}
        Err(_reader_gone) => console_core_logging::warn!(
          "{}: the reader ended before its state was returned",
          type_name::<M>()
        ),
      }
    });

    match self.mailbox.send(Envelope::Read(read)) {
      Ok(()) => {}
      Err(_ended) => return Err(Closed),
    }

    #[cfg_attr(
      dylint_lib = "explicit057_no_unbounded_wait",
      expect(
        explicit057_no_unbounded_wait,
        reason = "the actor owns the only reply sender and runs the read callback or drops it when it ends; the read shares the request mailbox's synchronous lifetime"
      )
    )]
    let answer = replied.recv();

    answer.map_err(|_ended| Closed)
  }
}

pub struct Scope {
  end: Box<dyn FnOnce() -> Result<(), Never> + Send>,
  worker: Worker,
}

impl Scope {
  #[must_use = "this effect does nothing until it is run"]
  pub fn close<Dependency: Workers>(self) -> impl Effect<(), Never, Dependency> {
    move |workers: &mut Dependency| {
      let Scope { end, worker } = self;
      let Ok(()) = end();

      match workers.join(worker) {
        Ok(()) => {}
        Err(Failed) => {
          console_core_logging::warn!("the actor's worker fell before closing finished")
        }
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
  move |workers: &mut Dependency| start::<M, Forgets>(input, Forgets, 0, workers)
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
  move |workers: &mut Dependency| {
    start::<M, Forgets>(input, Forgets, mailbox_capacity.get(), workers)
  }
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
  Files: FileSystem + Writer + Clone + Send + 'static,
{
  move |(workers, files): &mut (Dependency, Files)| {
    let mut snapshot_files = files.clone();
    let last = store
      .get(key)
      .run(&mut snapshot_files)
      .map_err(BootError::Store)?;

    start::<M, _>(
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

fn start<M, K>(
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
  let Ok(mut queue) = Queue::unbounded();
  let Ok(previous) = keeper.previous();
  let Ok(state) = M::initialize(&input, previous, &mut queue);
  let Ok(effects) = queue.take_all();
  let Ok(slots) = index(mailbox_capacity);
  let (mailbox, received) = sync_channel(slots);
  let serving = workers.start("console actor".to_owned(), move || {
    let Ok(()) = serve::<M, K>(Serving { input, keeper }, state, received);
  });
  let worker = match serving {
    Ok(worker) => worker,
    Err(fault) => return Err(BootError::Thread(fault.kind())),
  };
  let ending = mailbox.clone();
  let end = Box::new(move || {
    match ending.send(Envelope::End) {
      Ok(()) => {}
      Err(_disconnected) => {
        console_core_logging::debug!("{}: actor already ended before join", type_name::<M>())
      }
    }

    Ok(())
  });

  let Ok(id) = worker.id();
  Ok(Booted {
    actor: Actor {
      mailbox,
      worker: id,
    },
    scope: Scope { end, worker },
    effects,
  })
}

struct Serving<M: MultiEffectMachine, K> {
  input: M::Input,
  keeper: K,
}

fn serve<M: MultiEffectMachine, K: Keeper<M>>(
  mut serving: Serving<M, K>,
  initialized: M::State,
  received: Receiver<Envelope<M>>,
) -> Result<(), Never> {
  let mut state = initialized;
  let Ok(arrivals) = Arrivals::new(received);

  for action in arrivals {
    match action {
      Action::Save => {
        let Ok(()) = serving.keeper.idle(&state);
      }
      Action::Handle(request, reply) => {
        let Ok(next) = handled::<M, K>(&serving, state, request, reply);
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

  serving.keeper.idle(&state)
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

fn handled<M: MultiEffectMachine, K: Keeper<M>>(
  serving: &Serving<M, K>,
  state: M::State,
  request: M::Request,
  reply: ReplyTo<M::Effect>,
) -> Result<M::State, Never> {
  let outcome = catch_unwind(AssertUnwindSafe(move || {
    let Ok(mut effects) = Queue::unbounded();
    let Ok(next) = M::handle(state, request, &mut effects);

    (next, effects)
  }));
  let (next, answer) = match outcome {
    Ok((next, mut effects)) => {
      let Ok(decided) = effects.take_all();

      (next, Ok(decided))
    }
    Err(defect) => {
      let text = defect
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| defect.downcast_ref::<String>().map(String::as_str));
      let reason = match text {
        Some(reason) => reason,
        None => "panic carried no text",
      };
      console_core_logging::error!(
        "{}: the machine fell handling a request and will restart from saved state: {reason}",
        type_name::<M>()
      );

      let Ok(mut effects) = Queue::unbounded();
      let Ok(previous) = serving.keeper.previous();
      let Ok(restarted) = M::initialize(&serving.input, previous, &mut effects);
      let Ok(decided) = effects.take_all();

      (restarted, Err(SendError::MachineDefect(decided)))
    }
  };

  let Ok(()) = deliver::<M>(reply, answer);

  Ok(next)
}

fn deliver<M: MultiEffectMachine>(
  reply: ReplyTo<M::Effect>,
  answer: Reply<M::Effect>,
) -> Result<(), Never> {
  match reply {
    ReplyTo::Waiting(waiting) => match waiting.send(answer) {
      Ok(()) => {}
      Err(_sender_gone) => console_core_logging::warn!(
        "{}: the sender ended before its effects were returned",
        type_name::<M>()
      ),
    },
    ReplyTo::Event(completing) => {
      let Ok(()) = completing.finish(answer);
    }
  }

  Ok(())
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
        #[cfg_attr(
          dylint_lib = "explicit057_no_unbounded_wait",
          expect(
            explicit057_no_unbounded_wait,
            reason = "an idle actor waits for a request or End from its owning scope; a timeout would terminate a live actor solely because nobody has sent it work"
          )
        )]
        let arrival = self.received.recv();

        arrival.map_err(|_ended| TryRecvError::Disconnected)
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
        match self.store.set(&self.key, &bytes).run(&mut self.files) {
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
