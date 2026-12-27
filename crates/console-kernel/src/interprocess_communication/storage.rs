//! One storage channel serves one document. Only a fresh request can trigger
//! review. Each authorization is for one exact packet on that channel and
//! can be consumed only after the service has received it.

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
  /// Preview the same transition as submit without consuming a credit.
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
  /// Only the trusted supervisor installs an approval, never a syscall.
  pub fn approve(&mut self, request: Request) -> Result<(), Never> {
    self.0 = Some(request);
    Ok(())
  }

  pub fn clear(&mut self) -> Result<(), Never> {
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
