//! No privileged instruction may run until every vector is representable.
extern crate alloc;

#[path = "../src/exceptions/tables.rs"]
mod tables;

use console_core_state_machine::{Never, portable::Effect};
use console_kernel::interrupts::{Address, TableError};
use tables::{Prepared, Processor};

struct Cpu {
  first: Address,
  calls: Vec<[[u8; 10]; 2]>,
}

impl Processor for Cpu {
  fn first_stub(&self) -> Result<Address, Never> {
    Ok(self.first)
  }

  fn activate(&mut self, prepared: Prepared) -> Result<(), Never> {
    let Ok(pair) = prepared.pointers();
    self.calls.push(pair);
    Ok(())
  }
}

#[test]
fn an_overflowing_handler_leaves_both_firmware_tables_in_place() {
  let mut cpu = Cpu {
    first: Address(u64::MAX),
    calls: Vec::new(),
  };
  assert_eq!(
    tables::install(Address(8192)).run(&mut cpu),
    Err(TableError::Overflow)
  );
  assert!(cpu.calls.is_empty());
}

#[test]
fn one_activation_installs_seven_segment_words_and_all_256_gates() -> Result<(), TableError> {
  let mut cpu = Cpu {
    first: Address(4096),
    calls: Vec::new(),
  };
  let install = tables::install(Address(8192));
  assert!(cpu.calls.is_empty());
  install.run(&mut cpu)?;
  assert_eq!(cpu.calls.len(), 1);
  let [segments, gates] = cpu.calls.first().ok_or(TableError::Empty)?;
  assert_eq!(segments.first_chunk(), Some(&55_u16.to_le_bytes()));
  assert_eq!(gates.first_chunk(), Some(&4095_u16.to_le_bytes()));
  let segment_base = segments.last_chunk::<8>();
  let gate_base = gates.last_chunk::<8>();
  assert_ne!(segment_base, Some(&[0; 8]));
  assert_ne!(gate_base, Some(&[0; 8]));
  assert_ne!(segment_base, gate_base);
  Ok(())
}
