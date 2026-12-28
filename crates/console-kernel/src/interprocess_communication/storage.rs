//! One storage channel serves one document. Only a fresh request can trigger
//! review. Each authorization is for one exact packet on that channel and
//! can be consumed only after the service has received it.
//!
//! Only the trusted supervisor installs an approval, never a syscall.

use super::{Effect, Event, Packet, Slot, State, system_call::OPEN_DOCUMENT};
use console_core_never::Never;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
  Read,
  Write,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Submission {
  Invalid,
  Message,
  Document(Request),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
  packet: Packet,
  pub access: Access,
}

impl State {
  pub fn storage_request(mut self, packet: Packet) -> Result<Submission, Never> {
    let Ok(result) = self.apply(Event::Submit(packet));

    Ok(match result {
      Some(Effect::Reserved) => {
        let Ok(submission) = classify(packet);
        submission
      }
      None | Some(Effect::Claimed(_) | Effect::Received | Effect::Refunded { .. }) => {
        Submission::Invalid
      }
    })
  }
}

fn classify(packet: Packet) -> Result<Submission, Never> {
  let access = match (packet.operation, packet.value) {
    (None, OPEN_DOCUMENT) => Access::Read,
    (None, _) => return Ok(Submission::Message),
    (Some(_), _) => Access::Write,
  };
  Ok(Submission::Document(Request { packet, access }))
}

#[derive(Default)]
pub struct Window(Option<Request>);

#[derive(Debug, Eq, PartialEq)]
pub struct Denied;

impl Window {
  pub fn approve(&mut self, request: Request) -> Result<(), Never> {
    self.0 = Some(request);
    Ok(())
  }

  pub fn clear(&mut self) -> Result<(), Never> {
    self.0 = None;
    Ok(())
  }

  #[doc = "Withdraw only the matching queued approval. A late withdrawal must leave a replacement intact."]
  pub fn revoke(&mut self, slot: Slot) -> Result<(), Denied> {
    let packet = queued(slot)?;
    (self.0.map(|request| request.packet) == Some(packet))
      .then_some(())
      .ok_or(Denied)?;
    self.0 = None;
    Ok(())
  }

  pub fn claim(&mut self, slot: Slot, access: Access) -> Result<(), Denied> {
    let packet = match slot {
      Slot::Received(packet) => packet,
      Slot::Free | Slot::Queued(_) | Slot::Ready(_) => return Err(Denied),
    };
    (self.0 == Some(Request { packet, access }))
      .then_some(())
      .ok_or(Denied)?;
    self.0 = None;
    Ok(())
  }
}

fn queued(slot: Slot) -> Result<Packet, Denied> {
  match slot {
    Slot::Queued(packet) => Ok(packet),
    Slot::Free | Slot::Received(_) | Slot::Ready(_) => Err(Denied),
  }
}

#[doc = "A single consumer for reviewed reads. The channel survives service replacement so previously used transport identifiers stay retired."]
pub struct ReadQueue {
  channel: State,
  window: Window,
}

impl Default for ReadQueue {
  fn default() -> Self {
    Self {
      channel: State::EMPTY,
      window: Window::default(),
    }
  }
}

impl ReadQueue {
  pub fn allow_once(&mut self, id: super::RequestIdentifier) -> Result<(), Denied> {
    let packet = Packet {
      identifier: id,
      operation: None,
      value: OPEN_DOCUMENT,
    };
    let Ok(submission) = self.channel.storage_request(packet);
    let request = match submission {
      Submission::Document(request) => request,
      Submission::Message | Submission::Invalid => return Err(Denied),
    };
    let Ok(submitted) = self.channel.apply(Event::Submit(packet));
    (submitted == Some(Effect::Reserved))
      .then_some(())
      .ok_or(Denied)?;
    let Ok(()) = self.window.approve(request);
    Ok(())
  }

  pub fn revoke(&mut self, id: super::RequestIdentifier) -> Result<(), Denied> {
    let Ok(slot) = self.channel.slot();
    let packet = queued(slot)?;
    (packet.identifier == id).then_some(()).ok_or(Denied)?;
    self.window.revoke(slot)?;
    self.settle(Event::Cancel(id), id, super::Outcome::Cancelled)
  }

  pub fn restart(&mut self) -> Result<(), Denied> {
    let Ok(()) = self.window.clear();
    let Ok(slot) = self.channel.slot();

    match slot {
      Slot::Free => Ok(()),
      Slot::Queued(packet) => self.settle(
        Event::ServerExit,
        packet.identifier,
        super::Outcome::PeerExited,
      ),
      Slot::Received(_) | Slot::Ready(_) => Err(Denied),
    }
  }

  #[doc = "A failed provider call consumes the grant as well."]
  pub fn deliver<Provider, T, E>(
    &mut self,
    id: super::RequestIdentifier,
    provider: &mut Provider,
    read: impl FnOnce(&mut Provider) -> Result<T, E>,
  ) -> Result<Result<T, E>, Denied> {
    let packet = Packet {
      identifier: id,
      operation: None,
      value: OPEN_DOCUMENT,
    };
    let Ok(effect) = self.channel.apply(Event::Receive(packet));
    (effect == Some(Effect::Received))
      .then_some(())
      .ok_or(Denied)?;
    let Ok(slot) = self.channel.slot();
    self.window.claim(slot, Access::Read)?;
    let result = read(provider);
    let status = match &result {
      Ok(_) => 1,
      Err(_provider_error) => 0,
    };
    self.settle(
      Event::Reply {
        identifier: id,
        value: status,
      },
      id,
      super::Outcome::Reply(status),
    )?;
    Ok(result)
  }

  fn settle(
    &mut self,
    event: Event,
    id: super::RequestIdentifier,
    expected: super::Outcome,
  ) -> Result<(), Denied> {
    let Ok(effect) = self.channel.apply(event);
    let receipt = match effect {
      Some(Effect::Refunded { receipt, .. }) => receipt,
      None | Some(Effect::Reserved | Effect::Received | Effect::Claimed(_)) => {
        return Err(Denied);
      }
    };
    let Ok(claimed) = self.channel.apply(Event::Take(id));
    ((receipt.outcome, claimed) == (expected, Some(Effect::Claimed(receipt))))
      .then_some(())
      .ok_or(Denied)
  }
}
