//! A peer accepts a job only once its record and inputs survive the requester
//! sleeping. Failure to observe a job is distinct from failure of the job.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_state_machine::assignment::{
  Assignment, Attempt, Failure, Outcome, Publication, Reply,
};
use console_core_state_machine::handoff::{self, Action, Handoff, Step};
use console_core_state_machine::identity::{Device, Grant, Operation};
use console_core_state_machine::portable::Effect;
use console_core_state_machine::sequence::{Completion, Issued, Sequence, State};
use console_core_state_machine::{Never, RestorableMachine};

pub trait Compute {
  type Batch;
  type Output;
  type Error;

  fn compute(&mut self, batch: Self::Batch) -> Result<Self::Output, Self::Error>;
}

#[must_use = "run the effect to compute the batch"]
pub fn compute<P: Compute>(batch: P::Batch) -> impl Effect<P::Output, P::Error, P> {
  move |provider: &mut P| provider.compute(batch)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Progress<Output, Fault> {
  Local,
  Accepted(Device),
  Running(Device),
  Complete(Output),
  Failed(Fault),
  Withdrawn,
}

pub trait WorkSubmission {
  type Work;
  type Output;
  type Fault;
  type Error;

  fn submit(
    &mut self,
    operation: Operation,
    grant: Grant,
    work: Self::Work,
  ) -> Result<Progress<Self::Output, Self::Fault>, Self::Error>;
}

pub trait WorkNotification {
  type Error;

  fn wake(&mut self) -> Result<(), Self::Error>;
}

pub trait WorkExecution {
  type Output;
  type Fault;
  type Error;

  fn resume(
    &mut self,
    operation: Operation,
  ) -> Result<Progress<Self::Output, Self::Fault>, Self::Error>;

  fn interrupt(
    &mut self,
    operation: Operation,
  ) -> Result<Progress<Self::Output, Self::Fault>, Self::Error>;
}

pub trait WorkRecovery {
  type Error;

  fn restore(&mut self) -> Result<(), Self::Error>;
}

pub trait WorkObservation {
  type Output;
  type Fault;
  type Error;

  fn observe(
    &mut self,
    operation: Operation,
  ) -> Result<Progress<Self::Output, Self::Fault>, Self::Error>;
}

pub trait WorkCancellation {
  type Output;
  type Fault;
  type Error;

  fn cancel(
    &mut self,
    operation: Operation,
  ) -> Result<Progress<Self::Output, Self::Fault>, Self::Error>;
}

#[must_use = "run the effect to submit the work"]
pub fn submit<P: WorkSubmission>(
  operation: Operation,
  grant: Grant,
  work: P::Work,
) -> impl Effect<Progress<P::Output, P::Fault>, P::Error, P> {
  move |queue: &mut P| queue.submit(operation, grant, work)
}

#[must_use = "run the effect to report that admitted work is waiting"]
pub fn wake<P: WorkNotification>() -> impl Effect<(), P::Error, P> {
  move |queue: &mut P| queue.wake()
}

#[must_use = "run the effect to start or join the admitted attempt"]
pub fn resume<P: WorkExecution>(
  operation: Operation,
) -> impl Effect<Progress<P::Output, P::Fault>, P::Error, P> {
  move |queue: &mut P| queue.resume(operation)
}

#[must_use = "run the effect to withdraw the running attempt"]
pub fn interrupt<P: WorkExecution>(
  operation: Operation,
) -> impl Effect<Progress<P::Output, P::Fault>, P::Error, P> {
  move |queue: &mut P| queue.interrupt(operation)
}

#[must_use = "run the effect to restore the queue without replaying a running attempt"]
pub fn restore<P: WorkRecovery>() -> impl Effect<(), P::Error, P> {
  move |queue: &mut P| queue.restore()
}

#[must_use = "run the effect to observe the work"]
pub fn observe<P: WorkObservation>(
  operation: Operation,
) -> impl Effect<Progress<P::Output, P::Fault>, P::Error, P> {
  move |queue: &mut P| queue.observe(operation)
}

#[must_use = "run the effect to request cancellation"]
pub fn cancel<P: WorkCancellation>(
  operation: Operation,
) -> impl Effect<Progress<P::Output, P::Fault>, P::Error, P> {
  move |queue: &mut P| queue.cancel(operation)
}

pub trait Dispatch {
  fn assign(&mut self, operation: Operation) -> Result<Assignment, Failure>;

  fn execute(&mut self, operation: Operation, attempt: Attempt) -> Result<Reply, Never>;
}

#[must_use = "reserve an authorized worker for the recorded job"]
pub fn assign<P: Dispatch>(operation: Operation) -> impl Effect<Issued<Assignment>, Failure, P> {
  move |provider: &mut P| {
    let stage = provider.assign(operation)?;
    Ok(Issued { operation, stage })
  }
}

#[must_use = "run an isolated attempt through the queue owner"]
pub fn execute<P: Dispatch>(
  request: Issued<Assignment>,
) -> impl Effect<Completion<Assignment, Reply>, Never, P> {
  move |provider: &mut P| {
    let Ok(reply) = provider.execute(request.operation, request.stage.attempt);
    Ok(Completion { request, reply })
  }
}

pub type DispatchState = State<Assignment, Outcome>;

#[doc = "Save the current worker and generation across turns. A restored job"]
#[doc = "continues its pending attempt without allocating another assignment."]
#[must_use = "this effect does nothing until it is run"]
pub fn dispatch<P: Dispatch>(
  assignment: Issued<Assignment>,
  previous: Option<DispatchState>,
  limit: u32,
) -> impl Effect<DispatchState, Never, P> {
  Sequence::checkpoint(assignment, previous, limit, execute)
}

pub type Receipt = handoff::Outcome<Failure>;
pub type Publishing = handoff::State<Publication, Failure>;

pub trait Publisher {
  fn publish(&mut self, publication: Publication) -> Result<Receipt, Never>;

  fn receipt(&mut self, publication: Publication) -> Result<Receipt, Never>;
}

#[must_use = "recover the destination's receipt before repeating a publication"]
pub fn publish<P: Publisher>(
  publication: Publication,
  previous: Option<Publishing>,
  limit: u32,
) -> impl Effect<Publishing, Never, P> {
  Handoff::checkpoint(publication, previous, limit, perform)
}

#[must_use = "run the publication step on the destination owner"]
pub fn perform<P: Publisher>(
  action: Action<Publication>,
) -> impl Effect<handoff::Reply<Publication, Failure>, Never, P> {
  move |provider: &mut P| {
    let Ok(outcome) = match action {
      Action::Apply(Step::Commit(plan)) => provider.publish(plan),
      Action::Inspect(Step::Commit(plan)) => provider.receipt(plan),
      Action::Apply(Step::Release(_)) | Action::Inspect(Step::Release(_)) => {
        Ok(Receipt::Refused(Failure::Denied))
      }
    };

    Ok(handoff::Reply { action, outcome })
  }
}
