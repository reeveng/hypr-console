//! Rebuild priority from the live wait graph at every trap. A slot never
//! stores a grant across cancellation, process replacement or a wakeup.
//! The APIC still bounds CPU time. The fair cursor advances independently
//! so repeated short system calls cannot reset a competitor's turn.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_never::Never;
use console_core_time::Duration;
use console_kernel::scheduling::{RoundRobin, RunSlot, RunnableSlots};
use console_core_task_scheduling::{
  Choice, Frequency, Instant, JobId, Lavd, Runnable, Scheduler, Statistics, TaskId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct InvalidSlot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
  Server,
  Client,
  Worker,
  Reader,
}

pub(super) const ROLES: &[Role] = &[Role::Server, Role::Client, Role::Worker, Role::Reader];

impl Role {
  pub(super) fn slot(self) -> Result<RunSlot, InvalidSlot> {
    let index = match self {
      Self::Server => 0,
      Self::Client => 1,
      Self::Worker => 2,
      Self::Reader => 3,
    };
    RunSlot::within(index).map_err(|_| InvalidSlot)
  }

  pub(super) fn from_slot(slot: RunSlot) -> Result<Self, InvalidSlot> {
    let Ok(index) = slot.index();

    match index {
      0 => Ok(Self::Server),
      1 => Ok(Self::Client),
      2 => Ok(Self::Worker),
      3 => Ok(Self::Reader),
      _ => Err(InvalidSlot),
    }
  }
}

const BURST: u8 = 3;

pub(super) struct Selector {
  fair: RoundRobin,
  left: u8,
}

impl Selector {
  pub(super) fn new(first: RunSlot) -> Result<Self, Never> {
    let Ok(fair) = RoundRobin::starting_at(first);
    Ok(Self { fair, left: BURST })
  }

  pub(super) fn expired(&mut self, role: Role) -> Result<(), Never> {
    self.left = match role {
      Role::Worker => BURST,
      Role::Client | Role::Server | Role::Reader => 0,
    };
    Ok(())
  }

  pub(super) fn dispatch(
    &mut self,
    runnable: RunnableSlots,
    waiting: Option<()>,
  ) -> Result<Option<RunSlot>, InvalidSlot> {
    match self.left {
      0 => {
        self.left = BURST;
        let Ok(next) = self.fair.dispatch(runnable);
        return Ok(next);
      }
      1.. => {}
    }

    let mut queue = [BATCH; ROLES.len()];
    let mut free = queue.iter_mut();

    for &role in ROLES {
      let slot = role.slot()?;
      let Ok(ready) = runnable.ready(slot);

      match ready {
        Some(eligible) => {
          let entry = free.next().ok_or(InvalidSlot)?;
          let Ok(candidate) = candidate(role, eligible, waiting);
          *entry = candidate;
        }
        None => {}
      }
    }

    let count = ROLES.len().within_limits_subtract(free.len());
    let active = queue.get(..count).ok_or(InvalidSlot)?;
    let Ok(choice) = Lavd.pick_next(active);

    match choice {
      Choice::Idle => Ok(None),
      Choice::Run {
        task: TaskId(id), ..
      } => {
        let index = u32::try_from(id).map_err(|_| InvalidSlot)?;
        let slot = RunSlot::within(index).map_err(|_| InvalidSlot)?;
        let Ok(selected) = runnable.ready(slot);
        let selected = selected.ok_or(InvalidSlot)?;
        self.left = self.left.within_limits_subtract(1);
        Ok(Some(selected))
      }
    }
  }
}

#[doc = "Cold-start estimates, not observations. Each trap admits one simultaneous cohort."]
const BATCH: Runnable = Runnable {
  task: TaskId(0),
  job: JobId(0),
  queued_at: Instant {
    since_boot: Duration::ZERO,
  },
  statistics: Statistics {
    average_runtime: Duration::from_millis(4),
    waits: Frequency { per_second: 0 },
    wakes_others: Frequency { per_second: 0 },
  },
};

fn candidate(role: Role, slot: RunSlot, waiting: Option<()>) -> Result<Runnable, Never> {
  let Ok(number) = slot.index();
  let runtime = match (role, waiting) {
    (Role::Client | Role::Reader, _) | (Role::Server, Some(_)) => Duration::from_micros(500),
    (Role::Worker, _) | (Role::Server, None) => BATCH.statistics.average_runtime,
  };

  Ok(Runnable {
    task: TaskId(u64::from(number)),
    job: JobId(u64::from(number)),
    statistics: Statistics {
      average_runtime: runtime,
      ..BATCH.statistics
    },
    ..BATCH
  })
}
