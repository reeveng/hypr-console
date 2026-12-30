//! An attempt owns exactly one outstanding request. Its issuer supplies a fresh
//! identifier for each asynchronous attempt, including a retry of the same
//! document. The channel separately authenticates and retires each transfer.

use super::record::{Body, Image, Selector};
use super::{Damaged, Document};
use crate::interprocess_communication::{RequestIdentifier, block};
use console_core_computer_concepts::Equality;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_program_contract::services::storage::Block;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attempt {
  Reopen(RequestIdentifier),
  #[doc = "Only the exclusive owner of a slot already checked for vacancy may persist."]
  Persist(RequestIdentifier, Document),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
  Reopened(Option<Document>),
  Persisted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sector {
  Body,
  Selector,
}

impl Sector {
  pub fn block(self) -> Result<Block, Never> {
    Ok(match self {
      Self::Body => Block(0),
      Self::Selector => Block(1),
    })
  }
}

impl Image {
  pub fn sector(self) -> Result<Sector, Never> {
    Ok(match self {
      Self::Body(_) => Sector::Body,
      Self::Selector(_) => Sector::Selector,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Barrier {
  Body,
  Selector,
  Confirmation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockRequest {
  Read(RequestIdentifier, Sector),
  Write(RequestIdentifier, Image),
  Flush(RequestIdentifier, Barrier),
}

impl EffectDependencies for BlockRequest {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::BlockDevice])
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Completion<E> {
  attempt: RequestIdentifier,
  reply: Reply<E>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply<E> {
  Selector(Result<Selector, E>),
  Body(Result<Body, E>),
  Written(Sector, Result<(), E>),
  Flushed(Barrier, Result<(), E>),
}

impl<E: From<Damaged>> Completion<E> {
  #[doc = "Consume the borrowed sector immediately. No DMA or device buffer survives this turn."]
  pub fn read(
    attempt: RequestIdentifier,
    sector: Sector,
    result: Result<&block::Sector, E>,
  ) -> Result<Self, Never> {
    let reply = match sector {
      Sector::Selector => Reply::Selector(result.map(|bytes| {
        let Ok(selector) = Selector::read(bytes);
        selector
      })),
      Sector::Body => Reply::Body(result.and_then(|bytes| Body::read(bytes).map_err(E::from))),
    };
    Ok(Self { attempt, reply })
  }

  pub fn written(
    attempt: RequestIdentifier,
    sector: Sector,
    result: Result<(), E>,
  ) -> Result<Self, Never> {
    Ok(Self {
      attempt,
      reply: Reply::Written(sector, result),
    })
  }

  pub fn flushed(
    attempt: RequestIdentifier,
    barrier: Barrier,
    result: Result<(), E>,
  ) -> Result<Self, Never> {
    Ok(Self {
      attempt,
      reply: Reply::Flushed(barrier, result),
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Machine<E> {
  Pending(Pending),
  Finished(Result<Outcome, E>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
  attempt: RequestIdentifier,
  stage: Stage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
  ReadSelector,
  ReadBody(Result<[u8; 8], Damaged>),
  Confirm(Document),
  WriteBody { body: Image, selector: Image },
  FlushBody(Image),
  WriteSelector(Image),
  FlushSelector,
}

type Turn<E> = SingleTransition<Machine<E>, BlockRequest>;

impl<E> Machine<E> {
  fn silent(self) -> Result<Turn<E>, Never> {
    Ok(SingleTransition {
      state: self,
      effect: None,
    })
  }

  fn issue(attempt: RequestIdentifier, stage: Stage) -> Result<Turn<E>, Never> {
    let request = match stage {
      Stage::ReadSelector => BlockRequest::Read(attempt, Sector::Selector),
      Stage::ReadBody(_) => BlockRequest::Read(attempt, Sector::Body),
      Stage::Confirm(_) => BlockRequest::Flush(attempt, Barrier::Confirmation),
      Stage::WriteBody { body, .. } => BlockRequest::Write(attempt, body),
      Stage::FlushBody(_) => BlockRequest::Flush(attempt, Barrier::Body),
      Stage::WriteSelector(selector) => BlockRequest::Write(attempt, selector),
      Stage::FlushSelector => BlockRequest::Flush(attempt, Barrier::Selector),
    };

    Ok(SingleTransition {
      state: Self::Pending(Pending { attempt, stage }),
      effect: Some(request),
    })
  }
}

#[doc = "Owner = The filesystem service owns one exclusive publication attempt and its reply."]
#[doc = "Lifetime = 1 attempt under the channel deadline, with a fresh identifier on retry."]
#[doc = "Cost = 4 block calls for persistence or 3 for recovery, one sector buffer at a time."]
#[doc = "Failure = An authenticated refusal, cancellation or I/O error ends the attempt."]
#[doc = "Recovery = Reopen and confirm media before retry. Never reissue saved work."]
#[doc = "Late events = A reply must match the pending attempt and exact transfer or barrier."]
#[doc = "Authorize Initialize by the exclusive volume owner -> Read, Write"]
#[doc = "Authorize Completion by the authenticated block endpoint -> Read, Write, Flush"]
impl<E: From<Damaged>> SingleEffectMachine for Machine<E> {
  type Input = Attempt;
  type State = Self;
  type Request = Completion<E>;
  type Effect = BlockRequest;

  fn initialize(input: &Attempt, previous: Option<Self>) -> Result<Turn<E>, Never> {
    match previous {
      Some(saved) => return saved.silent(),
      None => {}
    }

    match *input {
      Attempt::Reopen(attempt) => Self::issue(attempt, Stage::ReadSelector),
      Attempt::Persist(attempt, document) => {
        let Ok((body, selector)) = Image::pair(document);
        Self::issue(attempt, Stage::WriteBody { body, selector })
      }
    }
  }

  fn handle(state: Self, completion: Completion<E>) -> Result<Turn<E>, Never> {
    let pending = match state {
      Self::Pending(pending) => pending,
      Self::Finished(_) => return state.silent(),
    };

    match Equality::from(pending.attempt == completion.attempt) {
      Equality::Unequal => return state.silent(),
      Equality::Equal => {}
    }

    let attempt = pending.attempt;
    let next = match (pending.stage, completion.reply) {
      (Stage::ReadSelector, Reply::Selector(result)) => {
        return match result {
          Ok(Selector::Vacant) => Self::Finished(Ok(Outcome::Reopened(None))).silent(),
          Ok(Selector::Selected(checksum)) => Self::issue(attempt, Stage::ReadBody(checksum)),
          Err(error) => Self::Finished(Err(error)).silent(),
        };
      }
      (Stage::ReadBody(checksum), Reply::Body(result)) => {
        result.and_then(|body| body.selected(checksum).map(Stage::Confirm).map_err(E::from))
      }
      (Stage::Confirm(document), Reply::Flushed(Barrier::Confirmation, result)) => {
        return Self::Finished(result.map(|()| Outcome::Reopened(Some(document)))).silent();
      }
      (Stage::WriteBody { selector, .. }, Reply::Written(Sector::Body, result)) => {
        result.map(|()| Stage::FlushBody(selector))
      }
      (Stage::FlushBody(selector), Reply::Flushed(Barrier::Body, result)) => {
        result.map(|()| Stage::WriteSelector(selector))
      }
      (Stage::WriteSelector(_), Reply::Written(Sector::Selector, result)) => {
        result.map(|()| Stage::FlushSelector)
      }
      (Stage::FlushSelector, Reply::Flushed(Barrier::Selector, result)) => {
        return Self::Finished(result.map(|()| Outcome::Persisted)).silent();
      }
      _ => return state.silent(),
    };

    match next {
      Ok(stage) => Self::issue(attempt, stage),
      Err(error) => Self::Finished(Err(error)).silent(),
    }
  }
}
