//! A submission replaces the decoder's queued work immediately. The running
//! decoder can still answer, so only the newest ticket owns a client reply.

use super::{Decoded, DisplayEffect, Effect, LoadFault, Motion, PathBuf, Ticket};
use console_core_state_machine::{EffectCollector, MultiEffectMachine, Never};

pub enum Loads<Peer> {
  Idle(Ticket),
  Decoding { ticket: Ticket, peer: Peer },
}

pub enum Load<Peer> {
  Show(Peer, PathBuf, Motion),
  Finished(Decoded),
  Cancel,
}

#[doc = "Owner = the load slot owns the waiting peer and decode ticket"]
#[doc = "Lifetime = 1 turn per load event"]
#[doc = "Cost = 1 pending ticket per slot"]
#[doc = "Failure = reply with the load fault"]
#[doc = "Recovery = replace the old peer before starting another decode"]
#[doc = "Late events = match the ticket before installing decoded data"]
#[doc = "Authorize Initialize by session -> none"]
#[doc = "Authorize Cancel by session -> Cancel, Reply"]
#[doc = "Authorize Finished by decoder -> Display, Reply"]
#[doc = "Authorize Show by session -> Decode, Reply"]
#[doc = "Forbid Stop"]
impl<Peer> MultiEffectMachine for Loads<Peer> {
  type Input = ();
  type State = Self;
  type Request = Load<Peer>;
  type Effect = Effect<Peer>;

  fn initialize(
    (): &(),
    _: Option<Self>,
    _: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    Ok(Self::Idle(Ticket(0)))
  }

  fn handle(
    state: Self,
    request: Load<Peer>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    match (state, request) {
      (current, Load::Show(peer, path, motion)) => {
        let Ok(last) = current.displace(effects);
        let ticket = Ticket(last.0.wrapping_add(1));
        let Ok(()) = effects.offer(Effect::Decode(ticket, path, motion));

        Ok(Self::Decoding { ticket, peer })
      }
      (Self::Decoding { ticket, peer }, Load::Cancel) => {
        let Ok(()) = effects.offer_all([
          Effect::Cancel,
          Effect::Reply(peer, Err(LoadFault::Replaced)),
        ]);

        Ok(Self::Idle(ticket))
      }
      (Self::Decoding { ticket, peer }, Load::Finished(decoded)) => {
        Self::finished(ticket, peer, decoded, effects)
      }
      (idle @ Self::Idle(_), Load::Cancel | Load::Finished(_)) => Ok(idle),
    }
  }
}

impl<Peer> Loads<Peer> {
  fn displace(self, effects: &mut impl EffectCollector<Effect<Peer>>) -> Result<Ticket, Never> {
    match self {
      Self::Idle(last) => Ok(last),
      Self::Decoding { ticket, peer } => {
        let Ok(()) = effects.offer(Effect::Reply(peer, Err(LoadFault::Replaced)));
        Ok(ticket)
      }
    }
  }

  fn finished(
    ticket: Ticket,
    peer: Peer,
    decoded: Decoded,
    effects: &mut impl EffectCollector<Effect<Peer>>,
  ) -> Result<Self, Never> {
    match ticket.0.cmp(&decoded.ticket.0) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        return Ok(Self::Decoding { ticket, peer });
      }
      std::cmp::Ordering::Equal => {}
    }

    let Ok(()) = effects.offer(match decoded.result {
      Ok(prepared) => Effect::Display(DisplayEffect::Install(peer, prepared)),
      Err(fault) => Effect::Reply(peer, Err(fault)),
    });

    Ok(Self::Idle(ticket))
  }
}
