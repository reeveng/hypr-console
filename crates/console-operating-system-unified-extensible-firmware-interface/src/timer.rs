//! A timer that interrupts, counted for a moment and then put away.
//!
//! The timer is the local APIC's, not the PIT behind the legacy 8259. Every
//! machine this kernel can boot on has one per core, it needs no line routed
//! through a second controller to reach the processor, and OVMF leaves it
//! enabled and mapped where its base register says, so there was nothing to
//! work around. The 8259 pair is masked whole before interrupts are let in,
//! because its lines are numbered from wherever the firmware left them and a
//! stray one would arrive at a vector that means something else.
//!
//! The bootstrap processor uses x2APIC when available and otherwise keeps
//! the firmware's memory-mapped xAPIC. Both modes use the same timer registers.
//!
//! The period is a count of the controller's own clock and not a length of
//! time. Nothing has measured that clock yet, so this proves interrupts
//! arrive and are returned from, which is what a scheduler will stand on,
//! and says nothing of how long a tick is. The boot check polls with a TSC
//! limit so it can report a timer that delivers no interrupts.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use core::arch::asm;
use core::arch::x86_64::{__cpuid, _rdtsc};
use core::fmt;
use core::sync::atomic::{AtomicU64, Ordering};

use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_kernel::interrupts::LocalController;
use console_kernel::interrupts::local_timer::{Register, WriteTarget, write_target};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerError {
  Disabled,
  Stalled(u64),
}

pub struct Counted {
  pub ticks: u64,
  pub mode: &'static str,
}

pub(super) trait InterruptTimer {
  fn tick(&mut self) -> Result<(), Never>;

  #[cfg(feature = "virtio-block-smoke")]
  fn end_interrupt(&mut self) -> Result<(), Never>;

  #[cfg(feature = "virtio-block-smoke")]
  fn ticks(&mut self) -> Result<u64, Never>;

  fn count(&mut self, wanted: u64) -> Result<Counted, TimerError>;

  #[cfg(any(feature = "native-task-scheduling", feature = "virtio-block-smoke"))]
  fn start(&mut self, quantum: Quantum) -> Result<SchedulingTimer, TimerError>;
}

pub(super) struct LocalInterruptTimer;

impl LocalInterruptTimer {
  pub(super) fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl InterruptTimer for LocalInterruptTimer {
  fn tick(&mut self) -> Result<(), Never> {
    const BOOT_PROCESSOR: u64 = 1 << 8;
    let Ok(base) = base_register();

    match base & BOOT_PROCESSOR {
      0 => {}
      _ => {
        let _before = TICKS.fetch_add(1, Ordering::SeqCst);
      }
    }

    acknowledge_interrupt(base)
  }

  #[cfg(feature = "virtio-block-smoke")]
  fn end_interrupt(&mut self) -> Result<(), Never> {
    let Ok(base) = base_register();
    acknowledge_interrupt(base)
  }

  #[cfg(feature = "virtio-block-smoke")]
  fn ticks(&mut self) -> Result<u64, Never> {
    Ok(TICKS.load(Ordering::SeqCst))
  }

  fn count(&mut self, wanted: u64) -> Result<Counted, TimerError> {
    count_ticks(wanted)
  }

  #[cfg(any(feature = "native-task-scheduling", feature = "virtio-block-smoke"))]
  fn start(&mut self, quantum: Quantum) -> Result<SchedulingTimer, TimerError> {
    SchedulingTimer::start_local(quantum)
  }
}

const BASE_REGISTER: u32 = 0x1b;

const X2APIC_ENABLE: u32 = 1 << 10;

const X2APIC_FEATURE: u32 = 1 << 21;

const ACKNOWLEDGED: u32 = 0;

const ENABLED_WITH_SPURIOUS_VECTOR_255: u32 = 0x1ff;

const PERIODIC_ON_VECTOR_32: u32 = 0x2_0020;

#[cfg(any(feature = "native-task-scheduling", feature = "virtio-block-smoke"))]
pub(super) enum Quantum {
  Regular,
  #[cfg(feature = "desktop-clients")]
  Background,
}

#[cfg(any(feature = "native-task-scheduling", feature = "virtio-block-smoke"))]
pub(super) struct SchedulingTimer(LocalController);

#[cfg(any(feature = "native-task-scheduling", feature = "virtio-block-smoke"))]
impl SchedulingTimer {
  #[cfg(feature = "virtio-block-smoke")]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "this instruction window atomically enables interrupts and halts"
    )
  )]
  pub(super) fn park(&self) -> Result<(), Never> {
    // SAFETY: the caller holds IF clear and has armed the periodic deadline
    // timer. The STI interrupt shadow covers HLT, so even an interrupt pending
    // in the controller before this instruction wakes the CPU.
    // SAFETY REVIEW: owner=local scheduler | bounds=one interruptible halt | lifetime=until wake with IF cleared again | synchronization=STI shadow protects entry to HLT
    unsafe { asm!("sti", "hlt", "cli", options(nostack)) };

    Ok(())
  }

  #[must_use = "run on the local interrupt timer"]
  pub(super) fn start<Timer: InterruptTimer>() -> impl Effect<Self, TimerError, Timer> {
    |timer: &mut Timer| timer.start(Quantum::Regular)
  }

  #[doc = "Poll for fresh input four times per normal period while a background job is runnable."]
  #[cfg(feature = "desktop-clients")]
  #[must_use = "run on the local interrupt timer"]
  pub(super) fn background<Timer: InterruptTimer>() -> impl Effect<Self, TimerError, Timer> {
    |timer: &mut Timer| timer.start(Quantum::Background)
  }

  fn start_local(quantum: Quantum) -> Result<Self, TimerError> {
    let period = match quantum {
      Quantum::Regular => PERIOD,
      #[cfg(feature = "desktop-clients")]
      Quantum::Background => PERIOD.div_euclid(4),
    };
    let Ok(controller) = enable_controller();

    match controller {
      LocalController::Disabled => Err(TimerError::Disabled),
      LocalController::MemoryMapped(_) | LocalController::RegisterMapped => {
        let Ok(()) = write(controller, Register::Divide, BY_SIXTEEN);
        let Ok(()) = write(controller, Register::TimerEntry, PERIODIC_ON_VECTOR_32);
        let Ok(()) = write(controller, Register::InitialCount, period);
        Ok(Self(controller))
      }
    }
  }
}

#[cfg(any(feature = "native-task-scheduling", feature = "virtio-block-smoke"))]
impl Drop for SchedulingTimer {
  fn drop(&mut self) {
    let Ok(()) = write(self.0, Register::TimerEntry, MASKED);
    let Ok(()) = write(self.0, Register::InitialCount, STOPPED);
  }
}

const MASKED: u32 = 0x1_0000;

const BY_SIXTEEN: u32 = 0x3;

const PERIOD: u32 = 100_000;

const STOPPED: u32 = 0;

const FIRST_LEGACY_MASK: u16 = 0x21;

const SECOND_LEGACY_MASK: u16 = 0xa1;

const EVERY_LINE: u8 = 0xff;

const TIMEOUT_CYCLES: u64 = 4_000_000_000;

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "an interrupt handler is entered by the processor, which hands it a stack frame and nothing else, so what it counts can only be where both it and the code it interrupted can reach"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  allow(
    explicit068_no_global_mutable_state,
    reason = "an interrupt handler is entered by the processor, which hands it a stack frame and nothing else, so what it counts can only be where both it and the code it interrupted can reach"
  )
)]
static TICKS: AtomicU64 = AtomicU64::new(0);

#[must_use = "run on the local interrupt timer"]
pub(super) fn tick<Timer: InterruptTimer>() -> impl Effect<(), Never, Timer> {
  Timer::tick
}

#[cfg(feature = "virtio-block-smoke")]
#[must_use = "run on the local interrupt timer"]
pub(super) fn end_interrupt<Timer: InterruptTimer>() -> impl Effect<(), Never, Timer> {
  Timer::end_interrupt
}

fn acknowledge_interrupt(base: u64) -> Result<(), Never> {
  let Ok(controller) = LocalController::read(base);

  write(controller, Register::EndOfInterrupt, ACKNOWLEDGED)
}

#[cfg(feature = "virtio-block-smoke")]
#[must_use = "run on the local interrupt timer"]
pub(super) fn ticks<Timer: InterruptTimer>() -> impl Effect<u64, Never, Timer> {
  Timer::ticks
}

#[must_use = "run on the local interrupt timer"]
pub(super) fn count<Timer: InterruptTimer>(
  wanted: u64,
) -> impl Effect<Counted, TimerError, Timer> {
  move |timer: &mut Timer| timer.count(wanted)
}

fn count_ticks(wanted: u64) -> Result<Counted, TimerError> {
  let Ok(controller) = enable_controller();
  let mode = match controller {
    LocalController::MemoryMapped(_) => "xAPIC",
    LocalController::RegisterMapped => "x2APIC",
    LocalController::Disabled => return Err(TimerError::Disabled),
  };

  let before = TICKS.load(Ordering::SeqCst);
  let Ok(()) = out(FIRST_LEGACY_MASK, EVERY_LINE);
  let Ok(()) = out(SECOND_LEGACY_MASK, EVERY_LINE);
  let Ok(()) = write(
    controller,
    Register::SpuriousVector,
    ENABLED_WITH_SPURIOUS_VECTOR_255,
  );
  let Ok(()) = write(controller, Register::TaskPriority, 0);
  let Ok(()) = write(controller, Register::Divide, BY_SIXTEEN);
  let Ok(()) = write(controller, Register::TimerEntry, PERIODIC_ON_VECTOR_32);
  let Ok(()) = write(controller, Register::InitialCount, PERIOD);
  let Ok(()) = wait(before.within_limits_add(wanted));
  let Ok(()) = write(controller, Register::TimerEntry, MASKED);
  let Ok(()) = write(controller, Register::InitialCount, STOPPED);
  let counted = TICKS.load(Ordering::SeqCst).within_limits_subtract(before);

  match counted.cmp(&wanted) {
    core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => Ok(Counted {
      ticks: counted,
      mode,
    }),
    core::cmp::Ordering::Less => Err(TimerError::Stalled(counted)),
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the boot timer poll samples this CPU TSC and enables interrupts only while the checked timer and exception handlers are installed"
  )
)]
fn wait(until: u64) -> Result<(), Never> {
  // SAFETY: the bootstrap processor supports RDTSC and stays on this core for the check.
  // SAFETY REVIEW: owner=boot CPU | bounds=one counter sample | lifetime=start of timer self-test | synchronization=local TSC read
  let started = unsafe { _rdtsc() };

  // SAFETY: every vector has a gate and a handler that returns or ends the run, the legacy controller is masked, and the only source left unmasked is the timer just programmed.
  // SAFETY REVIEW: owner=boot CPU | bounds=enable delivery for installed gates | lifetime=until tick goal or timeout | synchronization=PIC masked and timer armed
  unsafe { asm!("sti", options(nomem, nostack)) };

  let _finished = (0..TIMEOUT_CYCLES).any(|_poll| {
    core::hint::spin_loop();

    // SAFETY: RDTSC reads the same counter as above and does not access memory.
    // SAFETY REVIEW: owner=boot CPU | bounds=one counter sample | lifetime=timer deadline check | synchronization=same CPU as initial sample
    let elapsed = unsafe { _rdtsc() }.wrapping_sub(started);

    let ticks = TICKS.load(Ordering::SeqCst);
    !matches!(
      (ticks.cmp(&until), elapsed.cmp(&TIMEOUT_CYCLES)),
      (core::cmp::Ordering::Less, core::cmp::Ordering::Less)
    )
  });

  // SAFETY: masking interrupts touches no memory, and the rest of the boot runs as it did before the timer was tried.
  // SAFETY REVIEW: owner=boot CPU | bounds=interrupt flag only | lifetime=end of timer self-test | synchronization=mask before restoring timer state
  unsafe { asm!("cli", options(nomem, nostack)) };

  Ok(())
}

#[must_use]
pub(super) fn enable_controller() -> Result<LocalController, Never> {
  let Ok(base) = base_register();
  let Ok(controller) = LocalController::read(base);

  match controller {
    LocalController::MemoryMapped(_) => match __cpuid(1).ecx & X2APIC_FEATURE {
      0 => Ok(controller),
      _ => {
        let Ok(()) = write_msr(BASE_REGISTER, base | u64::from(X2APIC_ENABLE));

        Ok(LocalController::RegisterMapped)
      }
    },
    LocalController::RegisterMapped | LocalController::Disabled => Ok(controller),
  }
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the APIC base is read from its privileged model-specific register"
  )
)]
fn base_register() -> Result<u64, Never> {
  let low: u32;
  let high: u32;

  // SAFETY: the APIC base register exists on every processor that reaches long mode, and reading it changes nothing.
  // SAFETY REVIEW: owner=local APIC driver | bounds=one APIC base MSR | lifetime=controller mode selection | synchronization=current processor read only
  unsafe {
    asm!("rdmsr", in("ecx") BASE_REGISTER, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags))
  };

  Ok(::core::primitive::u64::wrapping_shl(u64::from(high), 32_u32) | u64::from(low))
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the xAPIC register write uses the firmware identity map and a single DWORD store"
  )
)]
fn write(controller: LocalController, register: Register, value: u32) -> Result<(), Never> {
  let Ok(target) = write_target(controller, register);

  match target {
    WriteTarget::Memory(address) => {
      // SAFETY: the firmware identity maps the local controller's register page. The
      // address planner selects a writable DWORD register in that page.
      // SAFETY REVIEW: owner=local APIC driver | bounds=one writable DWORD in mapped APIC page | lifetime=while xAPIC mode is active | synchronization=volatile write on owning CPU
      unsafe {
        asm!("mov dword ptr [{address}], {value:e}", address = in(reg) address.0, value = in(reg) value, options(nostack, preserves_flags))
      };

      Ok(())
    }
    WriteTarget::Register(number) => write_msr(number, u64::from(value)),
    WriteTarget::Disabled => Ok(()),
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "x2APIC is programmed through privileged WRMSR after checking controller support"
  )
)]
pub(super) fn write_msr(register: u32, value: u64) -> Result<(), Never> {
  let [a, b, c, d, e, f, g, h] = value.to_le_bytes();
  let low = u32::from_le_bytes([a, b, c, d]);
  let high = u32::from_le_bytes([e, f, g, h]);

  // SAFETY: the caller writes either the supported xAPIC-to-x2APIC transition or a writable register in active x2APIC mode.
  // SAFETY REVIEW: owner=local APIC driver | bounds=validated mode transition or x2APIC register | lifetime=during local controller programming | synchronization=WRMSR on owning CPU
  unsafe {
    asm!("wrmsr", in("ecx") register, in("eax") low, in("edx") high, options(nostack, preserves_flags))
  };

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "masking the legacy interrupt controllers requires writing their I/O ports"
  )
)]
fn out(port: u16, value: u8) -> Result<(), Never> {
  // SAFETY: the two ports written are the legacy interrupt controllers' mask registers, which nothing else in the kernel drives; an `out` touches no memory.
  // SAFETY REVIEW: owner=boot interrupt controller | bounds=one mask byte per legacy PIC | lifetime=before enabling kernel interrupts | synchronization=boot CPU is sole PIC writer
  unsafe {
    asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags))
  };

  Ok(())
}

impl fmt::Display for TimerError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      TimerError::Disabled => to.write_str("the local interrupt controller is disabled"),
      TimerError::Stalled(counted) => write!(
        to,
        "the timer interrupted {counted} times before the deadline"
      ),
    }
  }
}

#[cfg(feature = "virtio-block-smoke")]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this bounded instruction window delivers pending interrupts"
  )
)]
pub(super) fn allow_delivery() -> Result<(), Never> {
  // SAFETY: the boot CPU has installed all gates, masked the legacy PIC,
  // and enabled only the interrupt sources owned by the experiment.
  // SAFETY REVIEW: owner=boot CPU | bounds=one instruction window with IF enabled | lifetime=during interrupt probe | synchronization=installed gates and PIC masked
  unsafe { asm!("sti", "nop", "cli", options(nostack)) };

  Ok(())
}

#[cfg(feature = "installed-generation")]
pub(super) fn enable_secondary() -> Result<(), Never> {
  let Ok(controller) = enable_controller();
  let Ok(()) = write(
    controller,
    Register::SpuriousVector,
    ENABLED_WITH_SPURIOUS_VECTOR_255,
  );
  write(controller, Register::TaskPriority, 0)
}
