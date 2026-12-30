//! A driver binding covers one hardware generation. Device memory stays
//! charged until quiescence and translation invalidation have both completed.

use super::kernel::{Fault, Region};
use super::{Delivery, Subscription};
use console_core_effect::portable::{Effect, ScopeError, using};
use console_core_state_machine::identity::{Grant, Operation, Program};
use console_core_time::Duration;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Kind {
  Storage,
  Network,
  Display,
  Input,
  Audio,
  Camera,
  Sensor,
  Power,
  Accelerator,
  Radio,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Hardware {
  pub kind: Kind,
  pub instance: Grant,
  pub generation: u64,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Direction {
  ToDevice,
  FromDevice,
  Bidirectional,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Interrupt {
  Completed(Operation),
  Failed(Operation, Fault),
  Removed(Hardware),
}

pub trait DeviceDiscovery {
  fn enumerate(
    &mut self,
    inventory: Grant,
    after: Option<Hardware>,
  ) -> Result<Option<Hardware>, Fault>;
}

pub trait DeviceBinding {
  fn bind(&mut self, device: Hardware, driver: Program) -> Result<Grant, Fault>;

  fn detach(&mut self, binding: Grant) -> Result<(), Fault>;
}

pub trait DeviceMemory {
  fn map_device(
    &mut self,
    binding: Grant,
    range: Region,
    access: Direction,
  ) -> Result<Grant, Fault>;

  fn unmap_device(&mut self, mapping: Grant) -> Result<(), Fault>;
}

pub trait DeviceSubmission {
  fn submit(&mut self, binding: Grant, mapping: Grant, operation: Operation)
  -> Result<(), Fault>;
}

pub trait DeviceInterrupts {
  fn interrupt(&mut self, binding: Grant) -> Result<Interrupt, Fault>;
}

pub trait DeviceRecovery {
  fn quiesce(&mut self, binding: Grant) -> Result<(), Fault>;

  fn reset(&mut self, binding: Grant) -> Result<Hardware, Fault>;
}

#[must_use = "enumerate permitted hardware"]
pub fn enumerate<P: DeviceDiscovery>(
  inventory: Grant,
  after: Option<Hardware>,
) -> impl Effect<Option<Hardware>, Fault, P> {
  move |provider: &mut P| provider.enumerate(inventory, after)
}

#[must_use = "bind a driver to this device generation"]
pub fn bind<P: DeviceBinding>(device: Hardware, driver: Program) -> impl Effect<Grant, Fault, P> {
  move |provider: &mut P| provider.bind(device, driver)
}

#[must_use = "grant device access to the specified range"]
pub fn map_device<P: DeviceMemory>(
  binding: Grant,
  range: Region,
  access: Direction,
) -> impl Effect<Grant, Fault, P> {
  move |provider: &mut P| provider.map_device(binding, range, access)
}

#[must_use = "submit work to the driver"]
pub fn submit<P: DeviceSubmission>(
  binding: Grant,
  mapping: Grant,
  operation: Operation,
) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.submit(binding, mapping, operation)
}

#[must_use = "receive the correlated completion or device loss"]
pub fn interrupt<P: DeviceInterrupts>(binding: Grant) -> impl Effect<Interrupt, Fault, P> {
  move |provider: &mut P| provider.interrupt(binding)
}

#[must_use = "invalidate the device mapping"]
pub fn unmap_device<P: DeviceMemory>(mapping: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.unmap_device(mapping)
}

#[must_use = "stop submissions and wait for device access to end"]
pub fn quiesce<P: DeviceRecovery>(binding: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.quiesce(binding)
}

#[must_use = "recover the hardware under a new generation"]
pub fn reset<P: DeviceRecovery>(binding: Grant) -> impl Effect<Hardware, Fault, P> {
  move |provider: &mut P| provider.reset(binding)
}

#[must_use = "release a quiescent binding"]
pub fn detach<P: DeviceBinding>(binding: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.detach(binding)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Sample<T> {
  pub elapsed: Duration,
  pub value: T,
}

pub trait Capture {
  type Format;
  type Value;

  fn start(&mut self, grant: Grant, format: Self::Format) -> Result<Subscription, Fault>;

  fn sample(&mut self, stream: Subscription) -> Result<Delivery<Sample<Self::Value>>, Fault>;

  fn stop(&mut self, stream: Subscription) -> Result<(), Fault>;
}

#[must_use = "negotiate camera or sensor access"]
pub fn start<P: Capture>(grant: Grant, format: P::Format) -> impl Effect<Subscription, Fault, P> {
  move |provider: &mut P| provider.start(grant, format)
}

#[doc = "Run the body on the open handle and release it on success or failure."]
#[must_use]
pub fn with_capture<P: Capture, Value, BodyError, Work>(
  grant: Grant,
  format: P::Format,
  body: impl FnOnce(Subscription) -> Work,
) -> impl Effect<Value, ScopeError<Fault, BodyError>, P>
where
  Work: Effect<Value, BodyError, P>,
{
  using(start(grant, format), body, stop)
}

#[must_use = "receive the next timestamped sample"]
pub fn sample<P: Capture>(
  stream: Subscription,
) -> impl Effect<Delivery<Sample<P::Value>>, Fault, P> {
  move |provider: &mut P| provider.sample(stream)
}

#[must_use = "stop capturing and release the source"]
pub fn stop<P: Capture>(stream: Subscription) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.stop(stream)
}
