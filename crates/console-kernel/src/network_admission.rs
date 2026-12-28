//! Admission policy for a native network service before an application accepts
//! a connection. A permit reserves the configured memory for its current phase.
//! A full accept queue keeps the half-open charge until the caller retries or
//! releases it. Accept passes the charge to the socket owner. Release withdraws
//! a pending connection and tells the caller how much buffer space to free.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_operation_slots::{InsertError, OperationSlot, SlotEntry};

use crate::ByteCount;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listener(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permit {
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
  HalfOpen,
  WaitingToAccept,
}

#[derive(Clone, Copy)]
struct Pending {
  listener: Listener,
  phase: Phase,
}

pub struct Admission<const SLOTS: usize> {
  limits: Limits,
  pending: [OperationSlot<Pending>; SLOTS],
  reserved: ByteCount,
}

impl<const SLOTS: usize> Admission<SLOTS> {
  pub fn new(limits: Limits) -> Result<Self, Never> {
    let pending = [const {
      let Ok(slot) = OperationSlot::vacant((), 0);
      slot
    }; SLOTS];

    Ok(Self {
      limits,
      pending,
      reserved: ByteCount(0),
    })
  }

  pub fn reserved(&self) -> Result<ByteCount, Never> {
    Ok(self.reserved)
  }

  pub fn begin(&mut self, listener: Listener) -> Result<Permit, Rejection> {
    let request = Pending {
      listener,
      phase: Phase::HalfOpen,
    };
    let reserved = self.admit(request, ByteCount(0))?;

    for (position, entry) in self.pending.iter_mut().enumerate() {
      match entry.insert_with(|_generation| request) {
        Ok(generation) => {
          let Ok(slot) = fixed_index(position);
          self.reserved = reserved;
          return Ok(Permit { slot, generation });
        }
        Err(InsertError::Occupied | InsertError::Exhausted) => continue,
      }
    }

    Err(Rejection::Slots)
  }

  pub fn handshake_complete(&mut self, permit: Permit) -> Result<(), Rejection> {
    let current = self.lookup(permit, Phase::HalfOpen)?;
    let next = Pending {
      phase: Phase::WaitingToAccept,
      ..current
    };
    let refund = self.limits.half_open.bytes_per_connection;
    let reserved = self.admit(next, refund)?;
    let slot = self.entry(&permit)?;
    let Ok(entry) = slot.occupied_mut();
    let pending = entry.ok_or(Rejection::StalePermit)?;
    *pending = next;
    self.reserved = reserved;

    Ok(())
  }

  pub fn accept(&mut self, permit: Permit) -> Result<ByteCount, Rejection> {
    let _ready = self.lookup(permit, Phase::WaitingToAccept)?;
    self.release(permit)
  }

  pub fn release(&mut self, permit: Permit) -> Result<ByteCount, Rejection> {
    let slot = self.entry(&permit)?;
    let Ok(removed) = slot.remove(permit.generation, ());
    let pending = removed.ok_or(Rejection::StalePermit)?;
    let charge = match pending.phase {
      Phase::HalfOpen => self.limits.half_open.bytes_per_connection,
      Phase::WaitingToAccept => self.limits.waiting_to_accept.bytes_per_connection,
    };
    self.reserved = ByteCount(self.reserved.0.within_limits_subtract(charge.0));

    Ok(charge)
  }

  fn entry(&mut self, permit: &Permit) -> Result<&mut OperationSlot<Pending>, Rejection> {
    let Ok(position) = index(permit.slot);
    self.pending.get_mut(position).ok_or(Rejection::StalePermit)
  }

  fn lookup(&self, permit: Permit, required: Phase) -> Result<Pending, Rejection> {
    let Ok(position) = index(permit.slot);
    let slot = self.pending.get(position).ok_or(Rejection::StalePermit)?;
    let Ok(occupant) = slot.get(permit.generation);

    let pending = occupant.ok_or(Rejection::StalePermit)?;

    match (pending.phase == required).then_some(*pending) {
      Some(matching) => Ok(matching),
      None => Err(Rejection::WrongPhase),
    }
  }

  fn admit(&self, request: Pending, refund: ByteCount) -> Result<ByteCount, Rejection> {
    let mut total = 0_u64;
    let mut listener = 0_u64;

    for slot in &self.pending {
      let Ok(entry) = slot.entry();

      let candidate = match entry {
        SlotEntry::Occupied(pending) => pending,
        SlotEntry::Vacant(_) => continue,
      };

      let same_phase = candidate.phase == request.phase;
      total = total.within_limits_add(u64::from(same_phase));
      listener = listener.within_limits_add(u64::from(
        (candidate.phase, candidate.listener) == (request.phase, request.listener),
      ));
    }

    self.check_limit(request, refund, (total, listener))
  }

  fn check_limit(
    &self,
    request: Pending,
    refund: ByteCount,
    (total, listener): (u64, u64),
  ) -> Result<ByteCount, Rejection> {
    let limit = match request.phase {
      Phase::HalfOpen => self.limits.half_open,
      Phase::WaitingToAccept => self.limits.waiting_to_accept,
    };
    let bytes = self.reserved.0.within_limits_subtract(refund.0);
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

#[cfg(test)]
mod tests {
  use super::*;

  fn admission<const SLOTS: usize>(budget: u64) -> Result<Admission<SLOTS>, Never> {
    Admission::new(Limits {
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
    })
  }

  #[test]
  fn a_slow_listener_cannot_fill_the_global_backlog() -> Result<(), Rejection> {
    let Ok(mut admission) = admission::<4>(20);
    let first = Listener(1);
    let second = Listener(2);
    let third = Listener(3);
    let waiting = admission.begin(first)?;
    assert_eq!(admission.begin(first), Err(Rejection::ListenerLimit));
    let other = admission.begin(second)?;
    assert_eq!(admission.begin(third), Err(Rejection::GlobalLimit));
    admission.handshake_complete(waiting)?;
    admission.handshake_complete(other)?;
    let repeat = admission.begin(first)?;
    assert_eq!(
      admission.handshake_complete(repeat),
      Err(Rejection::ListenerLimit)
    );
    assert_eq!(admission.accept(repeat), Err(Rejection::WrongPhase));
    assert_eq!(admission.reserved(), Ok(ByteCount(20)));
    assert_eq!(admission.accept(other), Ok(ByteCount(8)));
    check_listener_progress(admission, third, waiting, repeat)
  }

  fn check_listener_progress(
    mut admission: Admission<4>,
    third: Listener,
    waiting: Permit,
    repeat: Permit,
  ) -> Result<(), Rejection> {
    let third_pending = admission.begin(third)?;
    admission.handshake_complete(third_pending)?;
    assert_eq!(admission.accept(waiting), Ok(ByteCount(8)));
    admission.handshake_complete(repeat)?;
    assert_eq!(admission.release(repeat), Ok(ByteCount(8)));
    assert_eq!(admission.accept(third_pending), Ok(ByteCount(8)));
    assert_eq!(admission.reserved(), Ok(ByteCount(0)));
    Ok(())
  }

  #[test]
  fn memory_refusal_and_stale_permits_leave_the_accounting_unchanged() -> Result<(), Rejection> {
    let Ok(mut admission) = admission::<2>(8);
    let first = admission.begin(Listener(1))?;
    let second = admission.begin(Listener(2))?;
    assert_eq!(admission.handshake_complete(second), Err(Rejection::Memory));
    assert_eq!(admission.reserved(), Ok(ByteCount(8)));
    assert_eq!(admission.release(first), Ok(ByteCount(4)));
    let current = admission.begin(Listener(1))?;
    assert_eq!(admission.release(first), Err(Rejection::StalePermit));
    assert_eq!(admission.release(current), Ok(ByteCount(4)));
    admission.handshake_complete(second)?;
    assert_eq!(admission.accept(second), Ok(ByteCount(8)));
    assert_eq!(admission.reserved(), Ok(ByteCount(0)));
    Ok(())
  }

  #[test]
  fn a_full_accept_queue_keeps_handshakes_charged_until_they_are_released()
  -> Result<(), Rejection> {
    let Ok(mut admission) = admission::<3>(32);
    let first = admission.begin(Listener(1))?;
    let second = admission.begin(Listener(2))?;
    admission.handshake_complete(first)?;
    admission.handshake_complete(second)?;
    let third = admission.begin(Listener(3))?;
    assert_eq!(
      admission.handshake_complete(third),
      Err(Rejection::GlobalLimit)
    );
    assert_eq!(admission.begin(Listener(4)), Err(Rejection::Slots));
    assert_eq!(admission.reserved(), Ok(ByteCount(20)));
    assert_eq!(admission.release(third), Ok(ByteCount(4)));
    assert_eq!(admission.accept(first), Ok(ByteCount(8)));
    assert_eq!(admission.accept(second), Ok(ByteCount(8)));
    assert_eq!(admission.reserved(), Ok(ByteCount(0)));
    Ok(())
  }
}
