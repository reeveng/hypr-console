//! The socket the messages go down, and the four sentences that open it.
//!
//! A session bus is a unix socket named by `DBUS_SESSION_BUS_ADDRESS`, and
//! everything that happens on it happens after a short conversation in
//! plain text: a nul byte, `AUTH EXTERNAL` with this process's user id in
//! hexadecimal, and `BEGIN`. The nul byte is not a formality -- it is how the
//! other end knows to look at the credentials the kernel attached to the
//! connection -- and after `BEGIN` not one byte of text is spoken again.
//!
//! The system bus is the same conversation at another address. The
//! specification gives it one when `DBUS_SYSTEM_BUS_ADDRESS` is unset, which
//! the session bus does not have, so an unset variable is a session bus that
//! is not there and a system bus that is where it always is. bluez lives on
//! the system bus, and the agent a pairing needs is a name on it rather than
//! on anybody's session.
//!
//! Two calls follow that are not this desktop's. `Hello` is how a connection
//! learns the name the bus has given it, and it is mandatory: a bus refuses
//! everything else until it has been asked. `RequestName` is the one that
//! matters here, and it is asked with the two flags that say what taking a
//! name means -- replace whoever holds it, and do not stand in a queue behind
//! them. A daemon that queued would come up looking like it had worked and
//! would draw nothing, because the notifications would be going to whoever was
//! already there.
//!
//! **A call waits for its own answer.** `call` says a message and reads until
//! the reply carrying its serial comes back. Signals and inbound calls wait
//! in a bounded inbox for the receive owner. What comes back is the
//! answer whether it is a result or an error, since a service's error is a
//! sentence in the service's own vocabulary and the crate that speaks it is the
//! one that reads it. `Hello` and `RequestName` are the bus's own, and an error
//! from either is the bus refusing. `subscribe` is the third of the bus's own:
//! `AddMatch`, which is how a connection asks to hear signals that were not
//! addressed to it.
//!
//! A listener can wait for the first byte of a message until the socket closes.
//! Once a message starts, it has a deadline. Calls use one deadline from send
//! through reply, including any unrelated messages received in between.
//! A dispatcher owns one reader and matches a bounded set of pending calls.
//!
//! **A message is read in two goes.** The first sixteen bytes say how long the
//! rest is -- the header fields and the body each carry their own length --
//! so there is no scanning for a boundary and no buffer of leftovers: what is
//! read is exactly one message, every time.

mod dispatch;

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use console_operating_system::unix_stream::LocalSocket;
use console_operating_system_descriptors::{IoCondition, classify_io};
use console_operating_system_waiting::clock::Instant;
use std::collections::VecDeque;
use std::io;
use std::net::Shutdown;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;

pub use console_core_effect::portable::Effect;
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index};
use console_core_state_machine::SingleEffectMachine;
use console_core_synchronization::TimedMutex;
use console_operating_system_descriptors::{Conditions, Readiness, WatchSource, wait_sources};
use dispatch::{Calls, Read, Waiting, Work};

use crate::messages::{self, Error, Header, Message, Value, Whom};
use crate::replies::{Pending, Received};

pub const BUS: &str = "org.freedesktop.DBus";

pub const BUS_PATH: &str = "/org/freedesktop/DBus";

const SESSION: &str = "DBUS_SESSION_BUS_ADDRESS";

const SYSTEM: &str = "DBUS_SYSTEM_BUS_ADDRESS";

const SYSTEM_SOCKET: &str = "unix:path=/var/run/dbus/system_bus_socket";

const TAKING: u32 = 6;

const OPERATION_TIMEOUT: Duration = Duration::from_secs(25);

const AUTH_LINE_LIMIT: u32 = 4096;
const INBOX_MESSAGES: u64 = 64;
const INBOX_BYTES: u64 = 4 << 20;
const PENDING_CALLS: u64 = 32;

console_core_failures::failure! {
  #[derive(Clone, Debug, Eq, PartialEq)]
  pub enum ConnectionError {
    Nowhere => "this environment names no bus to connect to",
    Machine(why: String) => "the socket would not: {why}",
    Rejected(why: String) => "the bus refused: {why}",
    Ended => "the bus hung up",
    TimedOut => "the bus operation reached its deadline",
    Stopped => "the bus operation was interrupted",
    AuthenticationLineTooLong => "the bus authentication reply is too long",
    MessageAllocation => "could not reserve space for the bus message",
    SerialExhausted => "the bus used every available message serial",
    InboxFull => "the bus receive inbox filled",
    CallsFull => "too many bus calls are outstanding",
    Error(torn: Error) => "{torn}",
  }
}

impl std::error::Error for ConnectionError {}

#[doc = "Reconnecting replaces the socket and its per-connection quotas. The same"]
#[doc = "missing address or incompatible protocol will fail on every attempt."]
#[derive(Debug, PartialEq, Eq)]
pub enum SubscriptionFailure {
  Interrupted,
  Fatal(ConnectionError),
  Retryable(ConnectionError),
}

impl ConnectionError {
  pub fn subscription_failure(self) -> Result<SubscriptionFailure, Never> {
    Ok(match self {
      Self::Stopped => SubscriptionFailure::Interrupted,
      Self::Nowhere | Self::AuthenticationLineTooLong | Self::Error(Error::Version(_)) => {
        SubscriptionFailure::Fatal(self)
      }
      Self::Machine(_)
      | Self::Rejected(_)
      | Self::Ended
      | Self::TimedOut
      | Self::MessageAllocation
      | Self::SerialExhausted
      | Self::InboxFull
      | Self::CallsFull
      | Self::Error(_) => SubscriptionFailure::Retryable(self),
    })
  }
}

impl From<Error> for ConnectionError {
  fn from(torn: Error) -> Self {
    ConnectionError::Error(torn)
  }
}

impl From<io::Error> for ConnectionError {
  fn from(fault: io::Error) -> Self {
    let kind = fault.kind();
    let known = [io::ErrorKind::TimedOut, io::ErrorKind::WouldBlock]
      .contains(&kind)
      .then_some(Self::TimedOut)
      .or_else(|| {
        [
          io::ErrorKind::BrokenPipe,
          io::ErrorKind::ConnectionReset,
          io::ErrorKind::UnexpectedEof,
        ]
        .contains(&kind)
        .then_some(Self::Ended)
      });

    match known {
      Some(error) => error,
      None => Self::Machine(fault.to_string()),
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameRequestResult {
  PrimaryOwner,
  InQueue,
  Exists,
  AlreadyOwner,
}

impl NameRequestResult {
  fn of(value: u32) -> Result<Option<NameRequestResult>, Never> {
    Ok(match value {
      1 => Some(NameRequestResult::PrimaryOwner),
      2 => Some(NameRequestResult::InQueue),
      3 => Some(NameRequestResult::Exists),
      4 => Some(NameRequestResult::AlreadyOwner),
      _ => None,
    })
  }
}

pub struct Receiver {
  stream: UnixStream,
  stop: Option<OwnedFd>,
  clock: ReadClock,
  inbox: VecDeque<(Message, u64)>,
  inbox_bytes: u64,
  interrupted: Option<ConnectionError>,
}

#[derive(Debug, PartialEq)]
#[allow(
  clippy::large_enum_variant,
  reason = "the normal receive path moves the message directly to the caller without allocating per frame"
)]
pub enum Incoming {
  Message(Message),
  Wake,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deferred {
  Ready,
  Empty,
}

pub struct Sender {
  held: TimedMutex<SenderState>,
  stop: Option<OwnedFd>,
  clock: ReadClock,
}

struct SenderState {
  stream: UnixStream,
  serial: u32,
}

pub struct Bus {
  hearing: Receiver,
  saying: Sender,
  named: String,
}

pub struct Dispatcher<Tag> {
  bus: Bus,
  calls: Calls<Tag>,
}

#[derive(Debug, PartialEq)]
#[allow(
  clippy::large_enum_variant,
  reason = "deliver the received message inline without a heap allocation for every bus reply"
)]
pub enum Dispatched<Tag> {
  Message(Received<Tag>),
  TimedOut(Tag),
}

#[derive(Debug, PartialEq)]
pub struct Disconnected<Tag> {
  pub reason: ConnectionError,
  pub pending: Vec<Tag>,
}

pub trait Connector {
  fn session_address(&mut self) -> Result<Option<String>, Never>;

  fn session(&mut self) -> Result<Bus, ConnectionError>;

  fn system(&mut self, stop: Option<&OwnedFd>) -> Result<Bus, ConnectionError>;
}

pub struct LocalBus;

#[must_use = "this effect does nothing until it is run"]
pub fn session_address<ConnectorService: Connector>()
-> impl Effect<Option<String>, Never, ConnectorService> {
  ConnectorService::session_address
}

impl LocalBus {
  /// Authentication, match registration and idle reads share the worker's stop latch.
  pub fn session_until(stop: &OwnedFd) -> impl Effect<Bus, ConnectionError, Self> {
    move |local: &mut Self| local.open_session(Some(stop))
  }

  fn open_session(&mut self, stop: Option<&OwnedFd>) -> Result<Bus, ConnectionError> {
    let Ok(address) = self.session_address();
    let value = address.ok_or(ConnectionError::Nowhere)?;

    Bus::at(
      &value,
      || {
        let Ok(clock_reading) =
          console_operating_system_waiting::clock::SystemMonotonicClock::observe();
        clock_reading
      },
      stop,
    )
  }
}

impl Connector for LocalBus {
  fn session_address(&mut self) -> Result<Option<String>, Never> {
    Ok(match std::env::var(SESSION) {
      Ok(value) => Some(value),
      Err(_unavailable) => None,
    })
  }

  fn session(&mut self) -> Result<Bus, ConnectionError> {
    self.open_session(None)
  }

  fn system(&mut self, stop: Option<&OwnedFd>) -> Result<Bus, ConnectionError> {
    let value = match std::env::var(SYSTEM) {
      Ok(value) => value,
      Err(_unset) => SYSTEM_SOCKET.to_string(),
    };

    Bus::at(
      &value,
      || {
        let Ok(clock_reading) =
          console_operating_system_waiting::clock::SystemMonotonicClock::observe();
        clock_reading
      },
      stop,
    )
  }
}

impl AsFd for Bus {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.hearing.as_fd()
  }
}

impl Bus {
  #[must_use = "this effect does nothing until it is run"]
  pub fn session<ConnectorService: Connector>()
  -> impl Effect<Bus, ConnectionError, ConnectorService> {
    ConnectorService::session
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn system<ConnectorService: Connector>()
  -> impl Effect<Bus, ConnectionError, ConnectorService> {
    |connector: &mut ConnectorService| connector.system(None)
  }

  #[doc = "Open a system-bus connection whose authentication and I/O can be stopped."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn system_until<ConnectorService: Connector>(
    stop: &OwnedFd,
  ) -> impl Effect<Bus, ConnectionError, ConnectorService> {
    move |connector: &mut ConnectorService| connector.system(Some(stop))
  }

  fn at(address: &str, clock: ReadClock, stop: Option<&OwnedFd>) -> Result<Bus, ConnectionError> {
    let stream = opened(address)?;

    let writing = match stream.try_clone() {
      Ok(writing) => writing,
      Err(fault) => return Err(ConnectionError::Machine(fault.to_string())),
    };

    let Ok(mut saying) = Sender::new(writing, clock);
    let Ok(mut hearing) = Receiver::new(stream, clock);
    let stopping_sender = stop.map(OwnedFd::try_clone).transpose()?;
    let stopping_receiver = stop.map(OwnedFd::try_clone).transpose()?;
    saying.stop = stopping_sender;
    hearing.stop = stopping_receiver;
    let mut bus = Bus {
      hearing,
      saying,
      named: String::new(),
    };

    bus.greet()?;

    let Ok(hello) = Message::call(&Whom {
      to: BUS,
      at: BUS_PATH,
      on: BUS,
      calling: "Hello",
    });
    let answer = bus.answered(&hello)?;

    let Ok(saying_2) = match answer.values.first() {
      Some(value) => value.text(),
      None => Ok(None),
    };

    bus.named = match saying_2 {
      Some(named) => named.to_string(),
      None => String::new(),
    };

    Ok(bus)
  }

  pub fn unique_name(&self) -> Result<&str, Never> {
    Ok(&self.named)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn request_name(name: &str) -> impl Effect<NameRequestResult, ConnectionError, Self> {
    move |bus: &mut Self| bus.claim_name(name)
  }

  fn claim_name(&mut self, name: &str) -> Result<NameRequestResult, ConnectionError> {
    let Ok(asking) = Message::call(&Whom {
      to: BUS,
      at: BUS_PATH,
      on: BUS,
      calling: "RequestName",
    });
    let Ok(word) = Value::word(name);
    let Ok(asking_2) = asking.carrying("su", vec![word, Value::Unsigned32(TAKING)]);

    let answer = self.answered(&asking_2)?;

    let Ok(counted) = match answer.values.first() {
      Some(value) => value.counted(),
      None => Ok(None),
    };

    let value = match counted {
      Some(value) => value,
      None => {
        return Err(ConnectionError::Rejected(format!(
          "{name} was answered with nothing"
        )));
      }
    };

    Self::claim_name_of(name, value)
  }

  fn claim_name_of(name: &str, value: i64) -> Result<NameRequestResult, ConnectionError> {
    let value_3 = match u32::try_from(value) {
      Ok(value_2) => value_2,
      Err(_reply_outside_u32) => {
        return Err(ConnectionError::Rejected(format!(
          "{name} was answered with {value}"
        )));
      }
    };

    let Ok(got) = NameRequestResult::of(value_3);

    match got {
      Some(got_2) => Ok(got_2),
      None => Err(ConnectionError::Rejected(format!(
        "{name} was answered with {value}",
        value = value_3
      ))),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn say(message: &Message) -> impl Effect<u32, ConnectionError, Self> {
    move |bus: &mut Self| bus.saying.transmit(message)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn receive() -> impl Effect<Message, ConnectionError, Self> {
    |bus: &mut Self| bus.hearing.receive_until(None)
  }

  #[doc = "A synchronous call can buffer incoming calls even when the socket is idle."]
  pub fn deferred(&self) -> Result<Deferred, Never> {
    self.hearing.deferred()
  }

  #[must_use]
  pub fn receive_if_ready() -> impl Effect<Option<Message>, ConnectionError, Self> {
    Receiver::receive_if_ready().requiring(|bus: &mut Self| &mut bus.hearing)
  }

  pub fn split(self) -> Result<(Receiver, Sender), Never> {
    Ok((self.hearing, self.saying))
  }

  pub fn dispatching<Tag>(self) -> Result<Dispatcher<Tag>, Never> {
    Ok(Dispatcher {
      bus: self,
      calls: Calls::default(),
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn call(message: &Message) -> impl Effect<Message, ConnectionError, Self> {
    Self::call_within(message, OPERATION_TIMEOUT)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn call_within(
    message: &Message,
    budget: Duration,
  ) -> impl Effect<Message, ConnectionError, Self> {
    move |bus: &mut Self| bus.send_call(message, budget)
  }

  fn send_call(
    &mut self,
    message: &Message,
    budget: Duration,
  ) -> Result<Message, ConnectionError> {
    let deadline = Deadline::after(budget, self.saying.clock)?;

    self.call_until(message, deadline)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn call_before(
    message: &Message,
    deadline: Instant,
  ) -> impl Effect<Message, ConnectionError, Self> {
    move |bus: &mut Self| {
      bus.call_until(
        message,
        Deadline {
          end: deadline,
          clock: bus.saying.clock,
        },
      )
    }
  }

  fn call_until(
    &mut self,
    message: &Message,
    deadline: Deadline,
  ) -> Result<Message, ConnectionError> {
    let serial = self.saying.say_before(message, deadline)?;
    let Ok(mut pending) = Pending::new();
    let Ok(()) = pending.sent(serial, ());

    let answered = iterate((self, pending), |(this, mut pending_2)| {
      let (heard, bytes) = match this.hearing.read_message(Some(deadline)) {
        Ok(frame) => frame,
        Err(fault) => return Ok(Step::Halt(Err(fault))),
      };
      let Ok(received) = pending_2.received(heard);

      Ok(match received {
        Received::Reply { reply, .. } => Step::Halt(Ok(reply)),
        Received::Error { error, .. } => Step::Halt(Ok(error)),
        Received::Call(message_2) | Received::Signal(message_2) => {
          match this.hearing.defer(message_2, bytes) {
            Ok(()) => Step::Again((this, pending_2)),
            Err(fault) => Step::Halt(Err(fault)),
          }
        }
        Received::Unmatched(_) => Step::Again((this, pending_2)),
      })
    });

    match answered {
      Ok(answered_2) => answered_2,
      Err(Endless) => Err(ConnectionError::Ended),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn subscribe(rule: &str) -> impl Effect<(), ConnectionError, Self> {
    move |bus: &mut Self| bus.add_match(rule)
  }

  fn add_match(&mut self, rule: &str) -> Result<(), ConnectionError> {
    let Ok(adding) = Message::call(&Whom {
      to: BUS,
      at: BUS_PATH,
      on: BUS,
      calling: "AddMatch",
    });
    let Ok(word) = Value::word(rule);
    let Ok(adding_2) = adding.carrying("s", vec![word]);

    let _added = self.answered(&adding_2)?;

    Ok(())
  }

  fn answered(&mut self, message: &Message) -> Result<Message, ConnectionError> {
    let answer = self.send_call(message, OPERATION_TIMEOUT)?;

    match answer.fault.clone() {
      Some(named) => Err(ConnectionError::Rejected(named)),
      None => Ok(answer),
    }
  }

  fn greet(&mut self) -> Result<(), ConnectionError> {
    let deadline = Deadline::after(OPERATION_TIMEOUT, self.saying.clock)?;
    let Ok(mine) = whoever();

    let mut value = String::from("\0AUTH EXTERNAL ");

    let Ok(()) = console_core_bytes::hex::append(
      &mut value,
      mine.to_string().as_bytes(),
      console_core_bytes::hex::Case::Lower,
    );

    value.push_str("\r\n");

    self.saying.plainly(value.as_bytes(), deadline)?;

    let answer = self.line(deadline)?;

    (answer.starts_with("OK"))
      .then_some(())
      .ok_or(ConnectionError::Rejected(answer))?;

    self.saying.plainly(b"BEGIN\r\n", deadline)
  }

  fn line(&mut self, deadline: Deadline) -> Result<String, ConnectionError> {
    let mut line = String::new();

    for _ in 0..AUTH_LINE_LIMIT {
      let mut byte = 0;
      read_part(
        &self.hearing.stream,
        std::slice::from_mut(&mut byte),
        Some(deadline),
        self.hearing.stop.as_ref(),
      )?;

      match byte {
        b'\n' => return Ok(line.trim_end().to_string()),
        _ => {}
      }

      line.push(char::from(byte));
    }

    Err(ConnectionError::AuthenticationLineTooLong)
  }
}

impl<Tag> Dispatcher<Tag> {
  #[must_use = "this effect does nothing until it is run"]
  pub fn call(
    tag: Tag,
    message: &Message,
    timeout: Duration,
  ) -> impl Effect<u32, ConnectionError, Self> {
    move |dispatcher: &mut Self| {
      let pending = dispatcher.calls.admit()?;
      let (serial, until) = transmit_call(message, timeout).run(&mut dispatcher.bus.saying)?;
      let Ok(()) = pending.sent(serial, Waiting { tag, until });
      Ok(serial)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn say<'bus>(message: &Message) -> impl Effect<u32, ConnectionError, &'bus Self> {
    move |dispatcher: &mut &'bus Self| {
      dispatcher.calls.open()?;
      dispatcher.bus.saying.transmit(message)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn receive() -> impl Effect<Dispatched<Tag>, Disconnected<Tag>, Self> {
    move |dispatcher: &mut Self| {
      let earliest = dispatcher.calls.earliest().map_err(|reason| Disconnected {
        reason,
        pending: Vec::new(),
      })?;
      let hearing = &mut dispatcher.bus.hearing;
      let Ok(read) = read_call(earliest).run(hearing);
      let Ok(work) = Calls::apply_to(&mut dispatcher.calls, read);

      let disconnected = match work {
        Some(Work::Deliver(reply)) => return Ok(reply),
        Some(Work::Shutdown(disconnected)) => disconnected,
        None => {
          let Ok(closed) = dispatcher.calls.close(ConnectionError::TimedOut);
          closed
        }
      };
      let _closed = hearing.stream.shutdown(Shutdown::Both);
      Err(disconnected)
    }
  }
}

#[must_use = "run the effect to send a call within its original budget"]
fn transmit_call(
  message: &Message,
  timeout: Duration,
) -> impl Effect<(u32, Instant), ConnectionError, Sender> {
  move |sender: &mut Sender| {
    let clock = sender.clock;
    let now = clock();
    let until = now.checked_add(timeout).ok_or(ConnectionError::TimedOut)?;
    let end = now
      .checked_add(timeout.min(OPERATION_TIMEOUT))
      .ok_or(ConnectionError::TimedOut)?;
    let serial = sender.say_before(message, Deadline { end, clock })?;
    Ok((serial, until))
  }
}

#[must_use = "run the effect to read one frame or observe the earliest call deadline"]
fn read_call(earliest: Option<(u32, Instant)>) -> impl Effect<Read, Never, Receiver> {
  move |hearing: &mut Receiver| {
    let deadline = earliest.map(|(_, end)| Deadline {
      end,
      clock: hearing.clock,
    });
    Ok(match hearing.receive_until(deadline) {
      Ok(message) => Read::Message(message),
      Err(ConnectionError::TimedOut) => match (hearing.interrupted.as_ref(), earliest) {
        (None, Some((serial, _))) => Read::Expired(serial),
        (Some(_), _) | (None, None) => Read::Failed(ConnectionError::TimedOut),
      },
      Err(reason) => Read::Failed(reason),
    })
  }
}

impl Receiver {
  fn new(stream: UnixStream, clock: ReadClock) -> Result<Self, Never> {
    Ok(Self {
      stream,
      clock,
      stop: None,
      inbox: VecDeque::new(),
      inbox_bytes: 0,
      interrupted: None,
    })
  }

  fn defer(&mut self, message: Message, bytes: u64) -> Result<(), ConnectionError> {
    let total = self
      .inbox_bytes
      .checked_add(bytes)
      .ok_or(ConnectionError::InboxFull)?;
    let Ok(count) = fixed_index(self.inbox.len());

    use core::cmp::Ordering::{Equal, Greater, Less};

    match (count.cmp(&INBOX_MESSAGES), total.cmp(&INBOX_BYTES)) {
      (Less, Less | Equal) => {
        self.inbox_bytes = total;
        self.inbox.push_back((message, bytes));

        Ok(())
      }
      (Equal | Greater, _) | (Less, Greater) => {
        let _closed = self.stream.shutdown(Shutdown::Both);
        self.interrupted = Some(ConnectionError::InboxFull);

        Err(ConnectionError::InboxFull)
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn receive() -> impl Effect<Message, ConnectionError, Self> {
    |receiver: &mut Self| receiver.receive_until(None)
  }

  #[doc = "Duplicate the connection socket so its owner can shut down a receiver handed to a worker."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn shutdown_handle<'receiver>() -> impl Effect<UnixStream, io::Error, &'receiver Self> {
    |receiver: &mut &'receiver Self| {
      console_operating_system::run_shared(
        console_operating_system::unix_stream::duplicate(),
        &receiver.stream,
      )
    }
  }

  pub fn deferred(&self) -> Result<Deferred, Never> {
    Ok(match self.inbox.front() {
      Some(_message) => Deferred::Ready,
      None => Deferred::Empty,
    })
  }

  #[doc = "Read a deferred message or start reading a frame from a readable socket. Once a frame starts, the usual frame deadline applies."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn receive_if_ready() -> impl Effect<Option<Message>, ConnectionError, Self> {
    |receiver: &mut Self| receiver.ready_message()
  }

  fn ready_message(&mut self) -> Result<Option<Message>, ConnectionError> {
    let Ok(deferred) = self.deferred();

    match deferred {
      Deferred::Ready => return self.receive_until(None).map(Some),
      Deferred::Empty => {}
    }

    let mut watched = [WatchSource::from((&self.stream, Conditions::READABLE))];

    match classify_io(wait_sources(
      &mut watched,
      Some(&console_core_time::Duration::default()),
    )) {
      Ok(0) | Err((IoCondition::Interrupted, _)) => Ok(None),
      Ok(_ready) => self.receive_until(None).map(Some),
      Err((_condition, fault)) => Err(ConnectionError::from(io::Error::from(fault))),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn receive_with(wakeup: BorrowedFd<'_>) -> impl Effect<Incoming, ConnectionError, Self> {
    move |receiver: &mut Self| receiver.await_message_or_wake(wakeup)
  }

  fn await_message_or_wake(
    &mut self,
    wakeup: BorrowedFd<'_>,
  ) -> Result<Incoming, ConnectionError> {
    let Ok(deferred) = self.deferred();
    let timeout = match deferred {
      Deferred::Ready => Some(console_core_time::Duration::default()),
      Deferred::Empty => None,
    };
    let watched = [
      WatchSource::from((&self.stream, Conditions::READABLE)),
      WatchSource::from((wakeup, Conditions::READABLE)),
    ];
    let events = iterate(watched, |mut waiting| {
      Ok(
        match classify_io(wait_sources(&mut waiting, timeout.as_ref())) {
          Ok(_) => Step::Halt(Ok(waiting)),
          Err((IoCondition::Interrupted, _interrupted)) => Step::Again(waiting),
          Err((_condition, fault)) => Step::Halt(Err(ConnectionError::from(fault))),
        },
      )
    })
    .map_err(|Endless| ConnectionError::Ended)?;
    let [bus, waker] = events?;

    match (
      deferred,
      bus.observed == Conditions::EMPTY,
      waker.observed == Conditions::EMPTY,
    ) {
      (_, _, false) => Ok(Incoming::Wake),
      (Deferred::Ready, _, true) | (Deferred::Empty, false, true) => {
        self.receive_until(None).map(Incoming::Message)
      }
      (Deferred::Empty, true, true) => Err(ConnectionError::Ended),
    }
  }

  fn receive_until(&mut self, deadline: Option<Deadline>) -> Result<Message, ConnectionError> {
    match self.inbox.pop_front() {
      Some((message, bytes)) => {
        self.inbox_bytes = self.inbox_bytes.within_limits_subtract(bytes);

        Ok(message)
      }
      None => self.read_message(deadline).map(|(message, _)| message),
    }
  }

  fn read_message(
    &mut self,
    deadline: Option<Deadline>,
  ) -> Result<(Message, u64), ConnectionError> {
    let mut header = Header::default();
    let [first, ..] = &mut header;
    read_part(
      &self.stream,
      std::slice::from_mut(first),
      deadline,
      self.stop.as_ref(),
    )?;

    let frame = match self.frame_after_first_byte(header, deadline) {
      Ok(frame) => frame,
      Err(reason) => {
        let _closed_at_unknown_message_boundary = self.stream.shutdown(Shutdown::Both);
        self.interrupted = Some(reason.clone());

        return Err(reason);
      }
    };

    let message = messages::read(&frame)?;
    let Ok(bytes) = fixed_index(frame.len());

    Ok((message, bytes))
  }

  fn frame_after_first_byte(
    &self,
    mut header: Header,
    deadline: Option<Deadline>,
  ) -> Result<Vec<u8>, ConnectionError> {
    let frame_deadline = match deadline {
      Some(calling) => calling,
      None => Deadline::after(OPERATION_TIMEOUT, self.clock)?,
    };
    let [_, rest @ ..] = &mut header;
    read_full(&self.stream, rest, frame_deadline, self.stop.as_ref())?;

    let whole = messages::length(&header)?;
    read_frame(
      &self.stream,
      &header,
      whole,
      frame_deadline,
      self.stop.as_ref(),
    )
  }
}

impl AsFd for Receiver {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.stream.as_fd()
  }
}

fn read_full(
  stream: &UnixStream,
  mut output: &mut [u8],
  deadline: Deadline,
  stop: Option<&OwnedFd>,
) -> Result<(), ConnectionError> {
  let Ok(max_reads) = fixed_index(output.len());

  for _ in 0..max_reads {
    match output.len() {
      0 => break,
      1.. => {}
    }

    let received = read_part(stream, output, Some(deadline), stop)?;
    let Ok(offset) = index(received);
    let rest = output.get_mut(offset..).ok_or(Error::Short)?;
    output = rest;
  }

  Ok(())
}

fn read_frame(
  stream: &UnixStream,
  header: &Header,
  size: u32,
  deadline: Deadline,
  stop: Option<&OwnedFd>,
) -> Result<Vec<u8>, ConnectionError> {
  let mut frame = header.to_vec();
  let mut scratch = [0; 8192];
  let Ok(chunk_size) = fitted::<_, u32>(scratch.len());
  let mut written = messages::HEAD;

  for _ in messages::HEAD..size {
    match Equality::from(written == size) {
      Equality::Equal => break,
      Equality::Unequal => {}
    }

    let room = size.within_limits_subtract(written).min(chunk_size);
    let Ok(offered_end) = index(room);
    let offered = scratch.get_mut(..offered_end).ok_or(Error::Short)?;
    let received = read_part(stream, offered, Some(deadline), stop)?;
    let Ok(received_end) = index(received);
    let bytes = offered.get(..received_end).ok_or(Error::Short)?;
    let required = written.within_limits_add(received);
    let Ok(allocated) = fitted::<_, u32>(frame.capacity());

    match required.cmp(&allocated) {
      core::cmp::Ordering::Greater => {
        let capacity = allocated.within_limits_multiply(2).max(required).min(size);
        let additional = capacity.within_limits_subtract(written);
        let Ok(reservation) = index(additional);

        let reserved = frame.try_reserve_exact(reservation);
        reserved.map_err(|_| ConnectionError::MessageAllocation)?;
      }
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
    }

    frame.extend_from_slice(bytes);
    written = required;
  }

  match Equality::from(written == size) {
    Equality::Equal => Ok(frame),
    Equality::Unequal => Err(
      <crate::connection::ConnectionError as ::core::convert::From<crate::messages::Error>>::from(
        Error::Short,
      ),
    ),
  }
}

fn read_part(
  stream: &UnixStream,
  output: &mut [u8],
  deadline: Option<Deadline>,
  stop: Option<&OwnedFd>,
) -> Result<u32, ConnectionError> {
  iterate(output, |part| {
    match deadline.map(Deadline::remaining).transpose() {
      Ok(_time_left) => {}
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    }

    match stop {
      Some(signal) => match wait_ready(stream, Conditions::READABLE, deadline, Some(signal)) {
        Ok(()) => {}
        Err(fault) => return Ok(Step::Halt(Err(fault))),
      },
      None => {}
    }

    Ok(
      match classify_io(console_operating_system::sockets::receive_available(
        stream, &mut *part,
      )) {
        Ok(0) => Step::Halt(Err(ConnectionError::Ended)),
        Ok(got) => Step::Halt(
          u32::try_from(got)
            .map_err(|_outside_u32| ConnectionError::Error(Error::MessageTooLarge)),
        ),
        Err((IoCondition::Interrupted, _interrupted)) => Step::Again(part),
        Err((IoCondition::WouldBlock, _wouldblock)) => {
          match wait_ready(stream, Conditions::READABLE, deadline, stop) {
            Ok(()) => Step::Again(part),
            Err(fault) => Step::Halt(Err(fault)),
          }
        }
        Err((_condition, fault)) => Step::Halt(Err(ConnectionError::from(fault))),
      },
    )
  })
  .map_err(|Endless| ConnectionError::Ended)?
}

fn wait_ready(
  stream: &UnixStream,
  events: Conditions,
  deadline: Option<Deadline>,
  stop: Option<&OwnedFd>,
) -> Result<(), ConnectionError> {
  let mut input = [WatchSource::from((stream, events))];
  let mut interruptible;
  let descriptors = match stop {
    Some(stop_signal) => {
      interruptible = [
        WatchSource::from((stream, events)),
        WatchSource::from((stop_signal, Conditions::READABLE)),
      ];
      interruptible.as_mut_slice()
    }
    None => input.as_mut_slice(),
  };

  iterate(descriptors, |watched| {
    let timeout = match poll_timeout(deadline) {
      Ok(remaining) => remaining,
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    };

    Ok(match classify_io(wait_sources(watched, timeout.as_ref())) {
      Ok(0) => Step::Halt(Err(ConnectionError::TimedOut)),
      Ok(_) => match watched {
        [_, stop_signal] => match Readiness::from(stop_signal.observed) {
          Readiness::Idle => Step::Halt(Ok(())),
          Readiness::Ready(_) => Step::Halt(Err(ConnectionError::Stopped)),
        },
        _ => Step::Halt(Ok(())),
      },
      Err((IoCondition::Interrupted, _interrupted)) => Step::Again(watched),
      Err((_condition, fault)) => Step::Halt(Err(ConnectionError::from(fault))),
    })
  })
  .map_err(|Endless| ConnectionError::Ended)?
}

fn poll_timeout(
  deadline: Option<Deadline>,
) -> Result<Option<console_core_time::Duration>, ConnectionError> {
  deadline.map(Deadline::remaining).transpose()
}

type ReadClock = fn() -> Instant;

#[derive(Clone, Copy)]
struct Deadline {
  end: Instant,
  clock: ReadClock,
}

impl Deadline {
  fn after(duration: Duration, clock: ReadClock) -> Result<Self, ConnectionError> {
    let end = clock()
      .checked_add(duration)
      .ok_or(ConnectionError::TimedOut)?;

    Ok(Self { end, clock })
  }

  fn remaining(self) -> Result<Duration, ConnectionError> {
    let span = self.end.time_since_or_zero((self.clock)());

    match span {
      Duration::ZERO => Err(ConnectionError::TimedOut),
      pending => Ok(pending),
    }
  }
}

impl Sender {
  fn new(stream: UnixStream, clock: ReadClock) -> Result<Self, Never> {
    let Ok(held) = TimedMutex::new(SenderState { stream, serial: 0 });
    Ok(Self {
      held,
      clock,
      stop: None,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn say<'sender>(message: &Message) -> impl Effect<u32, ConnectionError, &'sender Self> {
    move |sender: &mut &'sender Self| sender.transmit(message)
  }

  fn transmit(&self, message: &Message) -> Result<u32, ConnectionError> {
    let deadline = Deadline::after(OPERATION_TIMEOUT, self.clock)?;

    self.say_before(message, deadline)
  }

  fn say_before(&self, message: &Message, deadline: Deadline) -> Result<u32, ConnectionError> {
    self
      .held
      .with_until(deadline.end, deadline.clock, |held| {
        let serial = held
          .serial
          .checked_add(1)
          .ok_or(ConnectionError::SerialExhausted)?;
        let bytes = message.bytes(serial)?;

        write_full(&held.stream, &bytes, deadline, self.stop.as_ref())?;
        held.serial = serial;

        Ok(serial)
      })
      .ok_or(ConnectionError::TimedOut)?
  }

  fn plainly(&self, value: &[u8], deadline: Deadline) -> Result<(), ConnectionError> {
    self
      .held
      .with_until(deadline.end, deadline.clock, |held| {
        write_full(&held.stream, value, deadline, self.stop.as_ref())
      })
      .ok_or(ConnectionError::TimedOut)?
  }
}

fn write_full(
  stream: &UnixStream,
  bytes: &[u8],
  deadline: Deadline,
  stop: Option<&OwnedFd>,
) -> Result<(), ConnectionError> {
  let Ok(max_writes) = fixed_index(bytes.len());
  let mut pending = bytes;

  for _ in 0..max_writes {
    let sent = match write_part(stream, pending, deadline, stop) {
      Ok(sent) => sent,
      Err(fault) => {
        let Ok(()) = write_fault(stream, bytes, pending);

        return Err(fault);
      }
    };
    let Ok(offset) = index(sent);

    pending = match pending.get(offset..) {
      Some([]) => return Ok(()),
      Some(rest) => rest,
      None => {
        let _closed_after_impossible_write_count = stream.shutdown(Shutdown::Both);
        return Err(ConnectionError::from(Error::Short));
      }
    };
  }

  Ok(())
}

fn write_fault(
  stream: &UnixStream,
  bytes: &[u8],
  pending: &[u8],
) -> core::result::Result<(), Never> {
  match ::core::cmp::PartialOrd::partial_cmp(&(pending.len()), &(bytes.len())) {
    Some(::core::cmp::Ordering::Less) => {
      let _closed_after_partial_frame = stream.shutdown(Shutdown::Both);
    }
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
  }

  Ok(())
}

fn write_part(
  stream: &UnixStream,
  bytes: &[u8],
  deadline: Deadline,
  stop: Option<&OwnedFd>,
) -> Result<u64, ConnectionError> {
  iterate((), |()| {
    match deadline.remaining() {
      Ok(_time_left) => {}
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    }

    match stop {
      Some(signal) => {
        match wait_ready(stream, Conditions::WRITABLE, Some(deadline), Some(signal)) {
          Ok(()) => {}
          Err(fault) => return Ok(Step::Halt(Err(fault))),
        }
      }
      None => {}
    }

    Ok(
      match classify_io(console_operating_system::sockets::send_available(
        stream, bytes,
      )) {
        Ok(0) => Step::Halt(Err(ConnectionError::Ended)),
        Ok(sent) => Step::Halt(Ok(sent)),
        Err((IoCondition::Interrupted, _interrupted)) => Step::Again(()),
        Err((IoCondition::WouldBlock, _wouldblock)) => {
          match wait_ready(stream, Conditions::WRITABLE, Some(deadline), stop) {
            Ok(()) => Step::Again(()),
            Err(fault) => Step::Halt(Err(fault)),
          }
        }
        Err((_condition, fault)) => Step::Halt(Err(ConnectionError::from(fault))),
      },
    )
  })
  .map_err(|Endless| ConnectionError::Ended)?
}

fn whoever() -> Result<u32, Never> {
  console_device_locations::Locations::user_id(&mut console_device_locations::LocalPlaces)
}

fn opened(value: &str) -> Result<UnixStream, ConnectionError> {
  let first = value.split(';').next().ok_or(ConnectionError::Nowhere)?;

  let mut path: Option<&str> = None;
  let mut hidden: Option<&str> = None;

  for part in first.split(',') {
    match part.split_once('=') {
      Some(("unix:path", where_)) => path = Some(where_),
      Some(("path", where_)) => path = Some(where_),
      Some(("unix:abstract", where_)) => hidden = Some(where_),
      Some(("abstract", where_)) => hidden = Some(where_),
      Some(_) | None => {}
    }
  }

  let opened = match (path, hidden) {
    (Some(path_2), _) => {
      console_operating_system::unix_stream::connect(Path::new(path_2)).run(&mut LocalSocket)
    }
    (None, Some(hidden_2)) => {
      console_operating_system::unix_stream::connect_abstract(hidden_2.as_bytes())
        .run(&mut LocalSocket)
    }
    (None, None) => return Err(ConnectionError::Nowhere),
  };

  opened.map_err(|fault| ConnectionError::Machine(fault.to_string()))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  fn connected_pair() -> Result<(Bus, UnixStream), ConnectionError> {
    let (stream, peer) = UnixStream::pair()?;
    let clock = || {
      let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      now
    };
    let writer = stream.try_clone()?;
    let Ok(saying) = Sender::new(writer, clock);
    let Ok(hearing) = Receiver::new(stream, clock);
    let bus = Bus {
      hearing,
      saying,
      named: String::new(),
    };
    Ok((bus, peer))
  }

  #[test]
  fn an_unsplit_bus_delivers_an_activation_queued_during_a_call() -> Result<(), ConnectionError> {
    use crate::activation::Application;
    let (mut bus, _peer) = connected_pair()?;
    let app = Application::new("org.example.Running")
      .map_err(|_invalid| ConnectionError::Rejected("invalid name".to_owned()))?;
    let Ok(mut click) = app.invocation("show", []);
    click.serial = 9;
    click.sender = Some(":1.23".to_owned());
    let bytes = click.bytes(9)?;
    let Ok(charge) = fixed_index(bytes.len());
    bus.hearing.defer(messages::read(&bytes)?, charge)?;
    assert_eq!(bus.deferred(), Ok(Deferred::Ready));
    let received = Bus::receive_if_ready()
      .run(&mut bus)?
      .ok_or(ConnectionError::Ended)?;
    let Ok((reply, action)) = app.answer(&received, |name, _| Some(name.to_owned()));
    assert_eq!(action.as_deref(), Some("show"));
    assert_eq!(reply.reply_to, Some(9));
    assert_eq!(bus.deferred(), Ok(Deferred::Empty));
    assert_eq!(bus.hearing.inbox_bytes, 0);
    Ok(())
  }

  #[test]
  fn refused_sends_never_register_and_disconnect_returns_the_outstanding_tag_once()
  -> Result<(), ConnectionError> {
    let (bus, peer) = connected_pair()?;
    let Ok(mut dispatcher) = bus.dispatching();
    let message = Message::default();
    assert_eq!(
      Dispatcher::call(1, &message, Duration::ZERO).run(&mut dispatcher),
      Err(ConnectionError::TimedOut)
    );
    assert_eq!(dispatcher.calls.earliest(), Ok(None));
    let serial = Dispatcher::call(2, &message, OPERATION_TIMEOUT).run(&mut dispatcher)?;
    assert_eq!(serial, 1);
    drop(peer);

    for expected in [vec![2], vec![]] {
      let closed = match Dispatcher::receive().run(&mut dispatcher) {
        Err(closed) => closed,
        Ok(_) => return Err(ConnectionError::Ended),
      };
      assert_eq!(closed.pending, expected);
      assert_eq!(
        Dispatcher::call(3, &message, OPERATION_TIMEOUT).run(&mut dispatcher),
        Err(closed.reason)
      );
    }

    Ok(())
  }

  #[test]
  fn an_owned_shutdown_handle_stops_a_receiver_while_its_peer_is_open() -> io::Result<()> {
    use console_operating_system::{run_shared, unix_stream};

    let (stream, _peer) = UnixStream::pair()?;
    let Ok(mut receiver) = Receiver::new(stream, || {
      let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();

      now
    });
    let stop = run_shared(Receiver::shutdown_handle(), &receiver)?;
    run_shared(unix_stream::close_direction(Shutdown::Both), &stop)?;

    assert_eq!(
      Receiver::receive_if_ready().run(&mut receiver),
      Err(ConnectionError::Ended)
    );

    Ok(())
  }

  #[test]
  fn a_stopped_connection_returns_from_an_idle_read() -> Result<(), Box<dyn std::error::Error>> {
    use console_program_lifetime::threads::{LocalThreads, spawn};
    use std::sync::mpsc::sync_channel;

    let (stream, peer) = UnixStream::pair()?;
    let stop = console_operating_system::latch::LocalWakeups::run(
      console_operating_system::latch::pipe(),
    )?;
    let (reading, ready) = sync_channel(1);
    let (tell, ended) = sync_channel(1);
    let worker = LocalThreads::run(spawn(std::thread::Builder::new(), move || {
      let Ok(mut receiver) = Receiver::new(stream, || {
        let Ok(clock_reading) =
          console_operating_system_waiting::clock::SystemMonotonicClock::observe();
        clock_reading
      });
      receiver.stop = Some(stop.waiting);
      let _notified = reading.try_send(());
      let received = Receiver::receive().run(&mut receiver);
      let _notified = tell.try_send(received);
    }))?;
    let budget = Duration::from_secs(2);
    ready.recv_timeout(budget)?;
    drop(stop.saying);
    let received = ended.recv_timeout(budget);
    drop(peer);
    worker
      .join()
      .map_err(|_panic| io::Error::other("the receiver worker panicked"))?;
    let answer = received?;
    assert_eq!(answer, Err(ConnectionError::Stopped));

    Ok(())
  }

  #[test]
  fn deferred_messages_keep_wire_order_and_charge_their_actual_bytes()
  -> Result<(), ConnectionError> {
    let (stream, _peer) = UnixStream::pair().map_err(ConnectionError::from)?;
    let Ok(mut reader) = Receiver::new(stream, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    });

    let first = Message {
      serial: 1,
      kind: messages::Kind::Signal,
      ..Message::default()
    };
    let second = Message {
      serial: 2,
      ..Message::default()
    };
    let first_charge = INBOX_BYTES
      .checked_sub(1)
      .ok_or(ConnectionError::InboxFull)?;
    reader.defer(first.clone(), first_charge)?;
    reader.defer(second.clone(), 1)?;
    assert_eq!(Receiver::receive().run(&mut reader), Ok(first));
    assert_eq!(Receiver::receive().run(&mut reader), Ok(second));
    assert_eq!(reader.inbox_bytes, 0);

    let too_large = INBOX_BYTES
      .checked_add(1)
      .ok_or(ConnectionError::InboxFull)?;
    assert_eq!(
      reader.defer(Message::default(), too_large),
      Err(ConnectionError::InboxFull)
    );
    assert!(reader.inbox.is_empty());

    Ok(())
  }

  #[test]
  fn receiving_if_ready_prefers_deferred_messages_and_leaves_an_empty_socket_alone()
  -> Result<(), ConnectionError> {
    let (stream, mut peer) = UnixStream::pair().map_err(ConnectionError::from)?;
    let Ok(mut reader) = Receiver::new(stream, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    });
    assert_eq!(Receiver::receive_if_ready().run(&mut reader), Ok(None));

    let deferred = Message {
      serial: 1,
      ..Message::default()
    };
    reader.defer(deferred.clone(), 32)?;
    let bytes = Message::default().bytes(2)?;
    peer.write_all(&bytes).map_err(ConnectionError::from)?;

    assert_eq!(
      Receiver::receive_if_ready().run(&mut reader),
      Ok(Some(deferred))
    );
    let wire = Receiver::receive_if_ready().run(&mut reader)?;
    assert_eq!(wire.map(|message| message.serial), Some(2));
    assert_eq!(Receiver::receive_if_ready().run(&mut reader), Ok(None));

    Ok(())
  }

  use std::io::Write;
  use std::os::fd::AsFd;

  const SHORT: Duration = Duration::from_millis(100);

  #[test]
  fn a_waiting_writer_times_out_without_consuming_a_serial() -> Result<(), ConnectionError> {
    let (stream, peer) = UnixStream::pair().map_err(ConnectionError::from)?;
    let Ok(sender) = Sender::new(stream, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    });
    let attempted_write = prepare_attempted_write(&sender)?;
    attempted_write?;

    assert_eq!(Sender::say(&Message::default()).run(&mut &sender), Ok(1));
    let Ok(mut receiver) = Receiver::new(peer, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    });
    let deadline = Deadline::after(SHORT, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    })?;
    let received = receiver.receive_until(Some(deadline))?;
    assert_eq!(received.serial, 1);

    Ok(())
  }

  #[cfg(test)]
  fn prepare_attempted_write(
    sender: &Sender,
  ) -> Result<core::result::Result<(), ConnectionError>, ConnectionError> {
    let outer = Deadline::after(OPERATION_TIMEOUT, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    })?;

    sender
      .held
      .with_until(outer.end, outer.clock, |_| -> Result<(), ConnectionError> {
        let deadline = Deadline::after(SHORT, || {
          let Ok(clock_reading) =
            console_operating_system_waiting::clock::SystemMonotonicClock::observe();
          clock_reading
        })?;
        assert_eq!(
          sender.say_before(&Message::default(), deadline),
          Err(ConnectionError::TimedOut)
        );
        Ok(())
      })
      .ok_or(ConnectionError::TimedOut)
  }

  #[test]
  fn a_ready_wakeup_leaves_the_next_bus_message_intact() -> Result<(), ConnectionError> {
    let (stream, mut peer) = UnixStream::pair().map_err(ConnectionError::from)?;
    let (woken, mut wake) = UnixStream::pair().map_err(ConnectionError::from)?;
    let Ok(mut receiver) = Receiver::new(stream, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    });
    let bytes = Message::default().bytes(1)?;

    peer.write_all(&bytes).map_err(ConnectionError::from)?;
    let next = check_read_part(&woken, &mut wake, &mut receiver)?;

    assert!(matches!(next, Incoming::Message(message) if message.serial == 1));
    drop(peer);
    assert_eq!(
      Receiver::receive_with(woken.as_fd()).run(&mut receiver),
      Err(ConnectionError::Ended)
    );

    Ok(())
  }

  #[cfg(test)]
  fn check_read_part(
    woken: &UnixStream,
    wake: &mut UnixStream,
    receiver: &mut Receiver,
  ) -> Result<Incoming, ConnectionError> {
    wake.write_all(b"x").map_err(ConnectionError::from)?;

    assert_eq!(
      Receiver::receive_with(woken.as_fd()).run(&mut *receiver),
      Ok(Incoming::Wake)
    );

    let mut signal = [0];
    let deadline = Deadline::after(SHORT, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    })?;
    let _read = read_part(woken, &mut signal, Some(deadline), None)?;
    Receiver::receive_with(woken.as_fd()).run(receiver)
  }

  #[test]
  fn an_oversized_frame_is_rejected_before_waiting_for_its_body() -> Result<(), ConnectionError> {
    let (stream, mut peer) = UnixStream::pair().map_err(ConnectionError::from)?;
    let Ok(mut receiver) = Receiver::new(stream, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    });
    let body = messages::MAX_MESSAGE_BYTES.to_le_bytes();
    let head = [b'l', 1, 0, 1];
    let header = [head, body, 1_u32.to_le_bytes(), 0_u32.to_le_bytes()].concat();
    peer.write_all(&header).map_err(ConnectionError::from)?;
    let deadline = Deadline::after(SHORT, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    })?;

    assert_eq!(
      receiver.receive_until(Some(deadline)),
      Err(ConnectionError::Error(Error::MessageTooLarge))
    );

    Ok(())
  }

  #[test]
  fn a_timeout_before_a_frame_starts_keeps_the_stream_aligned() -> Result<(), ConnectionError> {
    let (stream, mut peer) = UnixStream::pair().map_err(ConnectionError::from)?;
    let Ok(mut receiver) = Receiver::new(stream, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    });
    let deadline = Deadline::after(SHORT, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    })?;

    assert_eq!(
      receiver.receive_until(Some(deadline)),
      Err(ConnectionError::TimedOut)
    );

    let message = Message::default();
    let bytes = message.bytes(1)?;
    peer.write_all(&bytes).map_err(ConnectionError::from)?;
    let received = Receiver::receive().run(&mut receiver)?;

    assert_eq!(received.serial, 1);

    Ok(())
  }

  #[test]
  fn a_timeout_after_a_frame_starts_closes_the_stream() -> Result<(), ConnectionError> {
    let (stream, mut peer) = UnixStream::pair().map_err(ConnectionError::from)?;
    let Ok(mut receiver) = Receiver::new(stream, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    });
    peer.write_all(b"l").map_err(ConnectionError::from)?;
    let deadline = Deadline::after(SHORT, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    })?;

    assert_eq!(
      receiver.receive_until(Some(deadline)),
      Err(ConnectionError::TimedOut)
    );
    assert_eq!(
      Receiver::receive().run(&mut receiver),
      Err(ConnectionError::Ended)
    );

    Ok(())
  }

  #[test]
  fn a_timeout_after_a_write_starts_closes_the_stream() -> Result<(), ConnectionError> {
    let (stream, peer) = UnixStream::pair().map_err(ConnectionError::from)?;
    console_operating_system::sockets::send_buffer_size(&stream, 4096)?;
    let payload = [7_u8; 65_536];
    let Ok(payload_size) = fitted::<_, u32>(payload.len());
    let deadline = Deadline::after(Duration::from_secs(1), || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    })?;

    assert_eq!(
      write_full(&stream, &payload, deadline, None),
      Err(ConnectionError::TimedOut)
    );

    check_payload_size(&peer, payload_size)
  }

  #[cfg(test)]
  fn check_payload_size(peer: &UnixStream, payload_size: u32) -> Result<(), ConnectionError> {
    let read_until = Deadline::after(SHORT, || {
      let Ok(clock_reading) =
        console_operating_system_waiting::clock::SystemMonotonicClock::observe();
      clock_reading
    })?;
    let mut scratch = [0; 8192];
    let mut received = 0_u32;

    for _ in 0..payload_size {
      match read_part(peer, &mut scratch, Some(read_until), None) {
        Ok(count) => received = received.within_limits_add(count),
        Err(ConnectionError::Ended) => {
          assert!((1..payload_size).contains(&received));
          return Ok(());
        }
        Err(fault) => return Err(fault),
      }
    }

    Err(ConnectionError::TimedOut)
  }
}
