//! The pool over a socket: who is connected, what they asked for, and what to
//! do when a source says something.  Split from the program so that it can be
//! started on a socket of a test's own, with sources of a test's own. What that
//! buys is the one thing the unit tests in `pool` cannot ask: that a program
//! which asks for an event group over a real socket is told the last word on it
//! *before* anything changes, which is the whole reason the pool remembers
//! anything.  Where the words come from is handed in, the same way
//! `console_input_controller::turning` is handed a machine. There is no other
//! way to ask what the pool does about a compositor that says something,
//! because the only compositor is the one this is running under.
//!
//! ## One thread, asleep in `poll`
//!
//! This used to be a thread per program to read it, a thread per program to
//! write to it, a thread per event group to carry a source's words across, and
//! one for the door: two threads a subscriber, most of them asleep in a
//! blocking call, and every word crossing a channel twice before it reached a
//! socket. The pool was always decided on one thread. Now it is heard and told
//! on that thread as well, which waits in one `poll` over the door, every
//! connection, and a pipe that a source's word wakes it through.
//!
//! Each source gets a bounded publisher that wakes the relay's poll loop.
//! The relay keeps the workers in a scope until serving ends. The serving loop
//! owns the publication receivers so blocked publishers are released before
//! the scope joins them, including when the loop unwinds.
//!
//! ## One program that stops reading is not everyone's silence
//!
//! Everyone is told from this one loop, and a blocking write into a socket
//! whose reader has gone to sleep waits once the kernel's buffer for it is
//! full. That is not the slow program's problem, it is everyone's: the loop
//! that would have told the others is inside that write. On a desktop it reads
//! as the volume freezing on the bar because a panel behind a picker stopped
//! reading, which is a fault in the last place anyone would look for it.
//!
//! So no socket here blocks. A write takes what the kernel will take and the
//! rest waits in that program's outbox until `poll` says there is room, and
//! the slowest subscriber on the machine costs everyone else nothing.
//!
//! What is bounded is the bytes a program has been sent and not read, rather
//! than a count of words: a burst of short lines is nothing to hold and a
//! program that has stopped reading is megabytes within seconds, and the second
//! is the one worth ending. Bounding the count instead let a burst end healthy
//! subscriptions -- a hundred thousand words handed over at once dropped every
//! program on the machine and had them all reconnecting a second later, which
//! measured as a fortieth of the throughput and half the words lost.
//!
//! **A full outbox ends the connection rather than dropping the word.** These
//! words are what is true now, so a program that missed some of them holds a
//! picture that is wrong and has no way to find out -- dropping a line is
//! silent and permanent. Being let go is the recoverable one, and every piece
//! of that is already here: `console-core-effect-reconnect` brings the program back,
//! `Client` asks for its event groups again, the pool replays the last word on
//! each, and `Heard::GotIn` tells it there was a gap. It comes back knowing
//! what is true instead of carrying on with what it missed.
//!
//! **A burst is written in pieces rather than a line at a time.** Words that
//! are already waiting are gathered as they are read, spelled once each, and
//! appended to every outbox that wants them; the outboxes are written when
//! nothing else is waiting or when [`BATCH`] has gathered, whichever comes
//! first. One word alone is still one write, so nothing about a quiet desktop
//! changes; a thousand words in a burst is one write per program instead of a
//! thousand. [`BATCH`] exists because a burst gathered whole is a burst that
//! starts arriving only when it has finished, so it bounds the wait as well as
//! the memory.
//!
//! ## A door that cannot open is not a door that is quiet
//!
//! `accept` takes the descriptor it is going to need before it does anything
//! else, so a process with none left is refused with `EMFILE` before the queue
//! is even looked at, and nothing about asking again changes that answer. Under
//! `poll` that is worse than it was under a blocking `accept`: the door stays
//! readable for as long as someone is queued at it, so a refusal is a `poll`
//! that returns at once, for ever, in the one thread everything else needs.
//!
//! So a door that refuses is left out of the next [`BREATH`] of waiting. It is
//! long enough that a door which cannot open costs nothing and short enough
//! that a program waiting to be let in does not notice, and the wait is the
//! whole of it: descriptors come back, the connection that was queued is
//! taken, and the pool carries on. Saying so once rather than every turn is the
//! other half, because a fault that repeats faster than it can be read is a
//! fault no one reads.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use console_core_time::DurationArithmetic;
use console_core_time::ElapsedTime;
use console_core_time::{Duration, MonotonicClock, monotonic_time};
use std::cmp::Ordering;
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{self, ErrorKind, IoSlice};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{
  Receiver, SendError, SyncSender, TryRecvError, TrySendError, sync_channel,
};

use console_core_effect::{Cause, Clock, Exit, Layer, acquire_release};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_tracing::{Descriptor, Observation, Span, log};
use console_operating_system::latch::{self, Latch};
pub use console_operating_system::unix_stream::LocalSocket;
use console_operating_system::{Effect, descriptor_wait, run_shared, unix_stream};
use console_operating_system_descriptors::{Conditions, Readiness, WatchSource};
use console_program_contract::{Change, EventGroup};

use crate::Unserved;
use crate::endpoint::Endpoint;
pub use crate::host::{Host, LocalRelay};
use crate::ipc::{self, ProtocolError, Reply, Request, Trace};
use crate::pool::{Pool, Who};
use crate::sources::{Origin, Subscribed, Workers};
use crate::wire::{self, Message};
use crate::workspace::{self, Published};

#[doc = "Uses no services."]
mod lifecycle;
use lifecycle::{Admission, ClientEvent, Delivery, Input, Relay, Subscription, Work};
const BREATH: Duration = Duration::from_millis(200);

pub const OUTBOX: u64 = 4 << 20;

pub const BATCH: u64 = 64 << 10;

pub const REQUEST_BYTES: u64 = 16 << 10;

const READS_PER_TURN: u32 = 4;
const WRITE_BYTES: u64 = 64 << 10;
const ACCEPTS_PER_TURN: u32 = 32;
const PUBLICATIONS_PER_TURN: u32 = 64;
const PUBLICATION_CAPACITY: u32 = 256;
const IPC_FAULT_RESERVE: u64 = 128;
const MAX_CLIENTS: u32 = 256;
const REQUEST_TIME: Duration = Duration::from_secs(1);

struct Client {
  connection: UnixStream,
  heard: Vec<u8>,
  outbox: VecDeque<u8>,
  workspace: WorkspaceWatch,
}

pub type Holding = fn(&EventGroup, Publisher) -> io::Result<Subscribed>;

#[derive(Clone)]
pub struct Publisher {
  events: SyncSender<Change>,
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "all producers signal the same nonblocking latch after handing their event to the bounded queue"
    )
  )]
  wake: Arc<File>,
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the bounded queue must notify the async producer when the relay drains a slot or disconnects"
    )
  )]
  space: Arc<PublicationSpace>,
}

impl Publisher {
  pub fn send(&self, change: Change) -> Result<(), SendError<Change>> {
    self.events.send(change)?;
    let Ok(()) = self.wake();

    Ok(())
  }

  pub fn try_send(&self, change: Change) -> Result<(), TrySendError<Change>> {
    self.events.try_send(change)?;
    let Ok(()) = self.wake();

    Ok(())
  }

  #[doc = "Publish from the relay's single async producer, waking when a queue slot is available."]
  #[doc = "Register before sending so a concurrent drain or disconnect either takes the waker or is observed by the send itself."]
  pub(crate) async fn send_async(&self, change: Change) -> Result<(), SendError<Change>> {
    let _waiter = PublicationWait(&self.space);
    let mut pending = Some(change);
    std::future::poll_fn(move |cx| {
      let next_waker = cx.waker().clone();
      let previous = self.space.0.lock().replace(next_waker);
      drop(previous);
      let queued = match pending.take() {
        Some(next) => next,
        None => return std::task::Poll::Pending,
      };

      match self.try_send(queued) {
        Ok(()) => std::task::Poll::Ready(Ok(())),
        Err(TrySendError::Full(retry)) => {
          pending = Some(retry);
          std::task::Poll::Pending
        }
        Err(TrySendError::Disconnected(unsent)) => std::task::Poll::Ready(Err(SendError(unsent))),
      }
    })
    .await
  }

  fn wake(&self) -> Result<(), Never> {
    match run_shared(latch::signal(), self.wake.as_ref()) {
      Ok(()) => {}
      Err(fault) => match (
        fault.kind() == ErrorKind::WouldBlock,
        fault.kind() == ErrorKind::BrokenPipe,
      ) {
        (true, _) | (_, true) => {}
        (false, false) => {
          console_core_logging::warn!("console-events: could not wake the pool: {fault}");
        }
      },
    }

    Ok(())
  }
}

#[derive(Default)]
struct PublicationSpace(console_core_synchronization::nonpoison::Mutex<Option<std::task::Waker>>);

impl PublicationSpace {
  fn wake(&self) -> Result<(), Never> {
    let waiting = self.0.try_lock().and_then(|mut slot| slot.take());

    match waiting {
      Some(waker) => waker.wake(),
      None => {}
    }

    Ok(())
  }
}

#[doc = "The only other user of the slot is the relay taking this same waker."]
struct PublicationWait<'a>(&'a PublicationSpace);

impl Drop for PublicationWait<'_> {
  fn drop(&mut self) {
    let waiting = self.0.0.try_lock().and_then(|mut slot| slot.take());
    drop(waiting);
  }
}

pub(crate) struct Publications {
  events: Receiver<Change>,
  notify: WakeOnDisconnect,
}

#[doc = "Declared after the receiver so producers see disconnection before the wake."]
struct WakeOnDisconnect {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the bounded queue must notify the async producer when the relay drains a slot or disconnects"
    )
  )]
  space: Arc<PublicationSpace>,
}

impl Publications {
  pub(crate) fn try_recv(&self) -> Result<Change, TryRecvError> {
    let change = self.events.try_recv()?;
    let Ok(()) = self.notify.space.wake();

    Ok(change)
  }

  #[cfg(test)]
  pub(crate) fn try_iter(&self) -> Result<impl Iterator<Item = Change> + '_, Never> {
    Ok(self.events.try_iter().inspect(|_| {
      let Ok(()) = self.notify.space.wake();
    }))
  }
}

impl Drop for WakeOnDisconnect {
  fn drop(&mut self) {
    let Ok(()) = self.space.wake();
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the relay and async publisher share a single queue-space notification across threads"
  )
)]
pub(crate) fn publication_channel(wake: File) -> Result<(Publisher, Publications), Never> {
  let Ok(capacity) = console_core_number_conversion::index(PUBLICATION_CAPACITY);
  let (events, published) = sync_channel(capacity);
  let space = Arc::new(PublicationSpace::default());
  let publisher = Publisher {
    events,
    wake: Arc::new(wake),
    space: Arc::clone(&space),
  };

  Ok((
    publisher,
    Publications {
      events: published,
      notify: WakeOnDisconnect { space },
    },
  ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Door {
  Open,
  Resting,
  Retrying,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rejected {
  NotYet,
  Interrupted,
  Gone,
}

fn refused(fault: &std::io::Error) -> Result<Rejected, Never> {
  let kind = fault.kind();

  Ok(
    match (
      kind == ErrorKind::WouldBlock,
      kind == ErrorKind::Interrupted,
    ) {
      (true, true) | (true, false) => Rejected::NotYet,
      (false, true) => Rejected::Interrupted,
      (false, false) => Rejected::Gone,
    },
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watched {
  Stop,
  Latch,
  Door,
  Client(Who),
}

struct Serving<'source> {
  relay: Relay,
  clients: BTreeMap<Who, Client>,
  sources: Publisher,
  published: Publications,
  holding: &'source dyn Fn(&EventGroup, Publisher) -> io::Result<Subscribed>,
  workers: &'source mut Workers,
  pending_resume: Option<()>,
  carried: u64,
  workspace: WorkspaceDesk,
  trace: Trace,
}

enum WorkspaceWatch {
  Off,
  Current,
  Pending,
}

struct WorkspaceDesk {
  source: Option<workspace::Subscription>,
  latest: Published,
  line: String,
  wake: File,
}

#[derive(Clone, Copy)]
enum Publication {
  Idle,
  Queued,
}

#[must_use = "this effect does nothing until it is run"]
pub fn serve<Dependency: Host>(
  socket: &Path,
  holding: impl Fn(&EventGroup, Publisher) -> io::Result<Subscribed>,
) -> impl Effect<(), Unserved, Dependency> {
  serve_traced(socket, holding, Trace::Disabled)
}

#[must_use = "this effect does nothing until it is run"]
pub fn serve_traced<Dependency: Host>(
  socket: &Path,
  holding: impl Fn(&EventGroup, Publisher) -> io::Result<Subscribed>,
  trace: Trace,
) -> impl Effect<(), Unserved, Dependency> {
  move |host: &mut Dependency| {
    let Ok(clock) = host.clock();
    let ended = scoped(
      socket,
      holding,
      RelayConfiguration {
        trace,
        clock: &clock,
        stopped: None,
      },
      None::<(Descriptor, fn(Observation))>,
      host,
    );

    match ended {
      Exit::Success(()) | Exit::Failure(Cause::Interrupt) => Ok(()),
      Exit::Failure(Cause::Fail(fault)) => Err(fault),
      Exit::Failure(cause) => Err(Unserved::Scope(Box::new(cause))),
    }
  }
}

#[doc = "Serve until the owner signals the stop descriptor, then release clients, sources and the socket."]
#[must_use = "this effect does nothing until it is run"]
pub fn serve_until<Dependency: Host>(
  socket: &Path,
  holding: impl Fn(&EventGroup, Publisher) -> io::Result<Subscribed>,
  trace: Trace,
  clock: &impl Clock,
  stopped: BorrowedFd<'_>,
) -> impl Effect<(), Cause<Unserved>, Dependency> {
  move |host: &mut Dependency| {
    outcome(scoped(
      socket,
      holding,
      RelayConfiguration {
        trace,
        clock,
        stopped: Some(stopped),
      },
      None::<(Descriptor, fn(Observation))>,
      host,
    ))
  }
}

pub struct RelayConfiguration<'a, C> {
  pub trace: Trace,
  pub clock: &'a C,
  pub stopped: Option<BorrowedFd<'a>>,
}

#[doc = "Serve the supplied sources with the relay clock and journal tracing."]
#[must_use = "this effect does nothing until it is run"]
pub fn serve_live<Dependency: Host>(
  socket: &Path,
  holding: impl Fn(&EventGroup, Publisher) -> io::Result<Subscribed>,
  configuration: RelayConfiguration<'_, impl Clock>,
  descriptor: Descriptor,
) -> impl Effect<(), Cause<Unserved>, Dependency> {
  move |host: &mut Dependency| {
    let tracing = match configuration.trace {
      Trace::Disabled => None,
      Trace::Enabled => Some((descriptor, |observation| {
        let Ok(()) = log(observation);
      })),
    };

    outcome(scoped(socket, holding, configuration, tracing, host))
  }
}

fn outcome(exit: Exit<(), Unserved>) -> Result<(), Cause<Unserved>> {
  match exit {
    Exit::Success(()) => Ok(()),
    Exit::Failure(cause) => Err(cause),
  }
}

struct Services<'a, C, H, R>
where
  C: Clock,
  R: Fn(Observation),
{
  configuration: RelayConfiguration<'a, C>,
  holding: H,
  _span: Option<Span<'a, C, R>>,
}

#[must_use]
pub(crate) fn scoped<Dependency: Host>(
  socket: &Path,
  holding: impl Fn(&EventGroup, Publisher) -> io::Result<Subscribed>,
  configuration: RelayConfiguration<'_, impl Clock>,
  tracing: Option<(Descriptor, impl Fn(Observation))>,
  host: &mut Dependency,
) -> Exit<(), Unserved> {
  let Ok(service_layer) = Layer::scoped(
    |_: &mut Dependency| {
      let span = tracing.map(|(descriptor, record)| {
        let Ok(span) = Span::started(configuration.clock, record, descriptor);

        span
      });

      Ok(Services {
        configuration,
        holding,
        _span: span,
      })
    },
    |services: Services<'_, _, _, _>, _exit: &Exit<(), Unserved>| {
      drop(services);

      Ok(())
    },
  );
  service_layer.provide(host, |services_host, context| {
    let Ok(services) = context.service();

    Endpoint::provide(socket, services_host, |relay_host, listener| {
      let Ok(worker_resource) = acquire_release(
        |_: &mut Dependency| Ok(Workers::default()),
        |workers: Workers, _exit: &Exit<(), Unserved>| close_workers(workers),
      );
      worker_resource.scoped(relay_host, |worker_host, workers| {
        let served = run(listener, services, workers, worker_host);

        match served {
          Ok(exit) => exit,
          Err(fault) => Exit::Failure(Cause::Fail(fault)),
        }
      })
    })
  })
}

fn close_workers(workers: Workers) -> Result<(), Unserved> {
  let Ok(exits) = workers.close();
  let mut failure = None;

  for (source, exit) in exits {
    let cause = match exit {
      Exit::Success(()) | Exit::Failure(Cause::Interrupt) => continue,
      Exit::Failure(cause) => Cause::Fail(Unserved::Source(source, Box::new(cause))),
    };
    failure = Some(match failure {
      None => cause,
      Some(earlier) => Cause::Sequential(Box::new(earlier), Box::new(cause)),
    });
  }

  worker_result(failure)
}

fn worker_result(failure: Option<Cause<Unserved>>) -> Result<(), Unserved> {
  match failure {
    None => Ok(()),
    Some(Cause::Fail(fault)) => Err(fault),
    Some(cause) => Err(Unserved::Scope(Box::new(cause))),
  }
}

fn run(
  listening: &UnixListener,
  services: &Services<
    '_,
    impl Clock,
    impl Fn(&EventGroup, Publisher) -> io::Result<Subscribed>,
    impl Fn(Observation),
  >,
  workers: &mut Workers,
  host: &mut impl Host,
) -> Result<Exit<(), Unserved>, Unserved> {
  let clock = services.configuration.clock;
  let waking = latch::pipe()
    .run(host.wakeups())
    .map_err(Unserved::Waking)?;
  let Latch { waiting, saying } = waking;
  let workspace_wake =
    run_shared(latch::duplicate_writer(), &saying).map_err(Unserved::Waking)?;
  let Ok((sources, published)) = publication_channel(saying);

  let Ok(latest) = stale();
  let serving = Serving {
    relay: Relay::default(),
    clients: BTreeMap::new(),
    sources,
    published,
    holding: &services.holding,
    workers,
    pending_resume: None,
    carried: 0,
    workspace: WorkspaceDesk {
      source: None,
      latest,
      line: String::new(),
      wake: workspace_wake,
    },
    trace: services.configuration.trace,
  };
  let watched_sources = Sources {
    listening,
    waiting: &waiting,
    stopped: services.configuration.stopped,
  };

  drive(serving, host, watched_sources, clock)
}

fn drive(
  serving: Serving<'_>,
  host: &mut impl Host,
  watched_sources: Sources<'_>,
  clock: &impl Clock,
) -> Result<Exit<(), Unserved>, Unserved> {
  let served = iterate((serving, host), |(mut serving_2, driver)| {
    let Ok(before_wait) = clock.elapsed();
    let ready = match ready(&serving_2, watched_sources, before_wait, driver) {
      Ok(ready) => ready,
      Err(fault) => return Ok(Step::Halt(Exit::Failure(Cause::Fail(fault)))),
    };
    let Ok(now) = clock.elapsed();
    let Ok(()) = dispatch(&mut serving_2, Input::Woke(now));

    for (watched, flags) in ready {
      match handle_ready(
        &mut serving_2,
        (watched, flags),
        now,
        &watched_sources,
        driver,
      ) {
        Ok(()) => {}
        Err(cause) => return Ok(Step::Halt(Exit::Failure(cause))),
      }
    }

    let Ok(()) = dispatch(&mut serving_2, Input::Delivery(Delivery::Drain));
    let Ok(()) = flush(&mut serving_2);

    Ok(Step::Again((serving_2, driver)))
  });

  run_served(served)
}

fn handle_ready(
  serving: &mut Serving<'_>,
  (watched, flags): (Watched, Conditions),
  now: Duration,
  sources: &Sources<'_>,
  host: &mut impl Host,
) -> Result<(), Cause<Unserved>> {
  match watched {
    Watched::Stop => return Err(Cause::Interrupt),
    Watched::Latch => return handle_wake(serving, sources, flags, host),
    Watched::Door => {
      let Ok(()) = let_in(serving, sources.listening, host.sockets());
    }
    Watched::Client(who) => {
      let Ok(()) = read_client(serving, who, flags, now, host.monotonic());
    }
  }

  Ok(())
}

fn handle_wake(
  serving: &mut Serving<'_>,
  sources: &Sources<'_>,
  flags: Conditions,
  host: &mut impl Host,
) -> Result<(), Cause<Unserved>> {
  let Ok(()) = latch::drain(sources.waiting).run(host.wakeups());
  let Ok(()) = dispatch(serving, Input::Delivery(Delivery::Queued));
  let Ok(()) = workspace_updates(serving);

  match Readiness::from(flags & (Conditions::CLOSED | Conditions::FAILED | Conditions::INVALID)) {
    Readiness::Idle => Ok(()),
    Readiness::Ready(_) => Err(Cause::Fail(Unserved::Waking(io::Error::from(
      ErrorKind::BrokenPipe,
    )))),
  }
}

fn run_served(
  served: core::result::Result<Exit<(), Unserved>, Endless>,
) -> Result<Exit<(), Unserved>, Unserved> {
  Ok(match served {
    Ok(exit) => exit,
    Err(Endless) => Exit::Success(()),
  })
}

#[derive(Clone, Copy)]
struct Sources<'a> {
  listening: &'a UnixListener,
  waiting: &'a std::os::fd::OwnedFd,
  stopped: Option<BorrowedFd<'a>>,
}

fn host_sources<'a>(
  sources: Sources<'a>,
  door: Door,
) -> Result<Vec<(Watched, WatchSource<'a>)>, Never> {
  let mut entries = Vec::new();

  match sources.stopped {
    Some(stop) => entries.push((
      Watched::Stop,
      WatchSource::from((stop, Conditions::READABLE)),
    )),
    None => {}
  }

  entries.push((
    Watched::Latch,
    WatchSource::from((sources.waiting, Conditions::READABLE)),
  ));

  match door {
    Door::Open | Door::Retrying => entries.push((
      Watched::Door,
      WatchSource::from((sources.listening, Conditions::READABLE)),
    )),
    Door::Resting => {}
  }

  Ok(entries)
}

fn ready(
  serving: &Serving<'_>,
  sources: Sources<'_>,
  now: Duration,
  polling: &mut impl descriptor_wait::Polling,
) -> Result<Vec<(Watched, Conditions)>, Unserved> {
  let door = serving.relay.door;
  let Ok(entries) = host_sources(sources, door);
  let (which, mut watch): (Vec<_>, Vec<_>) = entries
    .into_iter()
    .chain(serving.clients.iter().map(|(who, client)| {
      let flags = match (client.outbox.is_empty(), &client.workspace) {
        (true, WorkspaceWatch::Off | WorkspaceWatch::Current) => Conditions::READABLE,
        (false, _) | (true, WorkspaceWatch::Pending) => {
          Conditions::READABLE | Conditions::WRITABLE
        }
      };

      (
        Watched::Client(*who),
        WatchSource::from((client.connection.as_fd(), flags)),
      )
    }))
    .unzip();
  let Ok(due) = serving.relay.next_deadline();
  let request_wait = due.map(|due_2| due_2.within_limits_subtract(now));
  let Ok(breath) = breath(door, serving.relay.publishing, request_wait);

  match descriptor_wait::wait(&mut watch, breath).run(polling) {
    Ok(descriptor_wait::Wake::Ready) => {}
    Ok(descriptor_wait::Wake::TimedOut | descriptor_wait::Wake::Interrupted) => {
      return Ok(Vec::new());
    }
    Err(fault) => return Err(Unserved::Waiting(fault)),
  }

  Ok(
    which
      .into_iter()
      .zip(watch.iter().map(|fd| fd.observed))
      .reject(|(_, flags)| *flags == Conditions::EMPTY)
      .collect(),
  )
}

fn breath(
  door: Door,
  publishing: Publication,
  request_wait: Option<Duration>,
) -> Result<Option<Duration>, Never> {
  let service_wait = match (door, publishing) {
    (_, Publication::Queued) => Some(Duration::ZERO),
    (Door::Resting, Publication::Idle) => Some(BREATH),
    (Door::Open | Door::Retrying, Publication::Idle) => None,
  };

  Ok([request_wait, service_wait].into_iter().flatten().min())
}

fn let_in(
  serving: &mut Serving<'_>,
  listening: &UnixListener,
  sockets: &mut impl unix_stream::Listeners,
) -> Result<(), Never> {
  for _ in 0..ACCEPTS_PER_TURN {
    let fault = match unix_stream::accept(listening).run(sockets) {
      Ok((stream, _address)) => {
        let Ok(()) = arrived(serving, stream);

        continue;
      }
      Err(fault) => fault,
    };

    let Ok(refused) = refused(&fault);

    match refused {
      Rejected::Interrupted => continue,
      Rejected::Gone | Rejected::NotYet => {
        return dispatch(
          serving,
          Input::Admission(Admission::Rejected(refused, fault)),
        );
      }
    }
  }

  dispatch(serving, Input::Admission(Admission::AcceptedBatch))
}

fn dispatch(serving: &mut Serving<'_>, request: Input) -> Result<(), Never> {
  let Ok(work) = serving.relay.update(request);

  for effect in work {
    let Ok(()) = perform(serving, effect);
  }

  Ok(())
}

fn perform(serving: &mut Serving<'_>, effect: Work) -> Result<(), Never> {
  match effect {
    Work::Close(who) => return let_go(serving, who),
    Work::Warn(fault) => {
      console_core_logging::warn!("console-events: cannot accept connections, retrying: {fault}")
    }
    Work::Publish => {
      let Ok(status) = publish_pending(serving);
      let Ok(_) = serving
        .relay
        .update(Input::Delivery(Delivery::Published(status)));
    }
    Work::Hold(group) => return hold(serving, &group),
    Work::Replay(who, change) => {
      let Ok(spelled) = wire::encoded(&Message::Publish(change));
      let Ok(()) = send(serving, who, format!("{spelled}\n").as_bytes());
    }
  }

  Ok(())
}

fn arrived(serving: &mut Serving<'_>, stream: UnixStream) -> Result<(), Never> {
  let Ok(clients) = fixed_index(serving.clients.len());

  match clients.cmp(&u64::from(MAX_CLIENTS)) {
    Ordering::Equal | Ordering::Greater => return Ok(()),
    Ordering::Less => {}
  }

  match run_shared(
    unix_stream::stream_mode(unix_stream::Mode::Nonblocking),
    &stream,
  ) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!(
        "console-events: a program connected and could not be read: {fault}"
      );

      return Ok(());
    }
  }

  let Ok(who) = serving.relay.pool.joined();

  let _ = serving.clients.insert(
    who,
    Client {
      connection: stream,
      heard: Vec::new(),
      outbox: VecDeque::new(),
      workspace: WorkspaceWatch::Off,
    },
  );

  Ok(())
}

fn read_client(
  serving: &mut Serving<'_>,
  who: Who,
  flags: Conditions,
  now: Duration,
  monotonic: &impl MonotonicClock<Instant = console_waiting::clock::Instant>,
) -> Result<(), Never> {
  match Readiness::from(
    flags
      & (Conditions::READABLE | Conditions::CLOSED | Conditions::FAILED | Conditions::INVALID),
  ) {
    Readiness::Idle => return Ok(()),
    Readiness::Ready(_) => {}
  }

  read_frames(serving, who, now, monotonic)
}

fn read_frames(
  serving: &mut Serving<'_>,
  who: Who,
  now: Duration,
  monotonic: &impl MonotonicClock<Instant = console_waiting::clock::Instant>,
) -> Result<(), Never> {
  let mut buffer = [0_u8; 8 << 10];

  for _attempt in 0..READS_PER_TURN {
    let Ok(result) = next_read(serving.clients.get(&who), &mut buffer);

    match result {
      Ok(bytes) => {
        let Ok(()) = read_parts(serving, who, bytes, now, monotonic);
      }
      Err(Rejected::NotYet) => return Ok(()),
      Err(Rejected::Interrupted) => continue,
      Err(Rejected::Gone) => return let_go(serving, who),
    }
  }

  Ok(())
}

fn next_read<'a>(
  client: Option<&Client>,
  buffer: &'a mut [u8],
) -> Result<Result<&'a [u8], Rejected>, Never> {
  let socket = match client {
    Some(peer) => &peer.connection,
    None => return Ok(Err(Rejected::NotYet)),
  };

  Ok(
    match run_shared(unix_stream::read_available(buffer), socket) {
      Ok([]) => Err(Rejected::Gone),
      Ok(bytes) => Ok(bytes),
      Err(fault) => {
        let Ok(reason) = refused(&fault);

        Err(reason)
      }
    },
  )
}

fn read_parts(
  serving: &mut Serving<'_>,
  who: Who,
  bytes: &[u8],
  now: Duration,
  monotonic: &impl MonotonicClock<Instant = console_waiting::clock::Instant>,
) -> Result<(), Never> {
  for part in bytes.split_inclusive(|byte| *byte == b'\n') {
    let client = match serving.clients.get_mut(&who) {
      Some(client) => client,
      None => return Ok(()),
    };
    let decoded = frame(&mut client.heard, part, serving.trace);
    let update = match client.heard.as_slice() {
      [] => Input::Client(ClientEvent::Complete(who)),
      [_, ..] => Input::Client(ClientEvent::Partial(who, now)),
    };
    let Ok(_) = serving.relay.update(update);
    let Ok(()) = process_frame(serving, who, decoded, monotonic);
  }

  Ok(())
}

fn process_frame(
  serving: &mut Serving<'_>,
  who: Who,
  decoded: Result<Option<Frame>, FrameError>,
  monotonic: &impl MonotonicClock<Instant = console_waiting::clock::Instant>,
) -> Result<(), Never> {
  match decoded {
    Ok(Some(Frame::Legacy(message))) => {
      let Ok(()) = received(serving, who, message);
    }
    Ok(Some(Frame::Versioned { serial, request })) => {
      let Ok(()) = requested(serving, who, serial, request, monotonic);
    }
    Ok(None) => {}
    Err(FrameError::TooLong) => {
      console_core_logging::warn!("console-events: {who} exceeded the request limit");

      return let_go(serving, who);
    }
    Err(FrameError::Invalid) => {
      console_core_logging::warn!("console-events: {who} sent an invalid request");

      return let_go(serving, who);
    }
  }

  Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum FrameError {
  TooLong,
  Invalid,
}

struct RequestSerial(u64);

enum Frame {
  Legacy(Message),
  Versioned {
    serial: RequestSerial,
    request: Result<Request, ProtocolError>,
  },
}

fn frame(heard: &mut Vec<u8>, part: &[u8], trace: Trace) -> Result<Option<Frame>, FrameError> {
  let terminated = part.strip_suffix(b"\n");
  let bytes = match terminated {
    Some(bytes) => bytes,
    None => part,
  };
  let Ok(total) = fixed_index(heard.len().within_limits_add(bytes.len()));

  match total.cmp(&REQUEST_BYTES) {
    Ordering::Less | Ordering::Equal => heard.extend_from_slice(bytes),
    Ordering::Greater => return Err(FrameError::TooLong),
  }

  frame_with_terminated(heard, part, trace, terminated)
}

fn frame_with_terminated(
  heard: &mut Vec<u8>,
  part: &[u8],
  trace: Trace,
  terminated: Option<&[u8]>,
) -> Result<Option<Frame>, FrameError> {
  match (terminated, heard.is_empty()) {
    (None, _) | (Some(_), true) => return Ok(None),
    (Some(_), false) => {}
  }

  frame_continued(heard, part, trace)
}

fn frame_continued(
  heard: &mut Vec<u8>,
  part: &[u8],
  trace: Trace,
) -> Result<Option<Frame>, FrameError> {
  let _ = &part;
  let decoded = match std::str::from_utf8(heard) {
    Ok(line) => decode_request(line, trace),
    Err(_invalid_utf8) => Err(FrameError::Invalid),
  };
  heard.clear();

  decoded.map(Some)
}

fn decode_request(line: &str, trace: Trace) -> Result<Frame, FrameError> {
  match line.as_bytes() {
    [b'i', b'p', b'c', b' ', ..] => {
      let Ok(()) = ipc::trace_line(line, trace, ipc::Direction::Receive);
      Request::read(line)
        .map(|(serial, request)| Frame::Versioned {
          serial: RequestSerial(serial),
          request,
        })
        .map_err(|_malformed_header| FrameError::Invalid)
    }
    _ => {
      let Ok(message) = wire::decoded(line);

      message.map(Frame::Legacy).ok_or(FrameError::Invalid)
    }
  }
}

fn stale() -> Result<Published, Never> {
  Ok(Published {
    shell: None,
    payload: ipc::STALE_PAYLOAD.to_owned(),
    fresh_at: None,
  })
}

impl WorkspaceDesk {
  fn start(&mut self, workers: &mut Workers) -> Result<(), ProtocolError> {
    let vacant = match &mut self.source {
      Some(_) => return Ok(()),
      vacant @ None => vacant,
    };

    let wake = run_shared(latch::duplicate_writer(), &self.wake)
      .map_err(|_| ProtocolError::Unavailable)?;
    let (source, worker) = workspace::Subscription::start(wake).map_err(|fault| {
      console_core_logging::warn!("console-events: starting the workspace source: {fault}");
      ProtocolError::Unavailable
    })?;
    worker
      .fork_in(workers, Origin::Workspace)
      .map_err(|fault| {
        console_core_logging::warn!("console-events: starting the workspace worker: {fault}");
        ProtocolError::Unavailable
      })?;
    *vacant = Some(source);

    Ok(())
  }
}

fn requested(
  serving: &mut Serving<'_>,
  who: Who,
  serial: RequestSerial,
  request: Result<Request, ProtocolError>,
  monotonic: &impl MonotonicClock<Instant = console_waiting::clock::Instant>,
) -> Result<(), Never> {
  let reply = match request {
    Ok(request_2) => answer_request(serving, who, &serial, request_2, monotonic),
    Err(fault) => Err(fault),
  };
  let Ok(snapshot_bytes) = fixed_index(serving.workspace.line.len());
  let waiting = match serving.clients.get(&who) {
    Some(client) => {
      let Ok(waiting) = queued(client, snapshot_bytes);

      waiting
    }
    None => return Ok(()),
  };
  let line = reply_line(&serial, reply, waiting);

  send_reply(serving, who, line)
}

fn reply_line(
  serial: &RequestSerial,
  reply: Result<String, ProtocolError>,
  waiting: u64,
) -> Result<String, serde_json::Error> {
  let line = match reply {
    Ok(line) => line,
    Err(fault) => return Reply::Failure(fault).line(serial.0),
  };

  let Ok(bytes) = fixed_index(line.len());
  let limit = OUTBOX.within_limits_subtract(IPC_FAULT_RESERVE);

  match (
    bytes.cmp(&u64::from(ipc::REPLY_BYTES)),
    waiting.within_limits_add(bytes).cmp(&limit),
  ) {
    (std::cmp::Ordering::Greater, _) | (_, std::cmp::Ordering::Greater) => {
      Reply::Failure(ProtocolError::Overloaded).line(serial.0)
    }
    (
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal,
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal,
    ) => Ok(line),
  }
}

fn send_reply(
  serving: &mut Serving<'_>,
  who: Who,
  line: Result<String, serde_json::Error>,
) -> Result<(), Never> {
  match line {
    Ok(line_2) => {
      let Ok(()) = ipc::trace_line(&line_2, serving.trace, ipc::Direction::Send);

      send(serving, who, line_2.as_bytes())
    }
    Err(fault) => {
      console_core_logging::warn!("console-events: formatting IPC reply: {fault}");

      let_go(serving, who)
    }
  }
}

fn answer_request(
  serving: &mut Serving<'_>,
  who: Who,
  serial: &RequestSerial,
  request: Request,
  monotonic: &impl MonotonicClock<Instant = console_waiting::clock::Instant>,
) -> Result<String, ProtocolError> {
  match request {
    Request::Ping => Reply::Pong
      .line(serial.0)
      .map_err(|_not_serializable| ProtocolError::Unavailable),
    Request::GetWorkspace { max_age_ms } => {
      serving.workspace.start(serving.workers)?;
      let latest = &serving.workspace.latest;
      let current = latest.fresh_at.reject(|stamp| {
        let Ok(now) = run_shared(monotonic_time(), monotonic);
        let age = now.time_since_or_zero(*stamp);

        !(age <= Duration::from_millis(u64::from(max_age_ms)))
      });
      let payload = current.map_or(ipc::STALE_PAYLOAD, |_within_the_limit| {
        latest.payload.as_str()
      });

      let Ok(line) = ipc::workspace_frame(payload, serial.0);

      Ok(line)
    }
    Request::WatchWorkspace => answer_request_for_watch_workspace(serving, who, serial),
  }
}

fn answer_request_for_watch_workspace(
  serving: &mut Serving<'_>,
  who: Who,
  serial: &RequestSerial,
) -> Result<String, ProtocolError> {
  serving.workspace.start(serving.workers)?;
  let client = serving
    .clients
    .get_mut(&who)
    .ok_or(ProtocolError::Unavailable)?;
  client.workspace = WorkspaceWatch::Current;
  let Ok(line) = ipc::workspace_frame(&serving.workspace.latest.payload, serial.0);

  Ok(line)
}

fn workspace_updates(serving: &mut Serving<'_>) -> Result<(), Never> {
  for _publication in 0..4 {
    let outcome = serving
      .workspace
      .source
      .as_ref()
      .map(|source| source.updates.try_recv());
    let published = match outcome {
      Some(Ok(update)) => update,
      None | Some(Err(TryRecvError::Empty)) => break,
      Some(Err(TryRecvError::Disconnected)) => {
        serving.workspace.source = None;
        let Ok(lost) = stale();

        lost
      }
    };
    let Ok(()) = publish_workspace(serving, published);
  }

  Ok(())
}

fn publish_workspace(serving: &mut Serving<'_>, update: Published) -> Result<(), Never> {
  let Ok(encoded) = ipc::workspace_frame(&update.payload, 0);
  let Ok(size) = fixed_index(encoded.len());
  let (published, line) = match size.cmp(&u64::from(ipc::REPLY_BYTES)) {
    Ordering::Less | Ordering::Equal => (update, encoded),
    Ordering::Greater => {
      console_core_logging::warn!("console-events: workspace snapshot exceeded its wire limit");
      let Ok(lost) = stale();
      let Ok(smaller) = ipc::workspace_frame(&lost.payload, 0);

      (lost, smaller)
    }
  };
  let Ok(()) = ipc::trace_line(&line, serving.trace, ipc::Direction::Publish);
  let Ok(bytes) = fixed_index(line.len());
  let previous = std::mem::replace(&mut serving.workspace.latest, published);
  let Ok(()) = legacy_changes(serving, previous.shell.as_ref());
  serving.workspace.line = line;

  notify_watchers(serving, bytes)
}

fn legacy_changes(
  serving: &mut Serving<'_>,
  previous: Option<&console_compositor::native::Shell>,
) -> Result<(), Never> {
  let Ok(listening) = serving.relay.pool.listening(&EventGroup::Compositor);
  let changes = match (listening, &serving.workspace.latest.shell) {
    (true, Some(shell)) => shell.compatibility(previous),
    (_, None) if previous.is_some() => {
      return serving.relay.pool.forget(&EventGroup::Compositor);
    }
    (false, _) | (true, None) => return Ok(()),
  };
  match changes {
    Ok(events) => {
      for text in events {
        let Ok(()) = publish(
          serving,
          &Change {
            event_group: EventGroup::Compositor,
            text,
          },
        );
      }
    }
    Err(fault) => {
      console_core_logging::warn!("console-events: projecting desktop changes: {fault}")
    }
  }
  Ok(())
}

fn notify_watchers(serving: &mut Serving<'_>, bytes: u64) -> Result<(), Never> {
  let mut gone = Vec::new();

  for (who, client) in &mut serving.clients {
    match client.workspace {
      WorkspaceWatch::Off => {}
      WorkspaceWatch::Current | WorkspaceWatch::Pending => {
        let Ok(outbox) = fixed_index(client.outbox.len());

        match outbox.within_limits_add(bytes).cmp(&OUTBOX) {
          Ordering::Less | Ordering::Equal => client.workspace = WorkspaceWatch::Pending,
          Ordering::Greater => gone.push(*who),
        }
      }
    }
  }

  disconnect_slow_watchers(serving, gone)
}

fn disconnect_slow_watchers(serving: &mut Serving<'_>, gone: Vec<Who>) -> Result<(), Never> {
  for who in gone {
    let Ok(()) = let_go(serving, who);
  }

  Ok(())
}

fn let_go(serving: &mut Serving<'_>, who: Who) -> Result<(), Never> {
  let Ok(_) = serving.relay.update(Input::Client(ClientEvent::Gone(who)));
  let _ = serving.clients.remove(&who);

  Ok(())
}

fn received(serving: &mut Serving<'_>, who: Who, message: Message) -> Result<(), Never> {
  match message {
    Message::Subscribe(event_group) => {
      let first_desktop_listener = matches!(event_group, EventGroup::Compositor)
        && serving.workspace.latest.shell.is_some()
        && matches!(serving.relay.pool.listening(&event_group), Ok(false));
      if first_desktop_listener {
        let Ok(()) = serving.relay.pool.forget(&event_group);
      }
      let Ok(()) = dispatch(
        serving,
        Input::Subscription(Subscription::Subscribe(who, event_group)),
      );
      if first_desktop_listener {
        let Ok(()) = legacy_changes(serving, None);
      }
    }
    Message::Unsubscribe(group) => {
      return dispatch(
        serving,
        Input::Subscription(Subscription::Unsubscribe(who, group)),
      );
    }
    Message::Publish(_) => {
      console_core_logging::warn!("console-events: {who} tried to tell the pool something")
    }
  }

  Ok(())
}

fn hold(serving: &mut Serving<'_>, event_group: &EventGroup) -> Result<(), Never> {
  let held_now = match (serving.holding)(event_group, serving.sources.clone()) {
    Ok(held) => held,
    Err(fault) => {
      console_core_logging::warn!("console-events: starting {event_group:?}: {fault}");

      return Ok(());
    }
  };

  let Ok(()) = ensure_resume(serving, &held_now);

  match start_group(serving, event_group, held_now) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("console-events: starting {event_group:?}: {fault}")
    }
  }

  Ok(())
}

fn ensure_resume(serving: &mut Serving<'_>, held_now: &Subscribed) -> Result<(), Never> {
  match (held_now, serving.pending_resume) {
    (Subscribed::Hardware(_, clock), None) => {
      let started = start_resume(serving, *clock);

      match started {
        Ok(()) => serving.pending_resume = Some(()),
        Err(fault) => {
          console_core_logging::warn!("console-events: starting resume watch: {fault}")
        }
      }
    }
    (Subscribed::Hardware(_, _), Some(()))
    | (Subscribed::Yes | Subscribed::No | Subscribed::Desktop | Subscribed::Worker(_), _) => {}
  }

  Ok(())
}

fn start_resume(
  serving: &mut Serving<'_>,
  clock: console_core_effect::LiveClock,
) -> io::Result<()> {
  let worker = latch::LocalWakeups::run(crate::sources::resume::watch(
    clock,
    serving.sources.clone(),
  ))?;
  worker.fork_in(serving.workers, Origin::Resume)
}

fn start_group(
  serving: &mut Serving<'_>,
  event_group: &EventGroup,
  held_now: Subscribed,
) -> io::Result<()> {
  match held_now {
    Subscribed::Desktop => {
      serving
        .workspace
        .start(serving.workers)
        .map_err(|fault| io::Error::other(format!("{fault:?}")))?;
    }
    Subscribed::Yes => {}
    Subscribed::Worker(worker) | Subscribed::Hardware(worker, _) => {
      worker.fork_in(serving.workers, Origin::Group(event_group.clone()))?;
    }
    Subscribed::No => {
      let Ok(token) = wire::token(event_group);

      console_core_logging::warn!(
        "console-events: nothing here watches {token}, so anyone listening to it will \
                 hear nothing"
      );
      return Ok(());
    }
  }

  let Ok(_) = serving
    .relay
    .update(Input::Subscription(Subscription::Started(
      event_group.clone(),
    )));
  Ok(())
}

fn publish_pending(serving: &mut Serving<'_>) -> Result<Publication, Never> {
  for _publication in 0..PUBLICATIONS_PER_TURN {
    let change = match serving.published.try_recv() {
      Ok(change) => change,
      Err(TryRecvError::Empty | TryRecvError::Disconnected) => return Ok(Publication::Idle),
    };
    let Ok(()) = publish(serving, &change);

    match serving.carried.cmp(&BATCH) {
      Ordering::Equal | Ordering::Greater => return Ok(Publication::Queued),
      Ordering::Less => {}
    }
  }

  Ok(Publication::Queued)
}

fn publish(serving: &mut Serving<'_>, change: &Change) -> Result<(), Never> {
  let Ok(everyone) = serving.relay.pool.publish(change);

  match everyone.first() {
    Some(_someone_asked_for_this) => {}
    None => return Ok(()),
  }

  let Ok(spelled) = wire::encoded(&Message::Publish(change.clone()));
  let line = format!("{spelled}\n");

  for who in everyone {
    let Ok(()) = send(serving, who, line.as_bytes());
  }

  Ok(())
}

fn send(serving: &mut Serving<'_>, who: Who, line: &[u8]) -> Result<(), Never> {
  let Ok(snapshot_bytes) = fixed_index(serving.workspace.line.len());
  let client = match serving.clients.get_mut(&who) {
    Some(client) => client,
    None => return Ok(()),
  };
  let Ok(waiting) = queued(client, snapshot_bytes);
  let Ok(bytes) = fixed_index(line.len());

  match waiting.within_limits_add(bytes).cmp(&OUTBOX) {
    Ordering::Greater => {
      console_core_logging::warn!("console-events: {who} exceeded its outbox budget");

      return let_go(serving, who);
    }
    Ordering::Less | Ordering::Equal => {}
  }

  client.outbox.extend(line.iter().copied());
  serving.carried = serving.carried.within_limits_add(bytes);

  Ok(())
}

fn queued(client: &Client, snapshot_bytes: u64) -> Result<u64, Never> {
  let pending = match client.workspace {
    WorkspaceWatch::Pending => snapshot_bytes,
    WorkspaceWatch::Current | WorkspaceWatch::Off => 0,
  };
  let Ok(outbox) = fixed_index(client.outbox.len());

  Ok(outbox.within_limits_add(pending))
}

fn flush(serving: &mut Serving<'_>) -> Result<(), Never> {
  serving.carried = 0;

  let mut gone: Vec<Who> = Vec::new();

  for (who, client) in &mut serving.clients {
    let Ok(wrote) = wrote(client, &serving.workspace.line);

    match wrote {
      Wrote::Retained => {}
      Wrote::Gone => gone.push(*who),
    }
  }

  for who in gone {
    let Ok(()) = let_go(serving, who);
  }

  Ok(())
}

enum Wrote {
  Retained,
  Gone,
}

fn wrote(client: &mut Client, newest: &str) -> Result<Wrote, Never> {
  match (client.outbox.is_empty(), &client.workspace) {
    (true, WorkspaceWatch::Pending) => {
      client.outbox.extend(newest.as_bytes().iter().copied());
      client.workspace = WorkspaceWatch::Current;
    }
    (true, WorkspaceWatch::Off | WorkspaceWatch::Current) => return Ok(Wrote::Retained),
    (false, _) => {}
  }

  flush_outbox(client)
}

fn write_failure(fault: &std::io::Error) -> Result<Wrote, Never> {
  Ok(match refused(fault) {
    Ok(Rejected::NotYet | Rejected::Interrupted) => Wrote::Retained,
    Ok(Rejected::Gone) => Wrote::Gone,
  })
}

fn flush_outbox(client: &mut Client) -> Result<Wrote, Never> {
  let (head, tail) = client.outbox.as_slices();
  let Ok(head_size) = fixed_index(head.len());
  let Ok(tail_size) = fixed_index(tail.len());
  let head_bytes = head_size.min(WRITE_BYTES);
  let tail_bytes = tail_size.min(WRITE_BYTES.within_limits_subtract(head_bytes));
  let Ok(head_end) = index(head_bytes);
  let Ok(tail_end) = index(tail_bytes);
  let (first, second) = match (head.get(..head_end), tail.get(..tail_end)) {
    (Some(first), Some(second)) => (first, second),
    _ => return Ok(Wrote::Gone),
  };
  let batch = [IoSlice::new(first), IoSlice::new(second)];

  Ok(
    match run_shared(
      unix_stream::write_vectored_available(&batch),
      &client.connection,
    ) {
      Ok(0) => Wrote::Gone,
      Ok(many) => {
        drop(client.outbox.drain(..many));

        Wrote::Retained
      }
      Err(fault) => return write_failure(&fault),
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn asynchronous_publication_resumes_when_a_slot_opens() -> Result<(), Box<dyn std::error::Error>>
  {
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let Ok((say, events)) = publication_channel(wake.saying);
    fill_publications(&say)?;
    let Ok((send, parked)) = wait_for_publication(say);
    let running = console_core_effect::Runtime::default().start(send, ())?;

    parked.recv_timeout(Duration::from_secs(2))?;
    let next = events.try_recv()?;
    assert_eq!(next.text, "earlier");
    assert!(matches!(running.wait(), Exit::Success(())));
    let Ok(queued) = events.try_iter();
    let remaining = queued.map(|change| change.text).collect::<Vec<_>>();
    let Ok(remaining_count) = console_core_number_conversion::fitted::<_, u32>(remaining.len());
    assert_eq!(remaining_count, PUBLICATION_CAPACITY);
    assert_eq!(remaining.last().map(String::as_str), Some("later"));
    Ok(())
  }

  #[test]
  fn interrupting_a_blocked_publication_leaves_the_queue_intact()
  -> Result<(), Box<dyn std::error::Error>> {
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let Ok((say, events)) = publication_channel(wake.saying);
    fill_publications(&say)?;
    let Ok((send, parked)) = wait_for_publication(say);
    let running = console_core_effect::Runtime::default().start(send, ())?;

    parked.recv_timeout(Duration::from_secs(2))?;
    let Ok(()) = running.interrupt();
    assert!(matches!(running.wait(), Exit::Failure(Cause::Interrupt)));
    let Ok(queued) = events.try_iter();
    let remaining = queued.map(|change| change.text).collect::<Vec<_>>();
    let Ok(remaining_count) = console_core_number_conversion::fitted::<_, u32>(remaining.len());
    assert_eq!(remaining_count, PUBLICATION_CAPACITY);
    assert!(remaining.iter().all(|change| change == "earlier"));
    Ok(())
  }

  fn fill_publications(say: &Publisher) -> Result<(), TrySendError<Change>> {
    for _ in 0..PUBLICATION_CAPACITY {
      say.try_send(Change {
        event_group: EventGroup::Compositor,
        text: String::from("earlier"),
      })?;
    }

    Ok(())
  }

  type PendingPublication = (
    console_core_effect::Effect<(), SendError<Change>>,
    Receiver<()>,
  );

  fn wait_for_publication(say: Publisher) -> Result<PendingPublication, Never> {
    use std::future::{Future, poll_fn};
    use std::task::Poll;

    let (park, parked) = sync_channel(1);
    let send = console_core_effect::Effect::from_async(move |_| {
      let publisher = say.clone();
      let notify = park.clone();
      async move {
        let change = Change {
          event_group: EventGroup::Compositor,
          text: String::from("later"),
        };
        let mut sending = std::pin::pin!(publisher.send_async(change));
        poll_fn(move |cx| match sending.as_mut().poll(cx) {
          Poll::Ready(result) => Poll::Ready(result),
          Poll::Pending => match notify.try_send(()) {
            Ok(()) | Err(TrySendError::Full(())) | Err(TrySendError::Disconnected(())) => {
              Poll::Pending
            }
          },
        })
        .await
      }
    });
    Ok((send, parked))
  }

  #[test]
  fn stopping_preserves_a_named_source_cleanup_failure() -> io::Result<()> {
    let stop = latch::LocalWakeups::run(latch::pipe())?;
    let Ok(worker) = crate::sources::Worker::new(stop.saying, || {
      Exit::Failure(Cause::Sequential(
        Box::new(Cause::Interrupt),
        Box::new(Cause::Fail(io::Error::other("cleanup failed"))),
      ))
    });
    let Ok(resource) = acquire_release(
      |_: &mut ()| Ok(Workers::default()),
      |workers, _exit: &Exit<(), Unserved>| close_workers(workers),
    );
    let ended = resource.scoped(&mut (), |_, workers| {
      match worker.fork_in(workers, Origin::Group(EventGroup::Compositor)) {
        Ok(()) => {}
        Err(fault) => return Exit::Failure(Cause::Fail(Unserved::Waking(fault))),
      }

      Exit::Failure(Cause::Interrupt)
    });

    assert!(matches!(
      ended,
      Exit::Failure(Cause::Sequential(relay, source))
        if matches!((relay.as_ref(), source.as_ref()), (Cause::Interrupt, Cause::Fail(Unserved::Source(Origin::Group(EventGroup::Compositor), failure))) if matches!(failure.as_ref(), Cause::Sequential(worker_exit, cleanup) if matches!((worker_exit.as_ref(),cleanup.as_ref()), (Cause::Interrupt, Cause::Fail(fault)) if fault.to_string() == "cleanup failed")))
    ));

    Ok(())
  }

  #[test]
  fn frames_are_bounded_before_appending_and_survive_read_boundaries() {
    let mut partial = Vec::new();
    assert!(matches!(
      frame(&mut partial, b"subsc", Trace::Disabled),
      Ok(None)
    ));
    assert!(matches!(
      frame(&mut partial, b"ribe sound\n", Trace::Disabled),
      Ok(Some(Frame::Legacy(Message::Subscribe(EventGroup::Sound))))
    ));
    assert!(partial.is_empty());

    let maximum = [b'x'; 16 << 10];
    assert!(matches!(
      frame(&mut partial, &maximum, Trace::Disabled),
      Ok(None)
    ));
    assert!(matches!(
      frame(&mut partial, b"more", Trace::Disabled),
      Err(FrameError::TooLong)
    ));
    assert_eq!(partial.len(), maximum.len());
  }
}
