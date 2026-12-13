//! Package changes and inventory reads run independently and settle through worker replies.

use console_core_operation_slots::{InsertError, OperationSlot, SlotEntry};
use std::io;

use console_core_state_machine::{EffectDependencies, Machine, Never, Queue, Service};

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
pub struct ReadTicket(u64);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ChangeTicket(u64);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InventoryRead {
  Pending,
  Idle,
}

pub enum PackageChange {
  Pending,
  Idle,
}

#[derive(Clone, Copy)]
enum ReadStatus {
  Current,
  Superseded,
}

pub struct State {
  reading: OperationSlot<ReadStatus>,
  changing: OperationSlot<Pending>,
}

impl Default for State {
  fn default() -> Self {
    let Ok(reading) = OperationSlot::vacant((), 0);
    let Ok(changing) = OperationSlot::vacant((), 0);

    Self { reading, changing }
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
    let Ok(entry) = self.reading.entry();

    Ok(match entry {
      SlotEntry::Vacant(()) => InventoryRead::Idle,
      SlotEntry::Occupied(_) => InventoryRead::Pending,
    })
  }

  pub fn package_change(&self) -> Result<PackageChange, Never> {
    let Ok(entry) = self.changing.entry();

    Ok(match entry {
      SlotEntry::Occupied(_) => PackageChange::Pending,
      SlotEntry::Vacant(()) => PackageChange::Idle,
    })
  }

  fn refresh(&mut self, effects: &mut Queue<Effect>) -> Result<(), Never> {
    match self.reading.insert_with(|_generation| ReadStatus::Current) {
      Ok(generation) => effects.offer(Effect::Read(ReadTicket(generation))),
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
    effects: &mut Queue<Effect>,
  ) -> Result<(), Never> {
    let Ok(completed) = self.reading.remove(ticket.0, ());

    match completed {
      Some(ReadStatus::Current) => effects.offer(Effect::PresentInventory(result)),
      Some(ReadStatus::Superseded) => self.refresh(effects),
      None => Ok(()),
    }
  }

  fn apply(&mut self, change: Change, effects: &mut Queue<Effect>) -> Result<(), Never> {
    let inserted = self.changing.insert_with(|_generation| {
      let Ok(pending) = change.pending();

      pending
    });

    match inserted {
      Ok(generation) => effects.offer(Effect::Change(ChangeTicket(generation), change)),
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
    effects: &mut Queue<Effect>,
  ) -> Result<(), Never> {
    let Ok(completed) = self.changing.remove(ticket.0, ());
    let pending = match completed {
      Some(active) => active,
      None => return Ok(()),
    };
    let Ok(()) = effects.offer(Effect::PresentChange(pending, result));
    let Ok(reading) = self.reading.occupied_mut();

    match reading {
      Some(status) => {
        *status = ReadStatus::Superseded;
        Ok(())
      }
      None => self.refresh(effects),
    }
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

impl Machine for Maintenance {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<State>,
    _effects: &mut Queue<Effect>,
  ) -> Result<State, Never> {
    Ok(State::default())
  }

  fn handle(
    mut state: State,
    request: Request,
    effects: &mut Queue<Effect>,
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
    let Ok(featured) = crate::catalogue::featured();
    let package = featured
      .into_iter()
      .next()
      .ok_or_else(|| io::Error::other("No featured package"))?;
    let Ok(changing) = Maintenance::transition(
      started.state,
      Request::Apply(Change::Install(package.clone())),
    );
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
    let Ok(refresh) = Maintenance::transition(
      completed.state,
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
    assert!(
      updated
        .state
        .pending()
        .is_ok_and(|pending| pending.is_none())
    );
    Ok(())
  }
}
