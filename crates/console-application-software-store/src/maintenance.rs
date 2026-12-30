//! Package changes and inventory reads run independently and settle through worker replies.

use console_core_operation_slots::{
  InsertError, OperationSlot, ReplyStatus, SerialOperation, SlotEntry,
};
use std::io;

use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service,
};

use crate::catalogue::{Package, Source};
use crate::packages::{Local, sources};

pub enum Change {
  Install(Package),
  Remove(Local),
}

#[derive(Clone, Copy)]
pub enum Operation {
  Install,
  Remove,
}

pub struct Pending {
  pub package: Package,
  pub operation: Operation,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReadTicket {
  generation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ChangeTicket {
  generation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InventoryRead {
  Pending,
  Idle,
}

pub enum PackageChange {
  Pending,
  Idle,
}

pub struct State {
  reading: SerialOperation,
  changing: OperationSlot<Pending>,
}

impl Default for State {
  fn default() -> Self {
    let Ok(changing) = OperationSlot::vacant((), 0);

    Self {
      reading: SerialOperation::default(),
      changing,
    }
  }
}

impl State {
  pub fn pending(&self) -> Result<Option<&Pending>, Never> {
    let Ok(entry) = self.changing.entry();

    Ok(match entry {
      SlotEntry::Occupied(pending) => Some(pending),
      SlotEntry::Vacant(()) => None,
    })
  }

  pub fn reading(&self) -> Result<InventoryRead, Never> {
    let Ok(pending) = self.reading.pending();

    Ok(pending.map_or(InventoryRead::Idle, |_| InventoryRead::Pending))
  }

  pub fn package_change(&self) -> Result<PackageChange, Never> {
    let Ok(entry) = self.changing.entry();

    Ok(match entry {
      SlotEntry::Occupied(_) => PackageChange::Pending,
      SlotEntry::Vacant(()) => PackageChange::Idle,
    })
  }

  fn refresh(&mut self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    match self.reading.begin() {
      Ok(generation) => effects.offer(Effect::Read(ReadTicket { generation })),
      Err(InsertError::Occupied) => Ok(()),
      Err(InsertError::Exhausted) => effects.offer(Effect::PresentInventory(Err(
        io::Error::other("Inventory read tickets are exhausted"),
      ))),
    }
  }

  fn read_finished(
    &mut self,
    ticket: ReadTicket,
    result: io::Result<sources::Inventory>,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    let Ok(completed) = self.reading.complete(ticket.generation);

    match completed {
      Some(ReplyStatus::Current) => effects.offer(Effect::PresentInventory(result)),
      Some(ReplyStatus::Stale) => self.refresh(effects),
      None => Ok(()),
    }
  }

  fn apply(
    &mut self,
    change: Change,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    let inserted = self.changing.insert_with(|_generation| {
      let Ok(pending) = change.pending();

      pending
    });

    match inserted {
      Ok(generation) => effects.offer(Effect::Change(ChangeTicket { generation }, change)),
      Err(InsertError::Occupied) => Ok(()),
      Err(InsertError::Exhausted) => {
        let Ok(pending) = change.pending();
        let fault = Failure::Start(io::Error::other("Package change tickets are exhausted"));

        effects.offer(Effect::PresentChange(pending, Err(fault)))
      }
    }
  }

  fn change_finished(
    &mut self,
    ticket: ChangeTicket,
    result: Result<(), Failure>,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    let Ok(completed) = self.changing.remove(ticket.generation, ());
    let pending = match completed {
      Some(active) => active,
      None => return Ok(()),
    };
    let Ok(()) = effects.offer(Effect::PresentChange(pending, result));
    let Ok(()) = self.reading.supersede();
    self.refresh(effects)
  }
}

impl Change {
  fn pending(&self) -> Result<Pending, Never> {
    let (package, operation) = match self {
      Self::Install(package) => (package, Operation::Install),
      Self::Remove(local) => (&local.package, Operation::Remove),
    };

    Ok(Pending {
      package: package.clone(),
      operation,
    })
  }

  pub fn source(&self) -> Result<&Source, Never> {
    Ok(match self {
      Self::Install(package) => &package.source,
      Self::Remove(local) => &local.package.source,
    })
  }
}

pub enum Failure {
  Start(io::Error),
  Command(io::Error),
}

pub enum Request {
  Refresh,
  ReadFinished(ReadTicket, io::Result<sources::Inventory>),
  Apply(Change),
  ChangeFinished(ChangeTicket, Result<(), Failure>),
}

pub enum Effect {
  Read(ReadTicket),
  Change(ChangeTicket, Change),
  PresentInventory(io::Result<sources::Inventory>),
  PresentChange(Pending, Result<(), Failure>),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Read(_) | Self::Change(_, _) => &[Service::Process],
      Self::PresentInventory(_) | Self::PresentChange(_, _) => &[Service::Display],
    })
  }
}

pub struct Maintenance;

#[doc = "Owner = Store package coordinator"]
#[doc = "Lifetime = 1 store session"]
#[doc = "Cost = 1 inventory read and one package change in flight at most"]
#[doc = "Failure = Ticket exhaustion and worker failures are presented to the store."]
#[doc = "Recovery = A completed change requests fresh inventory or supersedes the pending read."]
#[doc = "Late events = Unknown tickets are ignored. Superseded reads trigger a replacement."]
#[doc = "Authorize Initialize by store -> none"]
#[doc = "Authorize Refresh by inventory controls -> Read, PresentInventory"]
#[doc = "Authorize Apply by package controls -> Change, PresentChange"]
#[doc = "Authorize ReadFinished by inventory worker -> Read, PresentInventory"]
#[doc = "Authorize ChangeFinished by package worker -> PresentChange, Read, PresentInventory"]
impl MultiEffectMachine for Maintenance {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<State>,
    _effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    Ok(State::default())
  }

  fn handle(
    mut state: State,
    request: Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    let Ok(()) = match request {
      Request::Refresh => state.refresh(effects),
      Request::ReadFinished(ticket, result) => state.read_finished(ticket, result, effects),
      Request::Apply(change) => state.apply(change, effects),
      Request::ChangeFinished(ticket, result) => state.change_finished(ticket, result, effects),
    };
    Ok(state)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_change_can_start_during_a_read_and_discards_the_older_inventory() -> io::Result<()> {
    let Ok(started) = Maintenance::transition(State::default(), Request::Refresh);
    let old = match started.effects.as_slice() {
      [Effect::Read(ticket)] => *ticket,
      _ => return Err(io::Error::other("No initial inventory read")),
    };
    let completed = install_while_reading(started.state)?;
    check_inventory_replies(completed, old)
  }

  fn install_while_reading(state: State) -> io::Result<State> {
    let Ok(featured) = crate::catalogue::featured();
    let package = featured
      .into_iter()
      .next()
      .ok_or_else(|| io::Error::other("No featured package"))?;
    let Ok(changing) =
      Maintenance::transition(state, Request::Apply(Change::Install(package.clone())));
    let ticket = match changing.effects.as_slice() {
      [Effect::Change(ticket, Change::Install(_))] => *ticket,
      _ => {
        return Err(io::Error::other(
          "Install did not start during the inventory read",
        ));
      }
    };
    let Ok(duplicate) =
      Maintenance::transition(changing.state, Request::Apply(Change::Install(package)));
    assert!(duplicate.effects.is_empty());

    let Ok(completed) =
      Maintenance::transition(duplicate.state, Request::ChangeFinished(ticket, Ok(())));
    assert!(matches!(
      completed.effects.as_slice(),
      [Effect::PresentChange(_, Ok(()))]
    ));
    Ok(completed.state)
  }

  fn check_inventory_replies(state: State, old: ReadTicket) -> io::Result<()> {
    let Ok(refresh) = Maintenance::transition(
      state,
      Request::ReadFinished(old, Err(io::Error::other("Outdated inventory"))),
    );
    let current = match refresh.effects.as_slice() {
      [Effect::Read(replacement)] => *replacement,
      _ => return Err(io::Error::other("A fresh inventory read was not started")),
    };
    assert!(old != current);
    let Ok(stale) = Maintenance::transition(
      refresh.state,
      Request::ReadFinished(old, Err(io::Error::other("Duplicate inventory reply"))),
    );
    assert!(stale.effects.is_empty());
    let Ok(updated) = Maintenance::transition(
      stale.state,
      Request::ReadFinished(
        current,
        Err(io::Error::new(
          io::ErrorKind::PermissionDenied,
          "Current inventory response",
        )),
      ),
    );
    let fault = match updated.effects.as_slice() {
      [Effect::PresentInventory(Err(fault))] => fault,
      _ => {
        return Err(io::Error::other(
          "The current inventory failure was not delivered",
        ));
      }
    };
    assert_eq!(fault.kind(), io::ErrorKind::PermissionDenied);
    let Ok(pending) = updated.state.pending();
    assert!(pending.is_none());
    Ok(())
  }
}
