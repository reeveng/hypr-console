//! Built-in ring-3 programs for the native task scheduling and interprocess communication experiment.

use core::arch::global_asm;
use core::ops::Range;

use console_core_number_conversion::{fixed_index, index};
use console_kernel::interrupts::USER_SYSCALL;
use console_kernel::memory::PAGE;
use console_operating_system_consoleos::interprocess_communication::document_store::REVISION;

use console_operating_system_consoleos::interprocess_communication::system_call::{
  CALL, CANCEL, EXIT, HEARTBEAT, RESTART, SUBMIT, TAKE, WAIT_FOR_WITHDRAWAL,
};
pub(super) use console_operating_system_consoleos::interprocess_communication::system_call::{
  DOCUMENT_DENIED, MISSING, OK, OPEN_DOCUMENT, PEER_EXITED, REJECTED,
};
#[cfg(feature = "native-ipc-benchmark")]
use console_operating_system_consoleos::interprocess_communication::system_call::{
  RECEIVE, REPLY_AND_RECEIVE,
};

pub(super) const CANCELLED: u64 = 1;
pub(super) const STOP: u64 = 4;

pub(super) const SAVE_OPERATION: u64 = 9001;
pub(super) const DOCUMENT_BYTES: [u8; 8] = *b"draft-01";
pub(super) const MARKER: u64 = u64::from_le_bytes(*b"B-only  ");

#[doc = "Only this module can pair the start and end labels of a resident image."]
pub(super) struct Program {
  start: *const u8,
  end: *const u8,
}

// SAFETY REVIEW: owner=scheduled program image | bounds=paired client, storage, stall and worker labels | lifetime=resident kernel text | synchronization=immutable symbols read by loader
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

// SAFETY REVIEW: owner=child program image | bounds=start and end labels of child text | lifetime=resident kernel text | synchronization=read only during task setup
unsafe extern "C" {
  static scheduled_child_start: u8;
  static scheduled_child_end: u8;
}

// SAFETY REVIEW: owner=reader program image | bounds=start and end labels of reader text | lifetime=resident kernel text | synchronization=read only during task setup
unsafe extern "C" {
  static scheduled_reader_start: u8;
  static scheduled_reader_end: u8;
}

#[cfg(feature = "desktop-clients")]
// SAFETY REVIEW: owner=desktop program image | bounds=paired busy, field and draft labels | lifetime=resident kernel text | synchronization=immutable symbols read by client loader
unsafe extern "C" {
  static busy_start: u8;
  static busy_end: u8;
  static field_start: u8;
  static field_end: u8;
  static draft_start: u8;
  static draft_end: u8;
}

#[cfg(feature = "native-ipc-benchmark")]
// SAFETY REVIEW: owner=benchmark image | bounds=paired IPC run and exit labels | lifetime=resident kernel text | synchronization=read only during task setup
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

#[cfg(feature = "desktop-clients")]
impl Program {
  #[doc = "Only timer preemption can return control to the seat."]
  pub(super) const BUSY: Self = Self {
    start: &raw const busy_start,
    end: &raw const busy_end,
  };

  pub(super) const FIELD: Self = Self {
    start: &raw const field_start,
    end: &raw const field_end,
  };

  pub(super) const DRAFT: Self = Self {
    start: &raw const draft_start,
    end: &raw const draft_end,
  };
}

impl Program {
  pub(super) const CLIENT: Self = Self {
    start: &raw const scheduled_client_start,
    end: &raw const scheduled_client_end,
  };

  pub(super) const SERVER: Self = Self {
    start: &raw const scheduled_server_start,
    end: &raw const scheduled_server_end,
  };

  pub(super) const WORKER: Self = Self {
    start: &raw const scheduled_worker_start,
    end: &raw const scheduled_worker_end,
  };

  pub(super) const READER: Self = Self {
    start: &raw const scheduled_reader_start,
    end: &raw const scheduled_reader_end,
  };

  pub(super) const CHILD: Self = Self {
    start: &raw const scheduled_child_start,
    end: &raw const scheduled_child_end,
  };

  #[cfg(feature = "native-hibernation")]
  pub(super) const HIBERNATE: Self = Self {
    start: &raw const sleeping_start,
    end: &raw const sleeping_end,
  };

  #[cfg(feature = "native-ipc-benchmark")]
  pub(super) const BENCHMARK: Self = Self {
    start: &raw const ipc_benchmark_start,
    end: &raw const ipc_benchmark_end,
  };

  #[cfg(feature = "native-ipc-benchmark")]
  pub(super) const BENCHMARK_EXIT: Self = Self {
    start: &raw const ipc_benchmark_exit_start,
    end: &raw const ipc_benchmark_exit_end,
  };

  pub(super) fn bytes(self) -> Result<&'static [u8], super::Error> {
    program_slice(self.start, self.end)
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
  // SAFETY REVIEW: owner=task loader | bounds=validated length between two program labels | lifetime=entire boot | synchronization=immutable source copied before task runs
  Ok(unsafe { core::slice::from_raw_parts(start, length_index) })
}

// SAFETY REVIEW: owner=scheduled programs | bounds=label-bounded user code and exact native-storage binary length | lifetime=image retained for restart | synchronization=copied into isolated task mappings before execution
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
  marker = const MARKER,
  operation = const SAVE_OPERATION,
  open_document = const OPEN_DOCUMENT,
  document_denied = const DOCUMENT_DENIED,
  wait_for_withdrawal = const WAIT_FOR_WITHDRAWAL,
  contents = const u64::from_le_bytes(DOCUMENT_BYTES),
  revision = const REVISION,
);

#[cfg(feature = "native-ipc-benchmark")]
// SAFETY REVIEW: owner=IPC benchmark | bounds=fixed exchange limit and masked ring index | lifetime=benchmark user turn | synchronization=request and reply handoff orders ring access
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
// SAFETY REVIEW: owner=hibernation fixture | bounds=start, resume and end labels of one program | lifetime=resident kernel text | synchronization=read only while building saved context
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
// SAFETY REVIEW: owner=hibernation fixture | bounds=one saved word on task stack and declared register set | lifetime=until resumed task exits | synchronization=user interrupt gate serializes save and resume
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

#[cfg(feature = "desktop-clients")]
// SAFETY REVIEW: owner=background test task | bounds=register-only work in bounded timer slices | lifetime=until scheduler cancellation | synchronization=local task context restored after each trap
global_asm!(
  ".global busy_start, busy_end",
  "busy_start:",
  "inc rax",
  "jmp busy_start",
  "busy_end:",
);

#[cfg(feature = "desktop-clients")]
// SAFETY REVIEW: owner=desktop clients | bounds=label-bounded programs in separate user mappings | lifetime=until session teardown | synchronization=client access through syscall gate
global_asm!(include_str!("desktop.S"),syscall = const USER_SYSCALL.0);
