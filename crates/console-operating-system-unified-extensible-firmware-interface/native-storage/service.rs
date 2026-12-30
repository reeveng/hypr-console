//! Single-page Rust process for the scheduled storage and IPC experiment.
//! Only the supervisor owns the record across process replacements.

#![no_std]
#![no_main]

#[path = "../../console-operating-system-consoleos-interprocess-communication/src/system_call/wire.rs"]
pub mod wire;

use core::arch::{asm, naked_asm};
use core::convert::Infallible;
use core::panic::PanicInfo;

#[unsafe(naked)]
#[unsafe(no_mangle)]
extern "sysv64" fn efi_main() -> ! {
  // SAFETY: The scheduler supplies a page-aligned stack. Call with the SysV entry alignment.
  naked_asm!("call {}", sym serve);
}

struct Response {
  status: u64,
  result: u64,
  operation: u64,
  value: u64,
}

#[repr(transparent)]
struct Channel(u64);

#[repr(transparent)]
struct Publication(u64);

#[repr(transparent)]
struct Generation(u64);

const _: () = {
  assert!(core::mem::size_of::<Channel>() == 8);
  assert!(core::mem::align_of::<Channel>() == 8);
  assert!(core::mem::offset_of!(Channel, 0) == 0);
  assert!(core::mem::size_of::<Publication>() == 8);
  assert!(core::mem::align_of::<Publication>() == 8);
  assert!(core::mem::offset_of!(Publication, 0) == 0);
  assert!(core::mem::size_of::<Generation>() == 8);
  assert!(core::mem::align_of::<Generation>() == 8);
  assert!(core::mem::offset_of!(Generation, 0) == 0);
};

struct Service {
  channel: Channel,
  publication: Publication,
  generation: Generation,
  preemption_probe: extern "sysv64" fn(),
}

struct Call {
  number: u64,
  handle: u64,
  identifier: u64,
  value: u64,
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "The scheduled syscall ABI specifies the interrupt vector and all four returned registers. No pointers cross the gate."
  )
)]
fn invoke(
  Call {
    number,
    handle,
    identifier,
    value,
  }: Call,
) -> Result<Response, Infallible> {
  let status;
  let received;
  let operation;
  let payload;

  // SAFETY: the scheduled gate saves and restores this context. Only the four
  // indicated result registers change. No pointers cross the boundary.
  unsafe {
    asm!(
      "int {vector}",
      vector = const wire::INTERRUPT,
      inout("rax") number => status,
      in("rdi") handle,
      inout("rsi") identifier => payload,
      lateout("rdx") received,
      inout("rcx") value => operation,
      options(nostack),
    );
  }

  Ok(Response {
    status,
    result: received,
    operation,
    value: payload,
  })
}

extern "sysv64" fn serve(
  channel: Channel,
  generation: Generation,
  publication: Publication,
  preemption_probe: extern "sysv64" fn(),
) -> ! {
  let service = Service {
    channel,
    generation,
    publication,
    preemption_probe,
  };
  let Ok(invalid) = invoke(Call {
    number: wire::REPLY_AND_RECEIVE,
    handle: 0,
    identifier: 0,
    value: 0,
  });

  match invalid.status {
    wire::REJECTED => service.run(),
    _ => exit(2),
  }
}

impl Service {
  fn run(&self) -> ! {
    let Ok(mut request) = self.receive();

    for _ in 0..DISPATCH_LIMIT {
      match request.status {
        wire::OK => {
          let Ok(next) = self.respond(request);
          request = next;
        }
        wire::PEER_EXITED => exit(0),
        _ => exit(2),
      }
    }

    exit(2)
  }

  fn receive(&self) -> Result<Response, Infallible> {
    invoke(Call {
      number: wire::RECEIVE,
      handle: self.channel.0,
      identifier: 0,
      value: 0,
    })
  }

  fn respond(&self, request: Response) -> Result<Response, Infallible> {
    let identifier = request.result;
    let Ok(()) = self.probe(&request);
    let Ok(reply) = match (request.operation, request.value) {
      (0, wire::OPEN_DOCUMENT) => self.open(identifier),
      (0, wire::WAIT_FOR_WITHDRAWAL) => return self.wait_for_withdrawal(request),
      (0, _) => Ok(request.value),
      (1.., _) => self.save(identifier),
    };
    invoke(Call {
      number: wire::REPLY_AND_RECEIVE,
      handle: self.channel.0,
      identifier,
      value: reply,
    })
  }

  fn probe(&self, request: &Response) -> Result<(), Infallible> {
    match (request.result, request.operation) {
      (1, 0) => (self.preemption_probe)(),
      _ => {}
    }

    Ok(())
  }

  fn wait_for_withdrawal(&self, request: Response) -> Result<Response, Infallible> {
    let identifier = request.result;

    for _ in 0..DISPATCH_LIMIT {
      let Ok(probe) = invoke(Call {
        number: wire::REQUEST_LIVE,
        handle: self.channel.0,
        identifier,
        value: 0,
      });

      match probe.status {
        wire::OK => continue,
        _ => return self.reject_late_reply(request),
      }
    }

    exit(2)
  }

  fn reject_late_reply(&self, request: Response) -> Result<Response, Infallible> {
    let Ok(late) = invoke(Call {
      number: wire::REPLY_AND_RECEIVE,
      handle: self.channel.0,
      identifier: request.result,
      value: request.value,
    });

    match late.status {
      wire::REJECTED => self.receive(),
      _ => exit(2),
    }
  }

  fn open(&self, identifier: u64) -> Result<u64, Infallible> {
    let Ok(denied) = invoke(Call {
      number: wire::READ_DOCUMENT,
      handle: self.channel.0,
      identifier,
      value: 0,
    });
    let Ok(stale) = invoke(Call {
      number: wire::READ_DOCUMENT,
      handle: self.publication.0,
      identifier: 0,
      value: 0,
    });

    match (denied.status, stale.status) {
      (wire::REJECTED, wire::REJECTED) => {}
      _ => exit(2),
    }

    let Ok(opened) = invoke(Call {
      number: wire::READ_DOCUMENT,
      handle: self.publication.0,
      identifier,
      value: 0,
    });

    match opened.status {
      wire::OK => Ok(opened.result),
      _ => exit(2),
    }
  }

  fn save(&self, identifier: u64) -> Result<u64, Infallible> {
    match self.generation.0 {
      0 => inject_fault(),
      1.. => {}
    }

    let Ok(committed) = invoke(Call {
      number: wire::COMMIT,
      handle: self.publication.0,
      identifier,
      value: 0,
    });

    match (committed.status, self.generation.0) {
      (wire::OK, 1) => inject_fault(),
      (wire::OK, _) => Ok(committed.result),
      _ => exit(2),
    }
  }
}

#[doc = "The scheduled IPC experiment stops a trial after 200,000 dispatches. Each receive or liveness check enters the kernel at least once."]
const DISPATCH_LIMIT: u32 = 200_000;

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "UD2 intentionally ends this user context through the scheduler's invalid-opcode gate."
  )
)]
fn inject_fault() -> ! {
  // SAFETY: the experiment deliberately terminates this user context. The
  // installed invalid-opcode gate returns to the scheduler on its own stack.
  unsafe { asm!("ud2", options(noreturn, nostack)) }
}

#[panic_handler]
fn panic(_error: &PanicInfo<'_>) -> ! {
  exit(2)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "The kernel exit trap retires this user context without resuming the interrupted stack."
  )
)]
fn exit(status: u64) -> ! {
  // SAFETY: the exit trap retires this user context and never resumes it.
  unsafe {
    asm!("int {vector}", vector = const wire::INTERRUPT, in("rax") wire::EXIT, in("rdi") status, options(noreturn));
  }
}
