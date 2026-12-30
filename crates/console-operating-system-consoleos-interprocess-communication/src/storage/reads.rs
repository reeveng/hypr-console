//! A reviewed read shares the channel's lifecycle. Queued holds an approval,
//! Received has spent it and awaits the provider. Settlement takes the receipt
//! in the same turn so the next request can use the channel immediately.

use super::{
  Access, Channel, Denied, Dispatch, Effect, Event, OPEN_DOCUMENT, Packet, Slot, Submission,
};
use crate::{Outcome, RequestIdentifier};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[doc = "One consumer for reviewed reads. Restart keeps the channel's retired identifiers."]
pub struct ReadQueue {
  channel: Channel,
}

impl Default for ReadQueue {
  fn default() -> Self {
    let Ok(channel) = Channel::new(super::Binding::Local(0));
    Self { channel }
  }
}

fn open(identifier: RequestIdentifier) -> Result<Packet, Never> {
  Ok(Packet {
    identifier,
    operation: None,
    value: OPEN_DOCUMENT,
  })
}

struct Reads;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Status {
  Succeeded,
  Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Request {
  Allow(RequestIdentifier),
  Revoke(RequestIdentifier),
  Restart,
  Deliver(RequestIdentifier),
  Finished(RequestIdentifier, Status),
}

#[derive(Debug, Eq, PartialEq)]
enum Work {
  Read(RequestIdentifier),
  Acknowledged,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Read(_) => &[Service::FileSystem],
      Self::Acknowledged => &[],
    })
  }
}

#[doc = "Owner = The storage channel owns the reserved slot and its request credit."]
#[doc = "Lifetime = 1 reservation through reply, cancellation or server exit"]
#[doc = "Cost = 1 channel slot and at most one work item per transition"]
#[doc = "Failure = A denied reservation or delivery grants no read."]
#[doc = "Recovery = Revoke or restart settles the reservation and claims the refund."]
#[doc = "Late events = Only the active request identifier can complete a read."]
#[doc = "Authorize Initialize by storage channel -> none"]
#[doc = "Authorize Allow by storage grant holder -> Acknowledged"]
#[doc = "Authorize Revoke by storage grant holder -> Acknowledged"]
#[doc = "Authorize Restart by server supervisor -> Acknowledged"]
#[doc = "Authorize Deliver by reserved channel -> Read"]
#[doc = "Authorize Finished by active reader -> Acknowledged"]
impl SingleEffectMachine for Reads {
  type Input = ();
  type State = ReadQueue;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    _: &(),
    previous: Option<ReadQueue>,
  ) -> Result<SingleTransition<ReadQueue, Work>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => ReadQueue::default(),
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    mut state: ReadQueue,
    request: Request,
  ) -> Result<SingleTransition<ReadQueue, Work>, Never> {
    let effect = match state.update(request) {
      Ok(work) => Some(work),
      Err(Denied) => None,
    };
    Ok(SingleTransition { state, effect })
  }
}

impl ReadQueue {
  pub fn allow_once(&mut self, id: RequestIdentifier) -> Result<(), Denied> {
    self.acknowledge(Request::Allow(id))
  }

  pub fn revoke(&mut self, id: RequestIdentifier) -> Result<(), Denied> {
    self.acknowledge(Request::Revoke(id))
  }

  pub fn restart(&mut self) -> Result<(), Denied> {
    self.acknowledge(Request::Restart)
  }

  fn acknowledge(&mut self, request: Request) -> Result<(), Denied> {
    let Ok(effect) = Reads::apply_to(self, request);

    match effect {
      Some(Work::Acknowledged) => Ok(()),
      None | Some(Work::Read(_)) => Err(Denied),
    }
  }

  #[doc = "A failed provider call consumes the grant as well."]
  pub fn deliver<Provider, T, E>(
    &mut self,
    id: RequestIdentifier,
    provider: &mut Provider,
    read: impl FnOnce(&mut Provider) -> Result<T, E>,
  ) -> Result<Result<T, E>, Denied> {
    let Ok(effect) = Reads::apply_to(self, Request::Deliver(id));
    let active = match effect {
      Some(Work::Read(active)) => active,
      None | Some(Work::Acknowledged) => return Err(Denied),
    };
    let result = read(provider);
    let status = match &result {
      Ok(_) => Status::Succeeded,
      Err(_provider_error) => Status::Failed,
    };
    self.acknowledge(Request::Finished(active, status))?;
    Ok(result)
  }

  fn update(&mut self, request: Request) -> Result<Work, Denied> {
    match request {
      Request::Allow(id) => self.allow(id),
      Request::Revoke(id) => self.withdraw(id),
      Request::Restart => self.replace_server(),
      Request::Deliver(id) => self.receive(id),
      Request::Finished(id, status) => self.finish(id, status),
    }
  }

  fn withdraw(&mut self, id: RequestIdentifier) -> Result<Work, Denied> {
    let Ok(slot) = self.channel.slot();
    let packet = super::queued(slot)?;
    (packet.identifier == id).then_some(()).ok_or(Denied)?;
    self.channel.revoke(packet)?;
    self.settle(Event::Cancel(id), id, Outcome::Cancelled)
  }

  fn replace_server(&mut self) -> Result<Work, Denied> {
    let Ok(slot) = self.channel.slot();

    match slot {
      Slot::Free => Ok(Work::Acknowledged),
      Slot::Queued(packet) => {
        self.settle(Event::ServerExit, packet.identifier, Outcome::PeerExited)
      }
      Slot::Received(_) | Slot::Ready(_) => Err(Denied),
    }
  }

  fn finish(&mut self, identifier: RequestIdentifier, status: Status) -> Result<Work, Denied> {
    let value = match status {
      Status::Succeeded => 1,
      Status::Failed => 0,
    };
    self.settle(
      Event::Reply { identifier, value },
      identifier,
      Outcome::Reply(value),
    )
  }

  fn allow(&mut self, identifier: RequestIdentifier) -> Result<Work, Denied> {
    let Ok(packet) = open(identifier);
    let Ok(submission) = self.channel.review(packet);
    let request = match submission {
      Submission::Document(request) => request,
      Submission::Message | Submission::Invalid => return Err(Denied),
    };
    let Ok(next) = self.channel.submit(Dispatch::Approved(request));
    (next.effect == Some(Effect::Reserved))
      .then_some(())
      .ok_or(Denied)?;
    self.channel = next.state;
    Ok(Work::Acknowledged)
  }

  fn receive(&mut self, identifier: RequestIdentifier) -> Result<Work, Denied> {
    let Ok(packet) = open(identifier);
    let mut next = self.channel;
    let Ok(effect) = next.observe(Event::Receive(packet));
    (effect == Some(Effect::Received))
      .then_some(())
      .ok_or(Denied)?;
    next.claim(Access::Read)?;
    self.channel = next;
    Ok(Work::Read(identifier))
  }

  fn settle(
    &mut self,
    event: Event,
    id: RequestIdentifier,
    expected: Outcome,
  ) -> Result<Work, Denied> {
    let Ok(effect) = self.channel.observe(event);
    let receipt = match effect {
      Some(Effect::Refunded { receipt, .. }) => receipt,
      None | Some(Effect::Reserved | Effect::Received | Effect::Claimed(_)) => {
        return Err(Denied);
      }
    };
    let Ok(claimed) = self.channel.observe(Event::Take(id));
    ((receipt.outcome, claimed) == (expected, Some(Effect::Claimed(receipt))))
      .then_some(Work::Acknowledged)
      .ok_or(Denied)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const FIRST: RequestIdentifier = RequestIdentifier(1);
  const NEXT: RequestIdentifier = RequestIdentifier(2);

  #[test]
  fn only_the_first_matching_delivery_can_request_io() -> Result<(), Denied> {
    let mut queue = ReadQueue::default();
    queue.allow_once(FIRST)?;
    let Ok(started) = Reads::apply_to(&mut queue, Request::Deliver(FIRST));
    assert_eq!(started, Some(Work::Read(FIRST)));
    assert_eq!(queue.channel.claim(Access::Read), Err(Denied));
    let active = queue.channel;
    assert!(matches!(active.slot(), Ok(Slot::Received(_))));

    for request in [
      Request::Deliver(FIRST),
      Request::Revoke(FIRST),
      Request::Restart,
      Request::Allow(NEXT),
      Request::Finished(NEXT, Status::Succeeded),
    ] {
      let Ok(effect) = Reads::apply_to(&mut queue, request);
      assert_eq!(effect, None);
      assert_eq!(queue.channel, active);
    }

    queue.acknowledge(Request::Finished(FIRST, Status::Failed))?;
    assert_eq!(queue.channel.slot(), Ok(Slot::Free));
    assert_eq!(queue.allow_once(FIRST), Err(Denied));
    queue.allow_once(NEXT)?;
    let Ok(repeated) = Reads::apply_to(&mut queue, Request::Finished(FIRST, Status::Succeeded));
    assert_eq!(repeated, None);
    assert_eq!(
      queue.deliver(NEXT, &mut (), |_| Ok::<_, Denied>(42)),
      Ok(Ok(42))
    );
    Ok(())
  }
}
