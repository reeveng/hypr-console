//! Validate the complete allocation before the first charge or table insertion.
//! The exclusive borrow keeps the checked identifiers and budgets available
//! until the caller installs the objects. A fresh process starts with an empty
//! handle table, so its bootstrap needs only a global number.

use super::{
  ByteCount, Equality, HANDLE_COST, HandleError, Kernel, OBJECT_COST, ObjectId, ProcessId, total,
};

pub(super) enum Creation {
  Job { parent: ObjectId, share: ByteCount },
  Process { into: ObjectId },
  Channel,
  Memory { size: ByteCount },
}

pub(super) struct Reserved<'a> {
  pub kernel: &'a mut Kernel,
  pub paying: ObjectId,
  pub object_cost: u64,
}

impl Creation {
  pub(super) fn reserve(
    self,
    kernel: &mut Kernel,
    by: ProcessId,
  ) -> Result<Reserved<'_>, HandleError> {
    let owner = kernel.process(by)?;
    let paying = owner.job;
    let local = Next(owner.next_handle);
    let object_cost = match self {
      Self::Job { parent, share } => {
        let made = total(&[OBJECT_COST, HANDLE_COST])?;
        afford_both(kernel, paying, made, parent, share)?;
        identifiers(
          kernel,
          local,
          Allocation {
            objects: 1,
            local_handles: 1,
          },
        )?;
        OBJECT_COST.0
      }
      Self::Process { into } => {
        let made = total(&[
          OBJECT_COST,
          OBJECT_COST,
          OBJECT_COST,
          HANDLE_COST,
          HANDLE_COST,
        ])?;
        afford_both(kernel, paying, made, into, HANDLE_COST)?;
        identifiers(
          kernel,
          local,
          Allocation {
            objects: 3,
            local_handles: 2,
          },
        )?;
        room(Next(kernel.next_process), 1)?;
        OBJECT_COST.0
      }
      Self::Channel => {
        let made = total(&[OBJECT_COST, OBJECT_COST, HANDLE_COST, HANDLE_COST])?;
        kernel.afford(paying, made)?;
        identifiers(
          kernel,
          local,
          Allocation {
            objects: 2,
            local_handles: 2,
          },
        )?;
        OBJECT_COST.0
      }
      Self::Memory { size } => {
        identifiers(
          kernel,
          local,
          Allocation {
            objects: 1,
            local_handles: 1,
          },
        )?;
        let cost = total(&[OBJECT_COST, size])?;
        let made = total(&[ByteCount(cost), HANDLE_COST])?;
        kernel.afford(paying, made)?;
        cost
      }
    };
    Ok(Reserved {
      kernel,
      paying,
      object_cost,
    })
  }
}

fn afford_both(
  kernel: &mut Kernel,
  paying: ObjectId,
  made: u64,
  other: ObjectId,
  extra: ByteCount,
) -> Result<(), HandleError> {
  match Equality::from(paying == other) {
    Equality::Equal => {
      let both = total(&[ByteCount(made), extra])?;
      kernel.afford(paying, both)
    }
    Equality::Unequal => {
      kernel.afford(paying, made)?;
      kernel.afford(other, extra.0)
    }
  }
}

struct Next(u64);

struct Allocation {
  objects: u64,
  local_handles: u64,
}

fn identifiers(kernel: &Kernel, local: Next, needed: Allocation) -> Result<(), HandleError> {
  room(local, needed.local_handles)?;
  room(Next(kernel.next_handle), needed.objects)?;
  room(Next(kernel.next_object), needed.objects)
}

fn room(Next(next): Next, count: u64) -> Result<(), HandleError> {
  next
    .checked_add(count)
    .map(|_after| ())
    .ok_or(HandleError::NoResources)
}
