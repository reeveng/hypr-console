//! Package changes and inventory reads run independently and settle through worker replies.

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
pub struct Ticket(u64);

#[derive(Default)]
enum Reading {
  #[default]
  Idle,
  Pending {
    ticket: Ticket,
    status: ReadStatus,
  },
}

#[derive(Clone, Copy)]
enum ReadStatus {
  Current,
  Superseded,
}

#[derive(Default)]
pub struct State {
  serial: u64,
  reading: Reading,
  changing: Option<(Ticket, Pending)>,
}

impl State {
  pub fn pending(&self) -> Result<Option<&Pending>, Never> {
    Ok(self.changing.as_ref().map(|(_, pending)| pending))
  }

  pub fn reading(&self) -> Result<Option<()>, Never> {
    Ok(match self.reading {
      Reading::Idle => None,
      Reading::Pending { .. } => Some(()),
    })
  }

  fn ticket(&mut self) -> Result<Ticket, Never> {
    self.serial = self.serial.wrapping_add(1);
    Ok(Ticket(self.serial))
  }

  fn refresh(&mut self, effects: &mut Queue<Effect>) -> Result<(), Never> {
    match self.reading {
      Reading::Idle => {
        let Ok(ticket) = self.ticket();
        self.reading = Reading::Pending {
          ticket,
          status: ReadStatus::Current,
        };
        effects.offer(Effect::Read(ticket))
      }
      Reading::Pending { .. } => Ok(()),
    }
  }

  fn read_finished(
    &mut self,
    ticket: Ticket,
    result: io::Result<sources::Inventory>,
    effects: &mut Queue<Effect>,
  ) -> Result<(), Never> {
    let (current, status) = match self.reading {
      Reading::Pending {
        ticket: current,
        status,
      } => (current, status),
      Reading::Idle => return Ok(()),
    };

    match (ticket == current).then_some(()) {
      Some(()) => self.reading = Reading::Idle,
      None => return Ok(()),
    }

    match status {
      ReadStatus::Current => effects.offer(Effect::PresentInventory(result)),
      ReadStatus::Superseded => self.refresh(effects),
    }
  }

  fn apply(&mut self, change: Change, effects: &mut Queue<Effect>) -> Result<(), Never> {
    match self.changing {
      Some(_) => return Ok(()),
      None => {}
    }

    let Ok(ticket) = self.ticket();
    let (package, operation) = match &change {
      Change::Install(package) => (package, Operation::Install),
      Change::Remove(local) => (&local.package, Operation::Remove),
    };
    self.changing = Some((
      ticket,
      Pending {
        package: package.clone(),
        operation,
      },
    ));
    effects.offer(Effect::Change(ticket, change))
  }

  fn change_finished(
    &mut self,
    ticket: Ticket,
    result: Result<(), Failure>,
    effects: &mut Queue<Effect>,
  ) -> Result<(), Never> {
    let (current, pending) = match self.changing.take() {
      Some(active) => active,
      None => return Ok(()),
    };

    match (ticket == current).then_some(()) {
      Some(()) => {}
      None => {
        self.changing = Some((current, pending));
        return Ok(());
      }
    }

    let Ok(()) = effects.offer(Effect::PresentChange(pending, result));

    match self.reading {
      Reading::Pending {
        ticket: current_read,
        ..
      } => {
        self.reading = Reading::Pending {
          ticket: current_read,
          status: ReadStatus::Superseded,
        };
        Ok(())
      }
      Reading::Idle => self.refresh(effects),
    }
  }
}

impl Change {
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
  ReadFinished(Ticket, io::Result<sources::Inventory>),
  Apply(Change),
  ChangeFinished(Ticket, Result<(), Failure>),
}

pub enum Effect {
  Read(Ticket),
  Change(Ticket, Change),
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
