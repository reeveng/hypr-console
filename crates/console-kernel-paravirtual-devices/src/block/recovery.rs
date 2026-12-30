//! One DMA chain owns the recovery buffer. A matching completion or a
//! status-only rejection returns ownership. Ambiguous results retire the
//! buffer permanently, including when a late reply looks successful.

use super::{BlockError, split_queue::Transfer};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Completion {
  pub id: u32,
  pub written: u32,
  pub status: u8,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Chain {
  index: u16,
  head: u16,
  request: Transfer,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum Queue {
  Available(u16),
  Submitting {
    index: u16,
    request: Transfer,
  },
  Waiting(Chain),
  Checking(Chain),
  #[default]
  Retired,
}

pub enum Request {
  Start(Transfer),
  Submitted { index: u16, head: u16 },
  Polled { index: u16, produced: u16 },
  Completed { index: u16, result: Completion },
  Timeout(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
  Submit {
    indices: (u16, u16),
    request: Transfer,
  },
  Poll(u16),
  Inspect(u16),
  Payload,
  Failed(BlockError),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Submit { .. } | Self::Poll(_) | Self::Inspect(_) | Self::Payload => {
        &[Service::BlockDevice]
      }
      Self::Failed(_) => &[],
    })
  }
}

#[doc = "Owner = One recovery queue owns the DMA chain and payload buffer."]
#[doc = "Lifetime = 1 outstanding transfer until completion or driver timeout"]
#[doc = "Cost = 1 chain and at most one transport action per turn"]
#[doc = "Failure = Timeout or ambiguous status retires the buffer. A status-only rejection returns it."]
#[doc = "Recovery = Reuse only an available queue or install fresh memory after retirement."]
#[doc = "Late events = Check phase, submission index and descriptor head before accepting a payload."]
#[doc = "Authorize Initialize by recovery driver -> none"]
#[doc = "Authorize Start by exclusive queue owner -> Submit"]
#[doc = "Authorize Submitted by descriptor publisher -> Poll"]
#[doc = "Authorize Polled by used ring reader -> Poll, Inspect, Failed"]
#[doc = "Authorize Completed by descriptor inspector -> Payload, Failed"]
#[doc = "Authorize Timeout by driver enforcing the poll budget -> Failed"]
impl SingleEffectMachine for Queue {
  type Input = u16;
  type State = Self;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    index: &u16,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Work>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self::Available(*index),
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, event: Request) -> Result<SingleTransition<Self, Work>, Never> {
    match (state, event) {
      (Self::Available(current), Request::Start(request)) => {
        let index = current.wrapping_add(1);
        Self::Submitting { index, request }.issue(Work::Submit {
          indices: (current, index),
          request,
        })
      }
      (Self::Submitting { index, request }, Request::Submitted { index: reply, head }) => {
        Self::submitted(index, request, (reply, head))
      }
      (Self::Waiting(chain), Request::Polled { index, produced }) => {
        chain.polled((index, produced))
      }
      (Self::Waiting(chain), Request::Timeout(index)) => match chain.index.wrapping_sub(index) {
        0 => Self::Retired.issue(Work::Failed(BlockError::Timeout)),
        1.. => Self::Waiting(chain).idle(),
      },
      (Self::Checking(chain), Request::Completed { index, result }) => {
        chain.finish(index, result)
      }
      (
        unchanged @ Self::Available(_),
        Request::Submitted { .. }
        | Request::Polled { .. }
        | Request::Completed { .. }
        | Request::Timeout(_),
      )
      | (
        unchanged @ Self::Submitting { .. },
        Request::Start(_)
        | Request::Polled { .. }
        | Request::Completed { .. }
        | Request::Timeout(_),
      )
      | (
        unchanged @ Self::Waiting(_),
        Request::Start(_) | Request::Submitted { .. } | Request::Completed { .. },
      )
      | (
        unchanged @ Self::Checking(_),
        Request::Start(_)
        | Request::Submitted { .. }
        | Request::Polled { .. }
        | Request::Timeout(_),
      )
      | (
        unchanged @ Self::Retired,
        Request::Start(_)
        | Request::Submitted { .. }
        | Request::Polled { .. }
        | Request::Completed { .. }
        | Request::Timeout(_),
      ) => unchanged.idle(),
    }
  }
}

impl Queue {
  fn submitted(
    index: u16,
    request: Transfer,
    (reply, head): (u16, u16),
  ) -> Result<SingleTransition<Self, Work>, Never> {
    match index.wrapping_sub(reply) {
      0 => Self::Waiting(Chain {
        index,
        head,
        request,
      })
      .issue(Work::Poll(index)),
      1.. => Self::Submitting { index, request }.idle(),
    }
  }

  fn issue(self, work: Work) -> Result<SingleTransition<Self, Work>, Never> {
    Ok(SingleTransition {
      state: self,
      effect: Some(work),
    })
  }

  fn idle(self) -> Result<SingleTransition<Self, Work>, Never> {
    Ok(SingleTransition {
      state: self,
      effect: None,
    })
  }
}

impl Chain {
  fn polled(self, (index, produced): (u16, u16)) -> Result<SingleTransition<Queue, Work>, Never> {
    match (self.index.wrapping_sub(index), index.wrapping_sub(produced)) {
      (1.., _) => Queue::Waiting(self).idle(),
      (0, 1) => Queue::Waiting(self).issue(Work::Poll(index)),
      (0, 0) => Queue::Checking(self).issue(Work::Inspect(index)),
      (0, 2..) => Queue::Retired.issue(Work::Failed(BlockError::Completion)),
    }
  }

  fn finish(
    self,
    index: u16,
    Completion {
      id,
      written,
      status,
    }: Completion,
  ) -> Result<SingleTransition<Queue, Work>, Never> {
    match (
      self.index.wrapping_sub(index),
      id.abs_diff(u32::from(self.head)),
    ) {
      (1.., _) => Queue::Checking(self).idle(),
      (0, 1..) => Queue::Retired.issue(Work::Failed(BlockError::Completion)),
      (0, 0) => self.status(written, status),
    }
  }

  fn status(self, written: u32, status: u8) -> Result<SingleTransition<Queue, Work>, Never> {
    let checked = self.request.check_completion(written, status);

    match (checked, status, written) {
      (Ok(()), _, _) => Queue::Available(self.index).issue(Work::Payload),
      (Err(BlockError::Device), 1 | 2, 1) => {
        Queue::Available(self.index).issue(Work::Failed(BlockError::Device))
      }
      (Err(failure), _, _) => Queue::Retired.issue(Work::Failed(failure)),
    }
  }
}
