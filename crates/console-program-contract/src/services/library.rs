//! Names are projection metadata. A delete retires the file identity while
//! releasing a replica preserves it. A damaged or offline collection never
//! reads as an empty directory.

use super::storage::Opened;
use super::{Delivery, Subscription};
use crate::replication::{File, Local, Placement, Replica, Version};
use console_core_computer_concepts::ByteCount;
use console_core_effect::portable::Effect;
use console_core_state_machine::identity::{Device, Grant, Operation};
use console_core_time::Duration;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Fault {
  Missing,
  Denied,
  Full,
  Offline,
  Damaged,
  Stale,
  Conflict {
    file: File,
    local: [u8; 32],
    remote: [u8; 32],
  },
  DurabilityUnknown(Operation),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Availability {
  Local(Placement),
  Remote(Device),
  LastKnown(Device),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Entry {
  pub version: Version,
  pub availability: Availability,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Listing {
  pub collection: Grant,
  pub after: Option<File>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Change {
  Updated(Entry),
  Removed(File),
  Detached,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Mutation<'a> {
  Create {
    collection: Grant,
    name: &'a str,
    bytes: &'a [u8],
  },
  Duplicate {
    source: Opened,
    collection: Grant,
  },
  Trash(Opened),
  Restore {
    grant: Grant,
    version: Version,
  },
  Delete(Opened),
  Resolve {
    document: Opened,
    other: Version,
    merged: &'a [u8],
  },
}

pub trait Library {
  fn list(
    &mut self,
    listing: Listing,
    name: &mut [u8],
  ) -> Result<Option<(Entry, ByteCount)>, Fault>;

  fn watch(&mut self, collection: Grant) -> Result<Subscription, Fault>;

  fn next_change(&mut self, subscription: Subscription) -> Result<Delivery<Change>, Fault>;

  fn commit(&mut self, operation: Operation, changes: &[Mutation<'_>]) -> Result<Grant, Fault>;

  fn receipt(&mut self, operation: Operation) -> Result<Option<Grant>, Fault>;

  fn result(&mut self, receipt: Grant, index: u32) -> Result<Change, Fault>;
}

#[must_use = "read the next visible entry and its display name"]
pub fn list<P: Library>(
  listing: Listing,
  name: &mut [u8],
) -> impl Effect<Option<(Entry, ByteCount)>, Fault, P> {
  move |provider: &mut P| provider.list(listing, name)
}

#[must_use = "begin observing a collection"]
pub fn watch<P: Library>(collection: Grant) -> impl Effect<Subscription, Fault, P> {
  move |provider: &mut P| provider.watch(collection)
}

#[must_use = "receive the next change or a gap requiring a new listing"]
pub fn next_change<P: Library>(
  subscription: Subscription,
) -> impl Effect<Delivery<Change>, Fault, P> {
  move |provider: &mut P| provider.next_change(subscription)
}

#[must_use = "publish the entire change set and receipt atomically"]
pub fn commit<P: Library>(
  operation: Operation,
  changes: &[Mutation<'_>],
) -> impl Effect<Grant, Fault, P> {
  move |provider: &mut P| provider.commit(operation, changes)
}

#[must_use = "recover a lost reply before retrying a mutation"]
pub fn receipt<P: Library>(operation: Operation) -> impl Effect<Option<Grant>, Fault, P> {
  move |provider: &mut P| provider.receipt(operation)
}

#[must_use = "read an individual result from a committed change set"]
pub fn result<P: Library>(receipt: Grant, index: u32) -> impl Effect<Change, Fault, P> {
  move |provider: &mut P| provider.result(receipt, index)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Pin {
  KeepOffline,
  Release,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum SyncTrigger {
  Changed,
  Reconnected,
  Resumed,
  Periodic(Duration),
  Requested,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Exchange {
  pub grant: Grant,
  pub peer: Device,
  pub trigger: SyncTrigger,
}

pub trait Maintenance {
  fn reserve(&mut self, collection: Grant, capacity: ByteCount) -> Result<Grant, Fault>;

  fn pin(&mut self, document: Opened, policy: Pin) -> Result<Local, Fault>;

  fn exchange(&mut self, request: Exchange) -> Result<Operation, Fault>;

  fn verify(&mut self, replica: Replica) -> Result<Version, Fault>;

  fn repair(&mut self, damaged: Replica, verified: Replica) -> Result<Replica, Fault>;

  fn pressure(&mut self, required: ByteCount) -> Result<Option<Local>, Fault>;
}

#[must_use = "reserve space for the collection"]
pub fn reserve<P: Maintenance>(
  collection: Grant,
  capacity: ByteCount,
) -> impl Effect<Grant, Fault, P> {
  move |provider: &mut P| provider.reserve(collection, capacity)
}

#[must_use = "confirm the local retention policy"]
pub fn pin<P: Maintenance>(document: Opened, policy: Pin) -> impl Effect<Local, Fault, P> {
  move |provider: &mut P| provider.pin(document, policy)
}

#[must_use = "compare authorized heads in both directions"]
pub fn exchange<P: Maintenance>(request: Exchange) -> impl Effect<Operation, Fault, P> {
  move |provider: &mut P| provider.exchange(request)
}

#[must_use = "read and verify this exact replica"]
pub fn verify<P: Maintenance>(replica: Replica) -> impl Effect<Version, Fault, P> {
  move |provider: &mut P| provider.verify(replica)
}

#[must_use = "replace a damaged replica from a verified copy"]
pub fn repair<P: Maintenance>(
  damaged: Replica,
  verified: Replica,
) -> impl Effect<Replica, Fault, P> {
  move |provider: &mut P| provider.repair(damaged, verified)
}

#[must_use = "find temporary copies before considering other space"]
pub fn pressure<P: Maintenance>(required: ByteCount) -> impl Effect<Option<Local>, Fault, P> {
  move |provider: &mut P| provider.pressure(required)
}
