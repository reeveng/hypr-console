//! The trusted session tags a notification with its authenticated context.
//! An action is a local lookup key, never a command, path or document grant.
//! The notification owner withdraws the ticket on dismissal or expiry.

use super::{
  BTreeMap, Context, Digest, DocumentAccess, Fault, Generation, Lifetime, Never, Phase, Program,
  ProgramStorage, Session, Started,
};
use console_core_state_machine::{identity::Tagged, portable::Effect};
use console_program_contract::services::{Notifications, notify};
use core::num::NonZeroU64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
  slot: (u128, u64),
  revision: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Activation {
  Running {
    context: Context,
    action: NonZeroU64,
  },
  Started {
    launch: Started,
    action: NonZeroU64,
  },
}

#[doc = "Only the trusted output receives the ticket. The private action stays in the session."]
pub type Notice<T> = Tagged<Ticket, T>;

#[derive(Debug, Eq, PartialEq)]
pub enum PostError<E> {
  Session(Fault),
  Output(E),
}

struct Pending {
  revision: u64,
  generation: Generation,
  storage: ProgramStorage,
  context: Context,
  action: NonZeroU64,
}

#[derive(Default)]
pub(super) struct Notices {
  pending: BTreeMap<(u128, u64), Pending>,
  revision: u64,
}

impl Notices {
  #[doc = "Discard old actions on a boot change but never recycle the revision counter."]
  pub(super) fn retire(&mut self) -> Result<(), Never> {
    self.pending.clear();
    Ok(())
  }
}

impl<D: Digest + Clone, Role: DocumentAccess> Session<D, Role> {
  #[doc = "Reusing a program-local slot supersedes its earlier ticket."]
  pub fn arm_notification(
    &mut self,
    context: Context,
    slot: u64,
    action: NonZeroU64,
  ) -> Result<Ticket, Fault> {
    let (ticket, pending) = self.prepare_notification(context, slot, action)?;
    let _previous = self.notices.pending.insert(ticket.slot, pending);
    Ok(ticket)
  }

  #[doc = "Replace the previous ticket only after the output accepts the notice."]
  #[doc = "A failed attempt spends its revision so a late click cannot select a retry."]
  #[must_use]
  pub fn post_notification<T, P: Notifications<Notice<T>>>(
    &mut self,
    context: Context,
    slot: u64,
    action: NonZeroU64,
    content: T,
  ) -> impl Effect<Ticket, PostError<P::Error>, P> {
    move |output: &mut P| {
      let (ticket, pending) = self
        .prepare_notification(context, slot, action)
        .map_err(PostError::Session)?;
      let notice = Tagged {
        id: ticket,
        value: content,
      };
      notify(&notice).run(output).map_err(PostError::Output)?;
      let _previous = self.notices.pending.insert(ticket.slot, pending);
      Ok(ticket)
    }
  }

  fn prepare_notification(
    &mut self,
    context: Context,
    slot: u64,
    action: NonZeroU64,
  ) -> Result<(Ticket, Pending), Fault> {
    let source = self.live(context)?;
    let key = (source.program.0, slot);
    let generation = self.booted()?;

    match source.storage {
      ProgramStorage::Ephemeral | ProgramStorage::PrivateSettings(_)
        if source.generation == generation => {}
      _ => return Err(Fault::Denied),
    }

    match (self.notices.pending.len(), self.notices.pending.get(&key)) {
      (0..=255, _) | (_, Some(_)) => {}
      _ => return Err(Fault::Exhausted),
    }

    let revision = self
      .notices
      .revision
      .checked_add(1)
      .ok_or(Fault::Exhausted)?;
    let pending = Pending {
      revision,
      generation,
      storage: source.storage,
      context,
      action,
    };
    self.notices.revision = revision;
    Ok((
      Ticket {
        slot: key,
        revision,
      },
      pending,
    ))
  }

  fn take_notification(&mut self, ticket: Ticket) -> Result<Pending, Fault> {
    use alloc::collections::btree_map::Entry;

    match self.notices.pending.entry(ticket.slot) {
      Entry::Occupied(entry) if entry.get().revision == ticket.revision => Ok(entry.remove()),
      Entry::Occupied(_) | Entry::Vacant(_) => Err(Fault::Denied),
    }
  }

  pub fn withdraw_notification(&mut self, ticket: Ticket) -> Result<(), Fault> {
    self.take_notification(ticket).map(|_| ())
  }

  #[doc = "Consume before dispatch. Deliver only to the returned context."]
  #[doc = "A failed launch cannot be replayed by a late click."]
  pub fn activate_notification(&mut self, ticket: Ticket) -> Result<Activation, Fault> {
    let pending = self.take_notification(ticket)?;
    let current = self.booted()?;

    match current {
      generation if generation == pending.generation => {}
      Generation(_) => return Err(Fault::Denied),
    }

    let action = pending.action;
    let program = Program(ticket.slot.0);
    let matches = |running: &super::Running| {
      running.generation == current
        && running.program == program
        && running.storage == pending.storage
        && matches!(running.phase, Phase::Running(_))
    };

    match self.running.get(&pending.context.0) {
      Some(source) if matches(source) => {
        return Ok(Activation::Running {
          context: pending.context,
          action,
        });
      }
      _ => {}
    }

    let launch = match pending.storage {
      ProgramStorage::Ephemeral => self.launch_ephemeral(program, Lifetime::Bound)?,
      ProgramStorage::PrivateSettings(_) => {
        match self.running.iter().find(|(_, running)| matches(running)) {
          Some((id, _)) => {
            return Ok(Activation::Running {
              context: Context(*id),
              action,
            });
          }
          None => self.launch(program, Lifetime::Bound)?,
        }
      }
      ProgramStorage::ServiceRecord(_) => return Err(Fault::Denied),
    };
    Ok(Activation::Started { launch, action })
  }
}
