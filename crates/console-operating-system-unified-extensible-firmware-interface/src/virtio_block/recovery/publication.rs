//! One replacement at a time. Each turn inspects at most one used entry.
//! The queue owns DMA until its matching completion or permanent retirement.
//! Only a status-only refusal releases the chain. Verify the original bytes
//! before making the previously confirmed version available.
use super::queue::{self, Port, Queue};
use console_core_computer_concepts::Equality;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition, portable::Effect,
};
use console_kernel::paravirtual_devices::block::{
  BlockError,
  split_queue::{SectorData, Transfer},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Publication {
  New,
  Writing(u64),
  Flushing(u64),
  Verifying(u64),
  Recovering(u64),
  Finished,
}

pub(super) enum Request {
  Start(u64),
  Completed { operation: Transfer },
  Rejected,
  Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
  Published,
  Preserved,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Issue(Transfer),
  Finish(Result<Outcome, BlockError>),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::BlockDevice])
  }
}

#[doc = "Authorize Initialize by the volume owner -> none"]
#[doc = "Authorize Start by the sole staged record writer -> Issue"]
#[doc = "Authorize Completed by the queue after matching the used descriptor -> Issue, Finish"]
#[doc = "Authorize Failed by the readback verifier -> Finish"]
#[doc = "Authorize Rejected by the queue after a status-only refusal -> Issue"]
#[doc = "Owner = The pending write owns the sector, candidate bytes and exclusive transfer chain."]
#[doc = "Lifetime = 1 shared poll budget from submission through readback."]
#[doc = "Cost = 3 transfers at most, with one outstanding descriptor chain."]
#[doc = "Failure = Report an uncertain result unless readback proves the new or previous bytes."]
#[doc = "Recovery = A rejected write requires verification of the previous sector before reuse."]
#[doc = "Late events = Only a matching transfer advances a live phase. Finished cannot issue again."]
impl SingleEffectMachine for Publication {
  type State = Self;
  type Input = ();
  type Request = Request;
  type Effect = Work;

  fn initialize(_: &(), previous: Option<Self>) -> Result<SingleTransition<Self, Work>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self::New,
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, request: Request) -> Result<SingleTransition<Self, Work>, Never> {
    use Publication::*;
    use Transfer::*;
    use Work::*;
    let update = match (state, request) {
      (New, Request::Start(n)) => Some((Writing(n), Issue(Write(n)))),
      (_, Request::Completed { operation }) => {
        let Ok(next) = state.completed(operation);
        next
      }
      (Writing(n), Request::Rejected) => Some((Recovering(n), Issue(Read(n)))),
      (Writing(_) | Flushing(_) | Verifying(_) | Recovering(_), Request::Failed) => {
        Some((Finished, Finish(Err(BlockError::Completion))))
      }
      _ => None,
    };
    Ok(update.map_or(
      SingleTransition {
        state,
        effect: None,
      },
      |(next, effect)| SingleTransition {
        state: next,
        effect: Some(effect),
      },
    ))
  }
}

impl Publication {
  fn completed(self, operation: Transfer) -> Result<Option<(Self, Work)>, Never> {
    use Publication::*;
    use Transfer::*;
    use Work::*;
    Ok(match (self, operation) {
      (Writing(sector), Write(n)) => (n == sector).then_some((Flushing(n), Issue(Flush))),
      (Recovering(sector), Read(n)) => {
        (n == sector).then_some((Finished, Finish(Ok(Outcome::Preserved))))
      }
      (Flushing(n), Flush) => Some((Verifying(n), Issue(Read(n)))),
      (Verifying(sector), Read(n)) => {
        (n == sector).then_some((Finished, Finish(Ok(Outcome::Published))))
      }
      _ => None,
    })
  }
}

pub(super) struct Pending {
  machine: Publication,
  transfer: Transfer,
  pub(super) index: u16,
  budget: u32,
}

impl Pending {
  pub(super) fn begin(
    queue: &mut Queue,
    port: &mut impl Port,
    sector: u64,
    data: SectorData,
    budget: u32,
  ) -> Result<Self, BlockError> {
    let Ok(initial) = Publication::initialize(&(), None);
    let mut machine = initial.state;
    let Ok(work) = machine.observe(Request::Start(sector));
    let transfer = match work {
      Some(Work::Issue(operation)) => operation,
      Some(Work::Finish(_)) | None => return Err(BlockError::Completion),
    };
    let index = queue::submit(queue, port, transfer, data)?;
    Ok(Self {
      machine,
      transfer,
      index,
      budget,
    })
  }

  #[must_use = "poll only once on the port that accepted this chain"]
  pub(super) fn advance<P: Port>(
    &mut self,
    queue: &mut Queue,
    expected: &SectorData,
    previous: &SectorData,
  ) -> impl Effect<Option<Outcome>, BlockError, P> {
    move |port: &mut P| {
      let payload = queue::once(queue, port, self.index, self.budget);
      let remaining = self.budget.checked_sub(1).ok_or(BlockError::Timeout)?;
      self.budget = remaining;
      let request = match (self.machine, &*queue, payload) {
        (_, _, Ok(None)) => return Ok(None),
        (Publication::Writing(_), Queue::Available(_), Err(BlockError::Device)) => {
          Request::Rejected
        }
        (_, _, Err(error)) => return Err(error),
        (_, _, Ok(Some(data))) => {
          let Ok(request) = self.readback(&data, expected, previous);
          request
        }
      };
      self.execute(queue, port, request)
    }
  }

  fn readback(
    &self,
    data: &SectorData,
    expected: &SectorData,
    previous: &SectorData,
  ) -> Result<Request, Never> {
    let completed = Request::Completed {
      operation: self.transfer,
    };
    let reference = match self.machine {
      Publication::Recovering(_) => previous,
      Publication::Verifying(_) => expected,
      Publication::New
      | Publication::Writing(_)
      | Publication::Flushing(_)
      | Publication::Finished => return Ok(completed),
    };

    Ok(match Equality::from(data == reference) {
      Equality::Equal => completed,
      Equality::Unequal => Request::Failed,
    })
  }

  fn execute(
    &mut self,
    queue: &mut Queue,
    port: &mut impl Port,
    request: Request,
  ) -> Result<Option<Outcome>, BlockError> {
    let Ok(work) = self.machine.observe(request);

    match work {
      Some(Work::Issue(next)) => {
        self.transfer = next;
        let index = queue::submit(queue, port, next, [0; 512])?;
        self.index = index;
        Ok(None)
      }
      Some(Work::Finish(result)) => result.map(Some),
      None => Err(BlockError::Completion),
    }
  }
}
