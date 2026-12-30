//! Handles resolve in the caller's table. Budgets, mappings, contexts and
//! messages remain charged until their last user releases them. Closing a
//! channel settles every outstanding receipt as delivered or withdrawn.

use console_core_computer_concepts::{ByteCount, BytePosition};
use console_core_effect::platform_error::{Classify, SystemError};
use console_core_effect::portable::{Effect, Never};
use console_core_state_machine::identity::{Context, Grant, Operation, Program};
use console_core_time::Duration;
use core::num::NonZeroU32;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Fault {
  Denied,
  Stale,
  Exhausted,
  OutOfRange,
  Busy,
  Closed,
  Unsupported,
  DeviceLost,
}

impl Classify for Fault {
  fn classify(&self) -> Result<SystemError, Never> {
    Ok(match self {
      Self::Denied => SystemError::PermissionDenied,
      Self::Stale => SystemError::Stale,
      Self::Closed => SystemError::Closed,
      Self::DeviceLost => SystemError::DeviceLost,
      Self::OutOfRange => SystemError::OutOfRange,
      Self::Busy => SystemError::Busy,
      Self::Exhausted => SystemError::Exhausted,
      Self::Unsupported => SystemError::Unsupported,
    })
  }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Budget {
  pub processor_share: NonZeroU32,
  pub memory: ByteCount,
  pub storage: ByteCount,
  pub messages: NonZeroU32,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Charge {
  pub account: Grant,
  pub amount: Budget,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Usage {
  pub processor_time: Duration,
  pub memory: ByteCount,
  pub storage: ByteCount,
  pub messages: u32,
}

pub trait Resources {
  fn reserve(&mut self, charge: Charge) -> Result<Grant, Fault>;

  fn usage(&mut self, account: Grant) -> Result<Usage, Fault>;

  fn release(&mut self, reservation: Grant) -> Result<(), Fault>;
}

#[must_use = "reserve a share of the parent budget"]
pub fn reserve<P: Resources>(charge: Charge) -> impl Effect<Grant, Fault, P> {
  move |provider: &mut P| provider.reserve(charge)
}

#[must_use = "observe resource usage"]
pub fn usage<P: Resources>(account: Grant) -> impl Effect<Usage, Fault, P> {
  move |provider: &mut P| provider.usage(account)
}

#[must_use = "return the exact reservation"]
pub fn release<P: Resources>(reservation: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.release(reservation)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Region {
  pub object: Grant,
  pub offset: BytePosition,
  pub length: ByteCount,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Protection {
  Read,
  ReadWrite,
  SealedExecutable,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Mapping {
  pub space: Grant,
  pub region: Region,
  pub protection: Protection,
}

pub trait Memory {
  fn allocate(&mut self, budget: Grant, size: ByteCount) -> Result<Grant, Fault>;

  fn map(&mut self, mapping: Mapping) -> Result<Grant, Fault>;

  fn unmap(&mut self, mapping: Grant) -> Result<(), Fault>;

  fn retire(&mut self, object: Grant) -> Result<(), Fault>;
}

#[must_use = "allocate isolated storage"]
pub fn allocate<P: Memory>(budget: Grant, size: ByteCount) -> impl Effect<Grant, Fault, P> {
  move |provider: &mut P| provider.allocate(budget, size)
}

#[must_use = "map the authorized range with the requested protection"]
pub fn map<P: Memory>(mapping: Mapping) -> impl Effect<Grant, Fault, P> {
  move |provider: &mut P| provider.map(mapping)
}

#[must_use = "invalidate the mapping before reuse"]
pub fn unmap<P: Memory>(mapping: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.unmap(mapping)
}

#[must_use = "retire storage once processor and device access have ended"]
pub fn retire<P: Memory>(object: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.retire(object)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Launch<'a> {
  pub program: Program,
  pub executable: Grant,
  pub budget: Grant,
  pub grants: &'a [Grant],
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Scheduling {
  Park(Operation),
  Wake(Operation),
  Preempt,
  Stop,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Status {
  Runnable,
  Running,
  Parked(Operation),
  Stopped,
  Faulted(Fault),
}

pub trait Scheduler {
  fn spawn(&mut self, launch: Launch<'_>) -> Result<Context, Fault>;

  fn schedule(&mut self, context: Context, request: Scheduling) -> Result<Status, Fault>;

  fn dispatch(&mut self, quantum: Duration) -> Result<Option<Context>, Fault>;
}

#[must_use = "start an isolated context within its budget"]
pub fn spawn<P: Scheduler>(launch: Launch<'_>) -> impl Effect<Context, Fault, P> {
  move |provider: &mut P| provider.spawn(launch)
}

#[must_use = "apply the scheduling decision"]
pub fn schedule<P: Scheduler>(
  context: Context,
  request: Scheduling,
) -> impl Effect<Status, Fault, P> {
  move |provider: &mut P| provider.schedule(context, request)
}

#[must_use = "dispatch a runnable context or report idle"]
pub fn dispatch<P: Scheduler>(quantum: Duration) -> impl Effect<Option<Context>, Fault, P> {
  move |provider: &mut P| provider.dispatch(quantum)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Channel {
  pub sender: Grant,
  pub receiver: Grant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Message {
  pub operation: Operation,
  pub payload: Region,
  pub delegated: Option<Grant>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Admission {
  Accepted,
  Blocked,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Settlement {
  Delivered,
  Withdrawn,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Readiness {
  Readable,
  Writable,
  Settled(Settlement),
  Waiting,
}

pub trait Channels {
  fn channel(&mut self, budget: Grant, window: NonZeroU32) -> Result<Channel, Fault>;

  fn send(&mut self, sender: Grant, message: Message) -> Result<Admission, Fault>;

  fn receive(&mut self, receiver: Grant) -> Result<Option<Message>, Fault>;

  fn reply(&mut self, receiver: Grant, response: Message) -> Result<Admission, Fault>;

  fn readiness(&mut self, endpoint: Grant, operation: Operation) -> Result<Readiness, Fault>;

  fn withdraw(&mut self, sender: Grant, operation: Operation) -> Result<Settlement, Fault>;

  fn close(&mut self, endpoint: Grant) -> Result<(), Fault>;
}

#[must_use = "create bounded channel endpoints"]
pub fn channel<P: Channels>(budget: Grant, window: NonZeroU32) -> impl Effect<Channel, Fault, P> {
  move |provider: &mut P| provider.channel(budget, window)
}

#[must_use = "submit a charged message"]
pub fn send<P: Channels>(sender: Grant, message: Message) -> impl Effect<Admission, Fault, P> {
  move |provider: &mut P| provider.send(sender, message)
}

#[must_use = "receive a message and its charge together"]
pub fn receive<P: Channels>(receiver: Grant) -> impl Effect<Option<Message>, Fault, P> {
  move |provider: &mut P| provider.receive(receiver)
}

#[must_use = "reply to the sender of this live operation"]
pub fn reply<P: Channels>(
  receiver: Grant,
  response: Message,
) -> impl Effect<Admission, Fault, P> {
  move |provider: &mut P| provider.reply(receiver, response)
}

#[must_use = "observe readiness or register the operation for wakeup atomically"]
pub fn readiness<P: Channels>(
  endpoint: Grant,
  operation: Operation,
) -> impl Effect<Readiness, Fault, P> {
  move |provider: &mut P| provider.readiness(endpoint, operation)
}

#[must_use = "settle the race between delivery and withdrawal"]
pub fn withdraw<P: Channels>(
  sender: Grant,
  operation: Operation,
) -> impl Effect<Settlement, Fault, P> {
  move |provider: &mut P| provider.withdraw(sender, operation)
}

#[must_use = "close the endpoint and settle its reservations"]
pub fn close<P: Channels>(endpoint: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.close(endpoint)
}
