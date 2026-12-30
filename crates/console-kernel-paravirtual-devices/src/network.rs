//! One split ring per direction and device instance. Only a matching used
//! entry can release a posted buffer. Both indices wrap at 16 bits.

use console_core_state_machine::identity::{Generation, Tagged};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

pub mod watchdog;

pub const SIZE: u16 = 256;
pub const HEADER: u32 = 10;
pub const MTU: u32 = 1514;
pub const CAPACITY: u32 = HEADER + MTU;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
  Receive,
  Transmit,
}

impl Direction {
  pub fn number(self) -> Result<u32, Never> {
    Ok(match self {
      Self::Receive => 0,
      Self::Transmit => 1,
    })
  }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Invalid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
  Host,
  Device,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostId {
  direction: Direction,
  generation: Generation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ring {
  post: PostId,
  consumed: u16,
  owner: Owner,
}

pub enum Request {
  Post,
  Completed {
    operation: PostId,
    head: u32,
    length: u32,
  },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
  Publish { direction: Direction, index: u16 },
  Release { length: u32 },
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Network])
  }
}

impl Ring {
  pub fn pending(&self) -> Result<Option<u16>, Never> {
    Ok(match self.owner {
      Owner::Host => None,
      Owner::Device => Some(self.consumed.wrapping_add(1)),
    })
  }

  #[doc = "Validate the producer index before reading any used entry."]
  pub fn entry(&self, produced: u16) -> Result<Option<Tagged<PostId, u16>>, Invalid> {
    match (self.owner, produced.wrapping_sub(self.consumed)) {
      (Owner::Host | Owner::Device, 0) => Ok(None),
      (Owner::Device, 1) => Ok(Some(Tagged {
        id: self.post,
        value: self.consumed.rem_euclid(SIZE),
      })),
      (Owner::Host, 1..) | (Owner::Device, 2..) => Err(Invalid),
    }
  }

  fn complete(
    &mut self,
    operation: PostId,
    (head, length): (u32, u32),
  ) -> Result<Option<Work>, Never> {
    let Ok(pending) = self.pending();
    let generation_gap = operation.generation.0.abs_diff(self.post.generation.0);
    Ok(
      match (
        pending,
        operation.direction,
        self.post.direction,
        generation_gap,
        head,
        length,
      ) {
        (Some(index), Direction::Receive, Direction::Receive, 0, 0, 24..=CAPACITY)
        | (Some(index), Direction::Transmit, Direction::Transmit, 0, 0, 0) => {
          self.owner = Owner::Host;
          self.consumed = index;
          Some(Work::Release { length })
        }
        _ => None,
      },
    )
  }
}

#[doc = "Owner = The adapter owns one buffer for this direction and lends it only while posted."]
#[doc = "Lifetime = 1 post until validated completion or verified device reset"]
#[doc = "Cost = 1 descriptor and at most one release or publish per turn"]
#[doc = "Failure = Busy or exhausted posts and invalid replies leave the buffer with its current owner."]
#[doc = "Recovery = After an ambiguous completion, reset the device before reusing its memory."]
#[doc = "Late events = Check the observed index at entry and the post generation and direction at release."]
#[doc = "Authorize Initialize by queue installer -> none"]
#[doc = "Authorize Post by host holding the buffer -> Publish"]
#[doc = "Authorize Completed by queue driver with the validated entry -> Release"]
impl SingleEffectMachine for Ring {
  type Input = Direction;
  type State = Self;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    direction: &Direction,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Work>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self {
        post: PostId {
          direction: *direction,
          generation: Generation(0),
        },
        consumed: 0,
        owner: Owner::Host,
      },
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  #[doc = "A refused post or invalid completion leaves the owner unchanged and issues no work."]
  fn handle(mut state: Self, request: Request) -> Result<SingleTransition<Self, Work>, Never> {
    let effect = match (state.owner, request) {
      (Owner::Host, Request::Post) => match state.post.generation.0.checked_add(1) {
        Some(next) => {
          state.post.generation = Generation(next);
          state.owner = Owner::Device;
          Some(Work::Publish {
            direction: state.post.direction,
            index: state.consumed.wrapping_add(1),
          })
        }
        None => None,
      },
      (
        Owner::Device,
        Request::Completed {
          operation,
          head,
          length,
        },
      ) => {
        let Ok(release) = state.complete(operation, (head, length));
        release
      }
      (Owner::Device, Request::Post) | (Owner::Host, Request::Completed { .. }) => None,
    };
    Ok(SingleTransition { state, effect })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn restoring_an_exhausted_ring_does_not_reuse_a_post_identifier() {
    let saved = Ring {
      post: PostId {
        direction: Direction::Transmit,
        generation: Generation(u128::MAX),
      },
      consumed: u16::MAX,
      owner: Owner::Host,
    };
    let Ok(mut restored) = Ring::initialize(&Direction::Transmit, Some(saved));
    assert_eq!(restored.state.observe(Request::Post), Ok(None));
    assert_eq!(restored.state, saved);
    assert_eq!(restored.state.entry(0), Err(Invalid));
  }
}
