//! Record a local incident and require a separate grant to send it.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

use console_core_state_machine::identity::{Grant, Operation};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Incident(pub u128);

pub trait IncidentRecording {
  type Error;
  type Failure;

  fn record(
    &mut self,
    operation: Operation,
    failure: &Self::Failure,
  ) -> Result<Incident, Self::Error>;
}

pub trait IncidentReporting {
  type Error;

  fn report(&mut self, incident: Incident, permission: Grant) -> Result<Operation, Self::Error>;
}

#[must_use = "retain bounded evidence without consuming the original failure"]
pub fn record<P: IncidentRecording>(
  operation: Operation,
  failure: &P::Failure,
) -> impl Effect<Incident, P::Error, P> {
  move |provider: &mut P| provider.record(operation, failure)
}

#[must_use = "submit the authorized report separately from recording it"]
pub fn report<P: IncidentReporting>(
  incident: Incident,
  permission: Grant,
) -> impl Effect<Operation, P::Error, P> {
  move |provider: &mut P| provider.report(incident, permission)
}
