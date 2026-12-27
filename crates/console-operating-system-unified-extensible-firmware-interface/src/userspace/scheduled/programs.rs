//! Built-in ring-3 programs for the native task scheduling and interprocess communication experiment.

use core::arch::global_asm;
use core::ops::Range;

use console_core_number_conversion::{fixed_index, index};
use console_kernel::document_store::REVISION;
use console_kernel::interrupts::USER_SYSCALL;
use console_kernel::memory::PAGE;

use console_kernel::interprocess_communication::system_call::{
  CALL, CANCEL, EXIT, HEARTBEAT, RESTART, SUBMIT, TAKE, WAIT_FOR_WITHDRAWAL,
};
pub(super) use console_kernel::interprocess_communication::system_call::{
  DOCUMENT_DENIED, MISSING, OK, OPEN_DOCUMENT, PEER_EXITED, REJECTED,
};
#[cfg(feature = "native-ipc-benchmark")]
use console_kernel::interprocess_communication::system_call::{RECEIVE, REPLY_AND_RECEIVE};

pub(super) const CANCELLED: u64 = 1;
pub(super) const STOP: u64 = 4;

pub(super) const SAVE_OPERATION: u64 = 9001;
pub(super) const DOCUMENT_BYTES: [u8; 8] = *b"Console\n";

pub(super) enum Program {
  Client,
  Server,
  Worker,
  #[cfg(feature = "native-hibernation")]
  Hibernate,
  #[cfg(feature = "native-ipc-benchmark")]
  Benchmark,
  #[cfg(feature = "native-ipc-benchmark")]
  BenchmarkExit,
}

unsafe extern "C" {
  static scheduled_client_start: u8;
  static scheduled_client_end: u8;
  static scheduled_server_start: u8;
  static scheduled_server_end: u8;
  static scheduled_server_stall_start: u8;
  static scheduled_server_stall_end: u8;
  static scheduled_worker_start: u8;
  static scheduled_worker_end: u8;
}

#[cfg(feature = "native-ipc-benchmark")]
unsafe extern "C" {
  static ipc_benchmark_start: u8;
  static ipc_benchmark_end: u8;
  static ipc_benchmark_exit_start: u8;
  static ipc_benchmark_exit_end: u8;
}

pub(super) fn stall_instructions() -> Result<Range<u64>, super::Error> {
  let Ok(base) = fixed_index((&raw const scheduled_server_start).addr());
  let first = instruction_address(&raw const scheduled_server_stall_start, base)?;
  let past_last = instruction_address(&raw const scheduled_server_stall_end, base)?;

  Ok(first..past_last)
}

fn instruction_address(label: *const u8, base: u64) -> Result<u64, super::Error> {
  let Ok(address) = fixed_index(label.addr());
  let offset = address.checked_sub(base).ok_or(super::Error::Program)?;

  super::super::paging::CODE_ADDRESS
    .checked_add(offset)
    .ok_or(super::Error::Program)
}

impl Program {
  pub(super) fn bytes(self) -> Result<&'static [u8], super::Error> {
    let (start, end) = match self {
      Self::Client => (
        &raw const scheduled_client_start,
        &raw const scheduled_client_end,
      ),
      Self::Server => (
        &raw const scheduled_server_start,
        &raw const scheduled_server_end,
      ),
      #[cfg(feature = "native-hibernation")]
      Self::Hibernate => (&raw const sleeping_start, &raw const sleeping_end),
      Self::Worker => (
        &raw const scheduled_worker_start,
        &raw const scheduled_worker_end,
      ),
      #[cfg(feature = "native-ipc-benchmark")]
      Self::Benchmark | Self::BenchmarkExit => return self.benchmark_bytes(),
    };
    program_slice(start, end)
  }

  #[cfg(feature = "native-ipc-benchmark")]
  fn benchmark_bytes(self) -> Result<&'static [u8], super::Error> {
    let (start, end) = match self {
      Self::Client | Self::Server | Self::Worker => return Err(super::Error::Program),
      #[cfg(feature = "native-hibernation")]
      Self::Hibernate => return Err(super::Error::Program),
      #[cfg(feature = "native-ipc-benchmark")]
      Self::Benchmark => (&raw const ipc_benchmark_start, &raw const ipc_benchmark_end),
      #[cfg(feature = "native-ipc-benchmark")]
      Self::BenchmarkExit => (
        &raw const ipc_benchmark_exit_start,
        &raw const ipc_benchmark_exit_end,
      ),
    };
    program_slice(start, end)
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the resident assembly supplies both labels for the bounded user program"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit096_no_unchecked_memory",
  expect(
    explicit096_no_unchecked_memory,
    reason = "the linker labels enclose one initialized program and the driver checks its page bound before borrowing it"
  )
)]
fn program_slice(start: *const u8, end: *const u8) -> Result<&'static [u8], super::Error> {
  let Ok(first) = fixed_index(start.addr());
  let Ok(past_last) = fixed_index(end.addr());
  let length = past_last.checked_sub(first).ok_or(super::Error::Program)?;

  match length {
    1..=PAGE => {}
    _invalid => return Err(super::Error::Program),
  }

  let Ok(length_index) = index(length);

  // SAFETY: the two assembly labels delimit initialized bytes in one resident code section.
  Ok(unsafe { core::slice::from_raw_parts(start, length_index) })
}

global_asm!(
  include_str!("programs.S"),
  concat!(".incbin \"", env!("OUT_DIR"), "/native-storage.bin\", 0, {storage_bytes}"),
  "scheduled_server_end:",
  storage_bytes = const include_bytes!(concat!(env!("OUT_DIR"), "/native-storage.bin")).len(),
  syscall = const USER_SYSCALL.0,
  exit = const EXIT,
  call = const CALL,
  submit = const SUBMIT,
  take = const TAKE,
  cancel = const CANCEL,
  heartbeat = const HEARTBEAT,
  restart = const RESTART,
  ok = const OK,
  cancelled = const CANCELLED,
  peer_exited = const PEER_EXITED,
  rejected = const REJECTED,
  stop = const STOP,
  operation = const SAVE_OPERATION,
  open_document = const OPEN_DOCUMENT,
  document_denied = const DOCUMENT_DENIED,
  wait_for_withdrawal = const WAIT_FOR_WITHDRAWAL,
  contents = const u64::from_le_bytes(DOCUMENT_BYTES),
  revision = const REVISION,
);

#[cfg(feature = "native-ipc-benchmark")]
global_asm!(
  include_str!("benchmark.S"),
  syscall = const USER_SYSCALL.0,
  exit = const EXIT,
  call = const CALL,
  receive = const RECEIVE,
  reply_and_receive = const REPLY_AND_RECEIVE,
  ok = const OK,
  peer_exited = const PEER_EXITED,
  begin = const super::benchmark::BEGIN,
  end = const super::benchmark::END,
  ready = const super::benchmark::READY,
  handoff = const super::benchmark::HANDOFF,
  warmup = const super::benchmark::WARMUP,
  exchanges = const super::benchmark::EXCHANGES,
  ring = const crate::userspace::paging::BENCHMARK_RING,
  ring_mask = const super::benchmark::RING_CAPACITY - 1,
  completion_offset = const super::benchmark::RING_CAPACITY * 8,
);

#[cfg(feature = "native-hibernation")]
unsafe extern "C" {
  static sleeping_start: u8;
  static sleeping_resume: u8;
  static sleeping_end: u8;
}

#[cfg(feature = "native-hibernation")]
pub(super) fn resume_address() -> Result<u64, super::Error> {
  let Ok(base) = fixed_index((&raw const sleeping_start).addr());
  instruction_address(&raw const sleeping_resume, base)
}

#[cfg(feature = "native-hibernation")]
global_asm!(
  ".global sleeping_start, sleeping_resume, sleeping_end",
  "sleeping_start:",
  "mov r12, 19",
  "push 11",
  "mov eax, 12",
  "movq xmm5, rax",
  "mov eax, 1",
  "int {syscall}",
  "sleeping_resume:",
  "pop rax",
  "add rax, r12",
  "movq rcx, xmm5",
  "add rax, rcx",
  "int {syscall}",
  "ud2",
  "sleeping_end:",
  syscall = const USER_SYSCALL.0,
);
