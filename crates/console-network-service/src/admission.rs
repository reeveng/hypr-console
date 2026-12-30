//! Admission policy for a native network service before an application accepts
//! a connection. A permit reserves the configured memory for its current phase.
//! A full accept queue keeps the half-open charge until the caller retries or
//! releases it, up to the original deadline. Accept passes the charge to the socket owner. Release withdraws
//! a pending connection and tells the caller how much buffer space to free.

use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_operation_slots::{InsertError, OperationSlot, SlotEntry};
use console_core_state_machine::SingleEffectMachine;

use console_core_computer_concepts::ByteCount;

mod connection;
use connection::{Connection, Request, ReturnCharge};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listener(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick(pub u64);

impl Tick {
  fn deadline(self, lifetime: u64) -> Result<Self, Rejection> {
    match (lifetime, self.0.checked_add(lifetime)) {
      (0, _) | (_, None) => Err(Rejection::InvalidLifetime),
      (1.., Some(end)) => Ok(Self(end)),
    }
  }
}

#[doc = "The supervisor assigns a fresh identity to each admission table,"]
#[doc = "including after service replacement."]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Epoch(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permit {
  epoch: Epoch,
  deadline: Tick,
  slot: u64,
  generation: u64,
}

#[derive(Clone, Copy)]
pub struct Limit {
  pub global: u64,
  pub per_listener: u64,
  pub bytes_per_connection: ByteCount,
}

pub struct Limits {
  pub lifetime_ticks: u64,
  pub half_open: Limit,
  pub waiting_to_accept: Limit,
  pub memory: ByteCount,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
  GlobalLimit,
  ListenerLimit,
  Memory,
  Slots,
  StalePermit,
  WrongPhase,
  InvalidLifetime,
  Expired(Refund),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
  HalfOpen,
  WaitingToAccept,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pending {
  listener: Listener,
  phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refund {
  pub listener: Listener,
  pub permit: Permit,
  pub bytes: ByteCount,
}

struct Reservation {
  permit: Permit,
  connection: Pending,
}

pub struct Admission<const SLOTS: usize> {
  epoch: Epoch,
  limits: Limits,
  pending: [OperationSlot<Reservation>; SLOTS],
  reserved: ByteCount,
}

impl<const SLOTS: usize> Admission<SLOTS> {
  pub fn new(epoch: Epoch, limits: Limits) -> Result<Self, Never> {
    let pending = [const {
      let Ok(slot) = OperationSlot::vacant((), 0);
      slot
    }; SLOTS];

    Ok(Self {
      epoch,
      limits,
      pending,
      reserved: ByteCount(0),
    })
  }

  pub fn reserved(&self) -> Result<ByteCount, Never> {
    Ok(self.reserved)
  }

  pub fn begin(&mut self, listener: Listener, now: Tick) -> Result<Permit, Rejection> {
    let Ok(start) = Connection::initialize(&listener, None);
    let request = match start.state {
      SlotEntry::Occupied(request) => request,
      SlotEntry::Vacant(()) => return Err(Rejection::Slots),
    };
    let deadline = now.deadline(self.limits.lifetime_ticks)?;
    self.reserve(request, deadline)
  }

  fn reserve(&mut self, request: Pending, deadline: Tick) -> Result<Permit, Rejection> {
    let reserved = self.admit(request, ByteCount(0))?;

    for (position, entry) in self.pending.iter_mut().enumerate() {
      let Ok(slot) = fixed_index(position);
      let permit = |generation| Permit {
        epoch: self.epoch,
        deadline,
        slot,
        generation,
      };

      match entry.insert_with(|generation| Reservation {
        permit: permit(generation),
        connection: request,
      }) {
        Ok(generation) => {
          self.reserved = reserved;
          return Ok(permit(generation));
        }
        Err(InsertError::Occupied | InsertError::Exhausted) => continue,
      }
    }

    Err(Rejection::Slots)
  }

  pub fn handshake_complete(&mut self, permit: Permit, now: Tick) -> Result<(), Rejection> {
    self.require_live(permit, now)?;
    self.advance(permit, Request::HandshakeComplete).map(|_| ())
  }

  pub fn accept(&mut self, permit: Permit, now: Tick) -> Result<ByteCount, Rejection> {
    self.require_live(permit, now)?;
    self.advance(permit, Request::Accept)
  }

  pub fn release(&mut self, permit: Permit) -> Result<ByteCount, Rejection> {
    self.advance(permit, Request::Release)
  }

  fn require_live(&mut self, permit: Permit, now: Tick) -> Result<(), Rejection> {
    match now.0.cmp(&permit.deadline.0) {
      core::cmp::Ordering::Less => Ok(()),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        let refund = self.refund(permit)?;
        Err(Rejection::Expired(refund))
      }
    }
  }

  #[doc = "The service timer drains due reservations, even if a listener lost its"]
  #[doc = "permit. Each call scans at most SLOTS entries and returns one charge."]
  pub fn expire_next(&mut self, now: Tick) -> Result<Option<Refund>, Rejection> {
    let expired = self.pending.iter().find_map(|slot| {
      let Ok(entry) = slot.entry();

      match entry {
        SlotEntry::Occupied(active) => {
          (now.0 >= active.permit.deadline.0).then_some(active.permit)
        }
        SlotEntry::Vacant(_) => None,
      }
    });

    match expired {
      Some(permit) => self.refund(permit).map(Some),
      None => Ok(None),
    }
  }

  fn refund(&mut self, permit: Permit) -> Result<Refund, Rejection> {
    let pending = self.lookup(permit)?;
    let bytes = self.release(permit)?;
    Ok(Refund {
      permit,
      listener: pending.listener,
      bytes,
    })
  }

  fn advance(&mut self, permit: Permit, request: Request) -> Result<ByteCount, Rejection> {
    let current = self.lookup(permit)?;
    let Ok(turn) = Connection::handle(SlotEntry::Occupied(current), request);
    let ReturnCharge(phase) = turn.effect.ok_or(Rejection::WrongPhase)?;
    let Ok(limit) = self.limits.for_phase(phase);
    let charge = limit.bytes_per_connection;

    let committed = match turn.state {
      SlotEntry::Occupied(next) => self.exchange(permit, next, charge),
      SlotEntry::Vacant(()) => self.retire(permit, charge),
    };
    committed.map(|()| charge)
  }

  fn exchange(
    &mut self,
    permit: Permit,
    next: Pending,
    refund: ByteCount,
  ) -> Result<(), Rejection> {
    let reserved = self.admit(next, refund)?;
    let slot = self.entry(&permit)?;
    let Ok(entry) = slot.occupied_mut();
    let pending = entry.ok_or(Rejection::StalePermit)?;
    pending.connection = next;
    self.reserved = reserved;
    Ok(())
  }

  fn retire(&mut self, permit: Permit, charge: ByteCount) -> Result<(), Rejection> {
    let remaining = self.after_refund(charge)?;
    let slot = self.entry(&permit)?;
    let Ok(removed) = slot.remove(permit.generation, ());
    removed.ok_or(Rejection::StalePermit)?;
    self.reserved = ByteCount(remaining);
    Ok(())
  }

  fn after_refund(&self, charge: ByteCount) -> Result<u64, Rejection> {
    self
      .reserved
      .0
      .checked_sub(charge.0)
      .ok_or(Rejection::Memory)
  }

  fn lookup(&self, permit: Permit) -> Result<Pending, Rejection> {
    let Ok(position) = index(permit.slot);
    let slot = self.pending.get(position).ok_or(Rejection::StalePermit)?;
    let Ok(occupant) = slot.get(permit.generation);

    let active = occupant.ok_or(Rejection::StalePermit)?;
    let Ok(identity) = Identity::<Permit>::SCHEMA.equivalent(&active.permit, &permit);

    match identity {
      Equivalence::Equal => Ok(active.connection),
      Equivalence::Different => Err(Rejection::StalePermit),
    }
  }

  fn entry(&mut self, permit: &Permit) -> Result<&mut OperationSlot<Reservation>, Rejection> {
    let Ok(position) = index(permit.slot);
    self.pending.get_mut(position).ok_or(Rejection::StalePermit)
  }

  fn admit(&self, request: Pending, refund: ByteCount) -> Result<ByteCount, Rejection> {
    let mut total = 0_u64;
    let mut listener = 0_u64;

    for slot in &self.pending {
      let Ok(entry) = slot.entry();

      let candidate = match entry {
        SlotEntry::Occupied(active) => &active.connection,
        SlotEntry::Vacant(_) => continue,
      };

      let Ok(phase) = Identity::<Phase>::SCHEMA.equivalent(&candidate.phase, &request.phase);

      match phase {
        Equivalence::Different => continue,
        Equivalence::Equal => {}
      }

      let next_total = total.checked_add(1).ok_or(Rejection::GlobalLimit)?;
      total = next_total;
      let Ok(local) =
        Identity::<Listener>::SCHEMA.equivalent(&candidate.listener, &request.listener);

      match local {
        Equivalence::Different => {}
        Equivalence::Equal => {
          let next_listener = listener.checked_add(1).ok_or(Rejection::ListenerLimit)?;
          listener = next_listener;
        }
      }
    }

    self.check_limit(request, refund, (total, listener))
  }

  fn check_limit(
    &self,
    request: Pending,
    refund: ByteCount,
    (total, listener): (u64, u64),
  ) -> Result<ByteCount, Rejection> {
    let Ok(limit) = self.limits.for_phase(request.phase);
    let bytes = self.after_refund(refund)?;
    self.reserve_bytes((total, listener), limit, bytes)
  }

  fn reserve_bytes(
    &self,
    (total, listener): (u64, u64),
    limit: Limit,
    bytes: u64,
  ) -> Result<ByteCount, Rejection> {
    let proposed = bytes
      .checked_add(limit.bytes_per_connection.0)
      .ok_or(Rejection::Memory)?;

    match (
      listener < limit.per_listener,
      total < limit.global,
      proposed <= self.limits.memory.0,
    ) {
      (false, _, _) => Err(Rejection::ListenerLimit),
      (true, false, _) => Err(Rejection::GlobalLimit),
      (true, true, false) => Err(Rejection::Memory),
      (true, true, true) => Ok(ByteCount(proposed)),
    }
  }
}

impl Limits {
  fn for_phase(&self, phase: Phase) -> Result<Limit, Never> {
    Ok(match phase {
      Phase::HalfOpen => self.half_open,
      Phase::WaitingToAccept => self.waiting_to_accept,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn admission<const SLOTS: usize>(budget: u64) -> Result<Admission<SLOTS>, Never> {
    Admission::new(
      Epoch(1),
      Limits {
        lifetime_ticks: 10,
        half_open: Limit {
          global: 2,
          per_listener: 1,
          bytes_per_connection: ByteCount(4),
        },
        waiting_to_accept: Limit {
          global: 2,
          per_listener: 1,
          bytes_per_connection: ByteCount(8),
        },
        memory: ByteCount(budget),
      },
    )
  }

  #[test]
  fn a_slow_listener_cannot_fill_the_global_backlog() -> Result<(), Rejection> {
    let Ok(mut admission) = admission::<4>(20);
    let first = Listener(1);
    let second = Listener(2);
    let third = Listener(3);
    let waiting = admission.begin(first, Tick(0))?;
    assert_eq!(
      admission.begin(first, Tick(0)),
      Err(Rejection::ListenerLimit)
    );
    let other = admission.begin(second, Tick(0))?;
    assert_eq!(admission.begin(third, Tick(0)), Err(Rejection::GlobalLimit));
    admission.handshake_complete(waiting, Tick(0))?;
    admission.handshake_complete(other, Tick(0))?;
    let repeat = admission.begin(first, Tick(0))?;
    assert_eq!(
      admission.handshake_complete(repeat, Tick(0)),
      Err(Rejection::ListenerLimit)
    );
    assert_eq!(
      admission.accept(repeat, Tick(0)),
      Err(Rejection::WrongPhase)
    );
    assert_eq!(admission.reserved(), Ok(ByteCount(20)));
    assert_eq!(admission.accept(other, Tick(0)), Ok(ByteCount(8)));
    check_listener_progress(admission, third, waiting, repeat)
  }

  fn check_listener_progress(
    mut admission: Admission<4>,
    third: Listener,
    waiting: Permit,
    repeat: Permit,
  ) -> Result<(), Rejection> {
    let third_pending = admission.begin(third, Tick(0))?;
    admission.handshake_complete(third_pending, Tick(0))?;
    assert_eq!(admission.accept(waiting, Tick(0)), Ok(ByteCount(8)));
    admission.handshake_complete(repeat, Tick(0))?;
    assert_eq!(admission.release(repeat), Ok(ByteCount(8)));
    assert_eq!(admission.accept(third_pending, Tick(0)), Ok(ByteCount(8)));
    assert_eq!(admission.reserved(), Ok(ByteCount(0)));
    Ok(())
  }

  #[test]
  fn a_failed_refund_commits_neither_the_phase_nor_the_release() -> Result<(), Rejection> {
    let Ok(mut admission) = admission::<1>(8);
    let permit = admission.begin(Listener(1), Tick(0))?;
    admission.reserved = ByteCount(3);
    assert_eq!(
      admission.handshake_complete(permit, Tick(0)),
      Err(Rejection::Memory)
    );
    assert_eq!(admission.release(permit), Err(Rejection::Memory));
    assert_eq!(admission.reserved(), Ok(ByteCount(3)));
    admission.reserved = ByteCount(4);
    assert_eq!(admission.release(permit), Ok(ByteCount(4)));
    assert_eq!(admission.release(permit), Err(Rejection::StalePermit));
    assert_eq!(admission.reserved(), Ok(ByteCount(0)));
    Ok(())
  }

  #[test]
  fn memory_refusal_and_stale_permits_leave_the_accounting_unchanged() -> Result<(), Rejection> {
    let Ok(mut admission) = admission::<2>(8);
    let first = admission.begin(Listener(1), Tick(0))?;
    let second = admission.begin(Listener(2), Tick(0))?;
    assert_eq!(
      admission.handshake_complete(second, Tick(0)),
      Err(Rejection::Memory)
    );
    assert_eq!(admission.reserved(), Ok(ByteCount(8)));
    assert_eq!(admission.release(first), Ok(ByteCount(4)));
    let current = admission.begin(Listener(1), Tick(0))?;
    assert_eq!(admission.release(first), Err(Rejection::StalePermit));
    assert_eq!(admission.release(current), Ok(ByteCount(4)));
    admission.handshake_complete(second, Tick(0))?;
    assert_eq!(admission.accept(second, Tick(0)), Ok(ByteCount(8)));
    assert_eq!(admission.reserved(), Ok(ByteCount(0)));
    Ok(())
  }

  #[test]
  fn a_full_accept_queue_keeps_handshakes_charged_until_they_are_released()
  -> Result<(), Rejection> {
    let Ok(mut admission) = admission::<3>(32);
    let first = admission.begin(Listener(1), Tick(0))?;
    let second = admission.begin(Listener(2), Tick(0))?;
    admission.handshake_complete(first, Tick(0))?;
    admission.handshake_complete(second, Tick(0))?;
    let third = admission.begin(Listener(3), Tick(0))?;
    assert_eq!(
      admission.handshake_complete(third, Tick(0)),
      Err(Rejection::GlobalLimit)
    );
    assert_eq!(admission.begin(Listener(4), Tick(0)), Err(Rejection::Slots));
    assert_eq!(admission.reserved(), Ok(ByteCount(20)));
    assert_eq!(admission.release(third), Ok(ByteCount(4)));
    assert_eq!(admission.accept(first, Tick(0)), Ok(ByteCount(8)));
    assert_eq!(admission.accept(second, Tick(0)), Ok(ByteCount(8)));
    assert_eq!(admission.reserved(), Ok(ByteCount(0)));
    Ok(())
  }

  #[test]
  fn expiry_returns_the_current_charge_even_if_the_listener_disappeared() -> Result<(), Rejection>
  {
    let Ok(mut table) = admission::<2>(16);
    let half = table.begin(Listener(1), Tick(2))?;
    let ready = table.begin(Listener(2), Tick(2))?;
    table.handshake_complete(ready, Tick(11))?;
    assert_eq!(table.expire_next(Tick(11)), Ok(None));
    let due = Refund {
      listener: Listener(2),
      permit: ready,
      bytes: ByteCount(8),
    };
    assert_eq!(table.accept(ready, Tick(12)), Err(Rejection::Expired(due)));
    let abandoned = Refund {
      listener: Listener(1),
      permit: half,
      bytes: ByteCount(4),
    };
    assert_eq!(table.expire_next(Tick(12)), Ok(Some(abandoned)));
    assert_eq!(table.expire_next(Tick(12)), Ok(None));
    assert_eq!(table.reserved(), Ok(ByteCount(0)));
    Ok(())
  }

  #[test]
  fn expired_or_foreign_permits_cannot_refund_a_replacement() -> Result<(), Rejection> {
    let Ok(mut table) = admission::<1>(8);
    let old = table.begin(Listener(3), Tick(0))?;
    let due = Refund {
      listener: Listener(3),
      permit: old,
      bytes: ByteCount(4),
    };
    assert_eq!(
      table.handshake_complete(old, Tick(10)),
      Err(Rejection::Expired(due))
    );
    let current = table.begin(Listener(3), Tick(10))?;
    assert_eq!(table.release(old), Err(Rejection::StalePermit));
    assert_eq!(table.release(current), Ok(ByteCount(4)));
    let Ok(mut other) = Admission::<1>::new(Epoch(2), table.limits);
    let _first = other.begin(Listener(3), Tick(0))?;
    assert_eq!(other.release(old), Err(Rejection::StalePermit));
    assert_eq!(other.release(current), Err(Rejection::StalePermit));
    assert_eq!(other.reserved(), Ok(ByteCount(4)));
    Ok(())
  }

  #[test]
  fn invalid_deadlines_cannot_reserve_memory() {
    let Ok(mut table) = admission::<1>(8);
    assert_eq!(
      table.begin(Listener(1), Tick(u64::MAX)),
      Err(Rejection::InvalidLifetime)
    );
    table.limits.lifetime_ticks = 0;
    assert_eq!(
      table.begin(Listener(1), Tick(0)),
      Err(Rejection::InvalidLifetime)
    );
    assert_eq!(table.reserved(), Ok(ByteCount(0)));
  }
}
