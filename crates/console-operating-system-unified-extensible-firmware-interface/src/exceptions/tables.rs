//! Prepare every vector before changing the boot processor. The gates, task
//! state, segments and emergency stack share one lifetime. Link them in their
//! final locations, then give the processor both validated pointers together.
use alloc::{boxed::Box, vec, vec::Vec};
use console_core_state_machine::{Never, portable::Effect};
use console_kernel::heap::ByteCount;
use console_kernel::interrupts::{
  Address, Gate, Segments, TableError, TaskState, VECTORS, Vector, stack_top, table_pointer,
};

pub(crate) trait Processor {
  fn first_stub(&self) -> Result<Address, Never>;

  fn activate(&mut self, prepared: Prepared) -> Result<(), Never>;
}

pub(crate) struct Prepared {
  segments: [u8; 10],
  gates: [u8; 10],
}

impl Prepared {
  pub(super) fn pointers(self) -> Result<[[u8; 10]; 2], Never> {
    Ok([self.segments, self.gates])
  }
}

#[must_use = "provide the boot processor while interrupts are masked"]
pub(crate) fn install<P: Processor>(trap_top: Address) -> impl Effect<(), TableError, P> {
  move |cpu: &mut P| {
    let Ok(first) = cpu.first_stub();
    let storage = Storage::reserve(first)?;
    let prepared = storage.link(trap_top)?;
    let Ok(()) = cpu.activate(prepared);
    Ok(())
  }
}

struct Storage {
  double_fault: Vec<u8>,
  state: Option<TaskState>,
  segments: Option<Segments>,
  gates: Vec<Gate>,
}

impl Storage {
  #[cfg_attr(
    dylint_lib = "explicit059_no_unchecked_api",
    expect(
      explicit059_no_unchecked_api,
      reason = "the boot processor retains all four addresses until shutdown and has no uninstall operation"
    )
  )]
  #[cfg_attr(
    all(target_os = "uefi", dylint_lib = "explicit066_no_heap_after_init"),
    expect(
      explicit066_no_heap_after_init,
      reason = "the boot processor reserves the tables and emergency stack once before enabling interrupts"
    )
  )]
  fn reserve(first: Address) -> Result<&'static mut Self, TableError> {
    let gates = (0..VECTORS)
      .map(|vector| Gate::of(first, Vector(vector)))
      .collect::<Result<Vec<Gate>, TableError>>()?;
    Ok(Box::leak(Box::new(Self {
      double_fault: vec![0; 16384],
      state: None,
      segments: None,
      gates,
    })))
  }

  fn link(&'static mut self, trap_top: Address) -> Result<Prepared, TableError> {
    let top = emergency_stack(&mut self.double_fault)?;
    let Ok(state) = TaskState::new(trap_top, top);
    let resident = self.state.insert(state);
    let state_at = address(core::ptr::from_mut(resident))?;
    let Ok(descriptors) = Segments::new(state_at);
    let table = self.segments.insert(descriptors);
    let segments = pointer(core::slice::from_mut(table))?;
    let gates = pointer(&mut self.gates)?;
    Ok(Prepared { segments, gates })
  }
}

fn emergency_stack(stack: &mut [u8]) -> Result<Address, TableError> {
  let base = address(stack.as_mut_ptr())?;
  let bytes = length(stack)?;
  stack_top(base, bytes)
}

fn pointer<T>(table: &mut [T]) -> Result<[u8; 10], TableError> {
  let base = address(table.as_mut_ptr())?;
  let bytes = length(table)?;
  table_pointer(base, bytes)
}

fn address<T>(of: *const T) -> Result<Address, TableError> {
  u64::try_from(of.expose_provenance())
    .map(Address)
    .map_err(|_too_wide| TableError::Overflow)
}

fn length<T: ?Sized>(of: &T) -> Result<ByteCount, TableError> {
  u64::try_from(core::mem::size_of_val(of))
    .map(ByteCount)
    .map_err(|_too_wide| TableError::Overflow)
}
