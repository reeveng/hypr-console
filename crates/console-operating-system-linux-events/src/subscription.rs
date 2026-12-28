//! The other end: a program asking the pool to tell it things.
//!
//! What comes back is a channel carrying the same [`Change`] a program's own
//! subscription handed it, so moving one over is a change of what it opens
//! rather than of how it is written.
//!
//! **It re-subscribes on every reconnection, and that is the point.** A pool
//! that was restarted knows nothing about who was listening to it, and a
//! program that subscribed once at start would go quiet for ever without
//! saying so. Re-subscribing also asks for the replay again, which is right:
//! after a gap, what a program wants is what is true now rather than the next
//! thing to change.
//!
//! **What is wanted can change while it is being received.** A panel that has
//! gone behind something wants nothing until it comes back, and the whole of
//! the pool's saving is in that: a listener that stays connected and quiet is a
//! handheld that stays asleep. So the event groups are held rather than taken
//! once, [`Subscriber::also`] and [`Subscriber::not`] write a `listen` or a
//! `stop-listening` down the connection that is already open, and the
//! reconnection asks for whatever is wanted at the moment it gets in. Coming
//! back is nothing more than asking again, because the pool replays the last
//! word on a event group to whoever has just subscribed -- so a panel that is
//! uncovered knows the volume without waiting for someone to change it.
//!
//! **Getting in is itself worth receiving.** A subscriber that was away has
//! missed whatever happened while it was, and for an event group where the last
//! word is the whole answer the replay says so by itself -- but for one where
//! the words are *something changed, ask again*, a gap is a reading that is
//! quietly out of date and nothing arrives to correct it. So
//! [`Received::Connected`] is said each time the subscription is made, which is
//! what every watch this replaced did when it connected. Whoever does not need
//! it matches it and does nothing, because the replay is already on its way
//! behind it.
//!
//! **The channel outlives every connection to the pool.** The sender is kept
//! here as well as in the thread that reconnects, so a program waiting on the
//! words is told nothing while the pool is down rather than told that the
//! channel has gone -- which is the difference between a wait and a spin. It is
//! also why a program that wants no event groups at all can still wait here:
//! the nothing it receives is the same nothing, and the pool is not asked for a
//! connection until something is wanted.
//!
//! **The two halves come apart.** A receiver is read by one thread, and a
//! program that sleeps on something other than this channel -- a panel asleep
//! in `poll` on its compositor -- wants a thread of its own blocked on the
//! words while it goes on choosing what it wants to hear. So [`Subscriber::split`]
//! hands back the [`Subscriptions`] and the receiver separately, and each goes
//! to whoever does that half.

use console_core_effect::portable::Effect;
use console_core_time::Duration;
use console_operating_system_linux_interprocess_communication::unix_stream::LocalSocket;
use std::collections::BTreeSet;
use std::io::{BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use console_core_bounded_reads::{Line, LineEnding, LinePart};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_reconnect::{Round, Wait, retry};
use console_program_contract::{Change, EventGroup};
use console_program_lifetime::threads::{Exit, Fiber, LocalThreads};
use console_waiting::clock::{Clock, LiveClock};

use super::place;
use console_events_wire::Message;
use console_operating_system_linux_interprocess_communication::unix_stream::receive_line;

#[doc = "Uses no services."]
mod lifecycle;
use lifecycle::{Connection, Request, State, Work};

pub struct Subscriber {
  subscriptions: Subscriptions,
  receiver: Receiver<Received>,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Subscriptions is the sole permanent owner of the desired groups and writer. The reconnect worker keeps a weak handle and only borrows this state for bounded operations"
  )
)]
pub struct Subscriptions {
  #[doc = "Drop the shared writer first so closing the socket wakes a blocked reader. The reader can temporarily own Wanted, but must never own its own join handle."]
  desired: Arc<Mutex<Wanted>>,
  worker: std::sync::OnceLock<Fiber<SyncSender<()>, (), Never>>,
  at: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Received {
  Connected,
  Event(Change),
}

struct Wanted {
  state: State<UnixStream>,
  destination: Option<Destination>,
}

enum Destination {
  Mailbox(SyncSender<Received>),
  Callback(Box<dyn Fn(Received) -> Delivery + Send + Sync>),
}

impl Wanted {
  fn change(&mut self, request: Request<UnixStream>) -> Result<Option<Work<UnixStream>>, Never> {
    let Ok(effect) = self.state.update(request);

    match effect {
      Some(Work::Send(message)) => self.change_send(&message),
      shutdown @ Some(Work::Shutdown(_)) => {
        let Ok(()) = close_connection(shutdown);
        Ok(None)
      }
      other @ (Some(Work::Start | Work::Replay) | None) => Ok(other),
    }
  }

  fn change_send(&mut self, message: &Message) -> Result<Option<Work<UnixStream>>, Never> {
    let Ok(spelled) = console_events_wire::encoded(message);
    let stream = match &mut self.state.connection {
      Connection::Established(stream) => stream,
      Connection::Dormant | Connection::Reconnecting | Connection::Closed => return Ok(None),
    };

    match writeln!(stream, "{spelled}") {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("console-events: updating a subscription: {fault}");
        let Ok(shutdown) = self.state.update(Request::Lost);
        let Ok(()) = close_connection(shutdown);
      }
    }

    Ok(None)
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the reconnect worker must notice when the sole Subscriptions owner is gone without extending that owner's lifetime"
  )
)]
type Reconnect = Weak<Mutex<Wanted>>;

const WRITE_DEADLINE: Duration = Duration::from_millis(150);
const REPLY_DEADLINE: Duration = Duration::from_secs(1);
const DELIVERY_RETRY: Duration = Duration::from_millis(25);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desired {
  Some,
  None,
}

impl Subscriber {
  pub fn received(&self) -> Result<&Receiver<Received>, Never> {
    Ok(&self.receiver)
  }

  pub fn desired(&self) -> Result<Desired, Never> {
    self.subscriptions.desired()
  }

  pub fn subscribe(&self, event_group: &EventGroup) -> Result<(), Never> {
    self.subscriptions.subscribe(event_group)
  }

  pub fn unsubscribe(&self, event_group: &EventGroup) -> Result<(), Never> {
    self.subscriptions.unsubscribe(event_group)
  }

  pub fn split(self) -> Result<(Subscriptions, Receiver<Received>), Never> {
    Ok((self.subscriptions, self.receiver))
  }
}

impl Subscriptions {
  pub fn desired(&self) -> Result<Desired, Never> {
    let Ok(wanted) = lock(&self.desired);

    Ok(match wanted.state.groups.len() {
      0 => Desired::None,
      1.. => Desired::Some,
    })
  }

  pub fn subscribe(&self, event_group: &EventGroup) -> Result<(), Never> {
    let Ok(mut wanted) = lock(&self.desired);

    let Ok(work) = wanted.change(Request::Subscribe(event_group.clone()));
    let at = match (&self.at, work) {
      (Some(at), Some(Work::Start)) => at,
      _ => return Ok(()),
    };

    #[cfg_attr(
      dylint_lib = "explicit081_no_shared_ownership",
      expect(
        explicit081_no_shared_ownership,
        reason = "the reconnect worker holds a weak observation of the sole Subscriptions owner"
      )
    )]
    let owner = Arc::downgrade(&self.desired);
    let at_2 = at.clone();
    let destination = match wanted.destination.take() {
      Some(destination) => destination,
      None => return Ok(()),
    };
    let (stop, stopped) = sync_channel(0);
    let (to_worker, start_work) = sync_channel(1);

    match LocalThreads::run(Fiber::start(stop, move || {
      let output = match start_work.recv_timeout(REPLY_DEADLINE) {
        Ok(delivery) => delivery,
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
          return Exit::Success(());
        }
      };
      let Ok(clock) = LiveClock::started();
      let Ok(()) = retry(
        || {
          let Ok(round) = round(&at_2, &owner, &output, &stopped);
          round
        },
        || clock.elapsed(),
        |gap| match stopped.recv_timeout(gap) {
          Err(RecvTimeoutError::Timeout) => Wait::Elapsed,
          Ok(()) | Err(RecvTimeoutError::Disconnected) => Wait::Interrupted,
        },
      );

      Exit::Success(())
    })) {
      Ok(worker) => match to_worker.try_send(destination) {
        Ok(()) => {
          let Ok(_) = wanted.change(Request::Started);
          let _running = self.worker.get_or_init(|| worker);
        }
        Err(TrySendError::Full(recovered) | TrySendError::Disconnected(recovered)) => {
          wanted.destination = Some(recovered);
          console_core_logging::warn!(
            "console-events: reconnect worker could not take its destination"
          );
        }
      },
      Err(fault) => {
        wanted.destination = Some(destination);
        console_core_logging::warn!("console-events: starting reconnect worker: {fault}");
      }
    }

    Ok(())
  }

  pub fn unsubscribe(&self, event_group: &EventGroup) -> Result<(), Never> {
    let Ok(mut wanted) = lock(&self.desired);

    let Ok(_) = wanted.change(Request::Unsubscribe(event_group.clone()));
    Ok(())
  }
}

impl Drop for Wanted {
  fn drop(&mut self) {
    let Ok(connection) = self.state.update(Request::Stop);
    let Ok(()) = close_connection(connection);
  }
}

pub enum Endpoint<'a> {
  Default,
  Path(&'a Path),
}

pub trait Service {
  fn connect(
    &mut self,
    endpoint: Endpoint<'_>,
    event_groups: &[EventGroup],
  ) -> Result<Subscriber, Never>;
}

pub trait CallbackService {
  fn connect_with(
    &mut self,
    endpoint: Endpoint<'_>,
    event_groups: &[EventGroup],
    receive: impl Fn(Received) -> Delivery + Send + Sync + 'static,
  ) -> Result<Subscriptions, Never>;
}

pub struct LocalSubscriptions;

impl LocalSubscriptions {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl Service for LocalSubscriptions {
  fn connect(
    &mut self,
    endpoint: Endpoint<'_>,
    event_groups: &[EventGroup],
  ) -> Result<Subscriber, Never> {
    let (sender, receiver) = sync_channel(256);
    let Ok(at) = socket(endpoint);
    let Ok(subscriptions) = started(at, event_groups, Destination::Mailbox(sender));

    Ok(Subscriber {
      subscriptions,
      receiver,
    })
  }
}

impl CallbackService for LocalSubscriptions {
  fn connect_with(
    &mut self,
    endpoint: Endpoint<'_>,
    event_groups: &[EventGroup],
    receive: impl Fn(Received) -> Delivery + Send + Sync + 'static,
  ) -> Result<Subscriptions, Never> {
    let Ok(at) = socket(endpoint);
    started(at, event_groups, Destination::Callback(Box::new(receive)))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn connect<ServiceProvider: Service>(
  event_groups: &[EventGroup],
) -> impl Effect<Subscriber, Never, ServiceProvider> {
  move |service: &mut ServiceProvider| service.connect(Endpoint::Default, event_groups)
}

fn socket(endpoint: Endpoint<'_>) -> Result<Option<PathBuf>, Never> {
  Ok(match endpoint {
    Endpoint::Path(at) => Some(at.to_path_buf()),
    Endpoint::Default => match console_core_places::LocalPlaces::run(place::socket()) {
      Ok(at) => Some(at),
      Err(fault) => {
        console_core_logging::warn!("console-events: {fault}, so there is no pool to ask");
        None
      }
    },
  })
}

#[doc = "Deliver directly on the subscription worker. The receiver must return without blocking."]
#[must_use = "this effect does nothing until it is run"]
pub fn connect_with<'a, ServiceProvider: CallbackService>(
  endpoint: Endpoint<'a>,
  event_groups: &'a [EventGroup],
  receive: impl Fn(Received) -> Delivery + Send + Sync + 'static,
) -> impl Effect<Subscriptions, Never, ServiceProvider> + 'a {
  move |service: &mut ServiceProvider| service.connect_with(endpoint, event_groups, receive)
}

#[must_use = "this effect does nothing until it is run"]
pub fn connect_at<ServiceProvider: Service>(
  socket: &Path,
  event_groups: &[EventGroup],
) -> impl Effect<Subscriber, Never, ServiceProvider> {
  move |service: &mut ServiceProvider| service.connect(Endpoint::Path(socket), event_groups)
}

fn started(
  at: Option<PathBuf>,
  event_groups: &[EventGroup],
  destination: Destination,
) -> Result<Subscriptions, Never> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the subscriptions owner needs a weak reference for its reconnect worker and retains the only permanent strong reference"
    )
  )]
  let subscriptions = Subscriptions {
    desired: Arc::new(Mutex::new(Wanted {
      state: State::default(),
      destination: Some(destination),
    })),
    worker: std::sync::OnceLock::new(),
    at,
  };

  for event_group in event_groups {
    #[cfg_attr(
      dylint_lib = "explicit043_no_unmatched_listen",
      allow(
        explicit043_no_unmatched_listen,
        reason = "the event groups the connection is opened with, which it is stopped listening by being dropped -- the pair this rule is about is an event group added part way through a life that goes on"
      )
    )]
    let Ok(()) = subscriptions.subscribe(event_group);
  }

  Ok(subscriptions)
}

enum Interest {
  Active,
  Gone,
}

fn interest(desired: &Reconnect) -> Result<Interest, Never> {
  let owner = match desired.upgrade() {
    Some(owner) => owner,
    None => return Ok(Interest::Gone),
  };
  let Ok(wanted) = lock(&owner);

  Ok(match wanted.state.connection {
    Connection::Closed => Interest::Gone,
    Connection::Dormant | Connection::Reconnecting | Connection::Established(_) => {
      Interest::Active
    }
  })
}

fn open_connection(socket: &Path) -> std::io::Result<UnixStream> {
  let stream =
    console_operating_system_linux_interprocess_communication::unix_stream::connect(socket)
      .run(&mut LocalSocket)?;
  stream.set_write_timeout(Some(WRITE_DEADLINE))?;

  Ok(stream)
}

fn round(
  socket: &Path,
  desired: &Reconnect,
  destination: &Destination,
  stopped: &Receiver<()>,
) -> Result<Round, Never> {
  let Ok(interest) = interest(desired);

  match interest {
    Interest::Gone => return Ok(Round::Finished),
    Interest::Active => {}
  }

  let stream = match open_connection(socket) {
    Ok(stream) => stream,
    Err(fault) => {
      console_core_logging::trace!(
        "console-events: connecting to {}: {fault}",
        socket.display()
      );

      return Ok(Round::Another);
    }
  };
  let reading = match stream.try_clone() {
    Ok(reading) => reading,
    Err(fault) => {
      console_core_logging::warn!("console-events: keeping a socket for reading: {fault}");

      return Ok(Round::Another);
    }
  };
  let Ok(subscribed) = subscribed(desired, stream);

  match subscribed {
    SubscribeResult::Subscribed => read_events(reading, desired, destination, stopped),
    SubscribeResult::Rejected => Ok(Round::Another),
    SubscribeResult::Closed => Ok(Round::Finished),
  }
}

#[derive(Copy, Clone)]
pub enum Delivery {
  Sent,
  Closed,
}

fn deliver(
  desired: &Reconnect,
  destination: &Destination,
  stopped: &Receiver<()>,
  event: Received,
) -> Result<Delivery, Never> {
  let delivered = iterate(event, |pending| {
    let Ok(interest) = interest(desired);

    match interest {
      Interest::Gone => return Ok(Step::Halt(Delivery::Closed)),
      Interest::Active => {}
    }

    let sender = match destination {
      Destination::Mailbox(sender) => sender,
      Destination::Callback(receive) => return Ok(Step::Halt(receive(pending))),
    };

    Ok(match sender.try_send(pending) {
      Ok(()) => Step::Halt(Delivery::Sent),
      Err(TrySendError::Disconnected(_)) => Step::Halt(Delivery::Closed),
      Err(TrySendError::Full(queued)) => match stopped.recv_timeout(DELIVERY_RETRY) {
        Err(RecvTimeoutError::Timeout) => Step::Again(queued),
        Ok(()) | Err(RecvTimeoutError::Disconnected) => Step::Halt(Delivery::Closed),
      },
    })
  });

  deliver_with_delivered(delivered)
}

fn deliver_with_delivered(
  delivered: Result<Delivery, console_core_iteration::Endless>,
) -> Result<Delivery, Never> {
  Ok(match delivered {
    Ok(done) => done,
    Err(fault) => {
      console_core_logging::error!("console-events: forwarding stopped: {fault}");

      Delivery::Closed
    }
  })
}

fn read_events(
  reading: UnixStream,
  desired: &Reconnect,
  destination: &Destination,
  stopped: &Receiver<()>,
) -> Result<Round, Never> {
  let Ok(connected) = deliver(desired, destination, stopped, Received::Connected);

  match connected {
    Delivery::Sent => {}
    Delivery::Closed => return retired(desired),
  }

  let mut input = BufReader::new(reading);
  let Ok(mut frame) = Line::new(console_events_wire::REPLY_BYTES, LineEnding::Required);

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "this worker owns a persistent subscription and closes it on source errors or when delivery is retired"
    )
  )]
  'reading: loop {
    match receive_line(&mut frame, None, REPLY_DEADLINE).run(&mut input) {
      Ok(LinePart::Complete) => {}
      Ok(LinePart::End | LinePart::Partial) => break 'reading,
      Err(fault) => {
        console_core_logging::debug!("console-events: reading from the pool: {fault}");

        break 'reading;
      }
    }

    let Ok(bytes) = frame.bytes();
    let line = match std::str::from_utf8(bytes) {
      Ok(line) => match line.strip_suffix('\r') {
        Some(stripped) => stripped,
        None => line,
      },
      Err(fault) => {
        console_core_logging::debug!("console-events: decoding a reply from the pool: {fault}");

        break 'reading;
      }
    };
    let Ok(message) = console_events_wire::decoded(line);

    match message {
      Some(Message::Publish(change)) => {
        let Ok(delivered) = deliver(desired, destination, stopped, Received::Event(change));

        match delivered {
          Delivery::Sent => {}
          Delivery::Closed => return retired(desired),
        }
      }
      Some(Message::Subscribe(_) | Message::Unsubscribe(_)) | None => {}
    }
  }

  disconnected(desired)
}

fn disconnected(desired: &Reconnect) -> Result<Round, Never> {
  let owner = match desired.upgrade() {
    Some(owner) => owner,
    None => return Ok(Round::Finished),
  };
  let Ok(mut wanted) = lock(&owner);

  let Ok(_) = wanted.change(Request::Lost);
  Ok(match wanted.state.connection {
    Connection::Closed => Round::Finished,
    Connection::Dormant | Connection::Reconnecting | Connection::Established(_) => Round::Another,
  })
}

fn retired(desired: &Reconnect) -> Result<Round, Never> {
  let owner = match desired.upgrade() {
    Some(owner) => owner,
    None => return Ok(Round::Finished),
  };
  let ended = {
    let Ok(mut wanted) = lock(&owner);

    let Ok(work) = wanted.state.update(Request::Stop);
    work
  };
  let Ok(()) = close_connection(ended);

  Ok(Round::Finished)
}

enum SubscribeResult {
  Subscribed,
  Rejected,
  Closed,
}

fn subscribed(desired: &Reconnect, mut stream: UnixStream) -> Result<SubscribeResult, Never> {
  let owner = match desired.upgrade() {
    Some(owner) => owner,
    None => return Ok(SubscribeResult::Closed),
  };
  let Ok(mut wanted) = lock(&owner);

  let Ok(work) = wanted.change(Request::Connected);

  match work {
    Some(Work::Replay) => {}
    None | Some(Work::Start | Work::Send(_) | Work::Shutdown(_)) => {
      return Ok(SubscribeResult::Closed);
    }
  }

  for event_group in &wanted.state.groups {
    let Ok(spelled) = console_events_wire::encoded(&Message::Subscribe(event_group.clone()));

    match writeln!(stream, "{spelled}") {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("console-events: replaying subscriptions: {fault}");

        return Ok(SubscribeResult::Rejected);
      }
    }
  }

  let Ok(_) = wanted.change(Request::Replayed(stream));

  Ok(SubscribeResult::Subscribed)
}

fn close_connection(work: Option<Work<UnixStream>>) -> Result<(), Never> {
  match work {
    Some(Work::Shutdown(stream)) => match stream.shutdown(Shutdown::Both) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::trace!("console-events: closing a subscription: {fault}")
      }
    },
    None | Some(Work::Start | Work::Send(_) | Work::Replay) => {}
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the two owners never invoke caller code under the guard. Each section updates the desired groups or performs socket writes with a write timeout"
  )
)]
fn lock(wanted: &Mutex<Wanted>) -> Result<MutexGuard<'_, Wanted>, Never> {
  Ok(match wanted.lock() {
    Ok(held) => held,
    Err(poisoned) => poisoned.into_inner(),
  })
}
