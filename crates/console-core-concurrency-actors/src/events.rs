//! A caller-owned inbox bounds outstanding requests across actors. Accepted
//! requests occupy capacity until their completions are received. Each reply
//! owns one reserved slot and can publish a result or a closure outcome.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_time::Duration;
use std::fmt;
use std::num::NonZeroU16;
use std::sync::mpsc::{
  Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError, sync_channel,
};

use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_state_machine::MultiEffectMachine;

use super::{Actor, Envelope, Reply, ReplyTo, SendError, StopReason};

#[derive(Debug, PartialEq, Eq)]
pub struct Completion<Id, E> {
  pub id: Id,
  pub result: Result<Vec<E>, SendError<E>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SubmitError<R> {
  MailboxFull(R),
  CompletionsFull(R),
  Closed(R),
  InvalidEnvelope,
}

impl<R> fmt::Display for SubmitError<R> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::MailboxFull(_) => to.write_str("the actor's mailbox is full"),
      Self::CompletionsFull(_) => to.write_str("the caller's completion inbox is full"),
      Self::Closed(_) => to.write_str("the actor has ended"),
      Self::InvalidEnvelope => to.write_str("the rejected envelope contained no request"),
    }
  }
}

impl<R: fmt::Debug> std::error::Error for SubmitError<R> {}

pub struct Completions<Id, E> {
  send: SyncSender<Completion<Id, E>>,
  receive: Receiver<Completion<Id, E>>,
  available: u16,
}

impl<Id, E> Completions<Id, E> {
  pub fn new(capacity: NonZeroU16) -> Result<Self, Never> {
    let Ok(slots) = index(capacity.get());
    let (send, receive) = sync_channel(slots);

    Ok(Self {
      send,
      receive,
      available: capacity.get(),
    })
  }

  pub fn try_recv(&mut self) -> Result<Completion<Id, E>, TryRecvError> {
    let completion = self.receive.try_recv()?;
    self.available = self.available.within_limits_add(1);

    Ok(completion)
  }

  pub fn recv_timeout(
    &mut self,
    timeout: Duration,
  ) -> Result<Completion<Id, E>, RecvTimeoutError> {
    let completion = self.receive.recv_timeout(timeout)?;
    self.available = self.available.within_limits_add(1);

    Ok(completion)
  }
}

type Deliver<E> = Box<dyn FnOnce(Reply<E>) -> Result<(), StopReason> + Send>;

pub(crate) struct EventReply<E> {
  deliver: Option<Deliver<E>>,
}

impl<E> EventReply<E> {
  pub(crate) fn finish(mut self, result: Reply<E>) -> Result<(), StopReason> {
    let delivery = self.deliver.take();

    match delivery {
      Some(deliver) => deliver(result),
      None => Err(StopReason::ReplyAbandoned),
    }
  }
}

impl<E> Drop for EventReply<E> {
  fn drop(&mut self) {
    let delivery = self.deliver.take();

    match delivery {
      Some(deliver) => {
        let _reported_or_inbox_gone = deliver(Err(SendError::Closed));
      }
      None => {}
    }
  }
}

impl<Id: Send + 'static, E: Send + 'static> Completions<Id, E> {
  fn reply_for(&self, id: Id) -> Result<EventReply<E>, Never> {
    let send = self.send.clone();
    let deliver = Box::new(
      move |result| match send.try_send(Completion { id, result }) {
        Ok(()) => Ok(()),
        Err(TrySendError::Disconnected(_)) => Err(StopReason::ReplyAbandoned),
        Err(TrySendError::Full(_)) => {
          console_core_logging::warn!("the actor's reserved completion queue was full");
          Err(StopReason::ReplyAbandoned)
        }
      },
    );
    Ok(EventReply {
      deliver: Some(deliver),
    })
  }
}

impl<M: MultiEffectMachine<Effect: Send + 'static>> Actor<M> {
  pub fn try_submit<Id: Copy + Send + 'static>(
    &self,
    completions: &mut Completions<Id, M::Effect>,
    id: Id,
    request: M::Request,
  ) -> Result<(), SubmitError<M::Request>> {
    match completions.available {
      0 => return Err(SubmitError::CompletionsFull(request)),
      _ => {}
    }

    let Ok(reply) = completions.reply_for(id);

    match self
      .mailbox
      .try_send(Envelope::Send(request, ReplyTo::Event(reply)))
    {
      Ok(()) => {
        completions.available = completions.available.within_limits_subtract(1);

        Ok(())
      }
      Err(rejected) => rejected_submission(rejected),
    }
  }
}

fn rejected_submission<M: MultiEffectMachine>(
  rejected: TrySendError<Envelope<M>>,
) -> Result<(), SubmitError<M::Request>> {
  type Reject<R> = fn(R) -> SubmitError<R>;

  let (envelope, error): (_, Reject<M::Request>) = match rejected {
    TrySendError::Full(envelope) => (envelope, SubmitError::MailboxFull),
    TrySendError::Disconnected(envelope) => (envelope, SubmitError::Closed),
  };

  match envelope {
    Envelope::Send(request, ReplyTo::Event(mut reply)) => {
      reply.deliver = None;

      Err(error(request))
    }
    Envelope::Send(request, ReplyTo::Waiting(_)) => Err(error(request)),
    Envelope::Read(_) | Envelope::End => Err(SubmitError::InvalidEnvelope),
  }
}
