//! Where the firmware hands over, and where the kernel hands back.

use alloc::vec::Vec;
use core::arch::x86_64::__cpuid;
use core::ffi::c_void;
use core::fmt::{self, Write};
use core::panic::PanicInfo;

use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_kernel::interrupts::Address;
use console_kernel::memory::{Frames, Heap, MEBIBYTE, MemoryMap};
use console_operating_system_consoleos::display::Presentation;

use crate::acpi;
use crate::allocator;
use crate::display::{self, Opened};
use crate::exceptions::{self, Breakpoint};
use crate::firmware::{self, Status, SystemTable};
use crate::generation::{self, SessionHost};
use crate::input;
use crate::serial::{self, PrimarySerialPort, Serial};
use crate::timer;
use crate::userspace::{self, BootstrapProcessor, IdentityMappedFrames, Reserved};
use crate::xhci::Machine;
use console_application_native_launcher::output::Mode;

const EXIT_PORT: u16 = 0xf4;

const HYPERVISOR_PRESENT: u32 = 1 << 31;

const TICKS: u64 = 3;

const SUCCESS: u32 = 0;
const GENERATION_EXIT: u32 = 0x20;

pub const FAILURE: u32 = 1;

#[unsafe(no_mangle)]
pub extern "efiapi" fn efi_main(image: *const c_void, system: *const SystemTable) -> Status {
  let Ok(serial) = PrimarySerialPort::run(serial::open());
  let Ok(mut firmware) = firmware::LiveBootFirmware::from_entry(system);
  let Ok(()) = firmware::publish().run(&mut firmware);
  let Ok(graphics) = firmware::graphics().run(&mut firmware);
  let Ok(opened) = display::FirmwareDisplay::run(display::open(graphics));
  let Ok(()) = say(&serial, format_args!("console-kernel: booted"));

  let Ok(()) = match opened {
    Opened::Rendered(panel) => say(
      &serial,
      format_args!(
        "console-kernel: the panel is {} by {}, and boot progress is drawn on it",
        panel.width.0, panel.height.0
      ),
    ),
    Opened::NothingLent => say(
      &serial,
      format_args!(
        "console-kernel: the firmware lent no panel, and the lines are on the serial port alone"
      ),
    ),
    Opened::Rejected(error) => say(
      &serial,
      format_args!("console-kernel: the panel would not be drawn on: {error}"),
    ),
  };

  let before_handover = alloc::vec![0x5a_u8; 64];
  let Ok(acpi_root) = firmware::hardware_description().run(&mut firmware);
  let Ok(calculator_configuration) = firmware::calculator_configuration().run(&mut firmware);

  match firmware::exit_boot_services(image).run(&mut firmware) {
    Ok(map) => own(
      &serial,
      map,
      before_handover,
      acpi_root,
      calculator_configuration,
    ),
    Err(error) => stop(format_args!("boot services handoff failed: {error}")),
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "boot disables firmware interrupt delivery and transfers disjoint identity-mapped pages to the stack and heap owners"
  )
)]
fn own(
  serial: &Serial,
  map: MemoryMap<'static>,
  before_handover: Vec<u8>,
  acpi_root: Option<acpi::Root>,
  calculator_configuration: firmware::configuration::Calculator,
) -> ! {
  // SAFETY: nothing the firmware installed may interrupt the kernel once boot services are gone, and `cli` touches no memory.
  // SAFETY REVIEW: owner=boot CPU | bounds=interrupt flag only | lifetime=after firmware exit until kernel enables delivery | synchronization=before installing kernel tables
  unsafe { core::arch::asm!("cli", options(nomem, nostack)) };

  let usable = map.usable_bytes();
  let Ok(mut frames) = Frames::new(map);
  #[cfg(feature = "installed-generation")]
  let background = crate::background::reserve(&mut frames, acpi_root);
  let reserved = {
    // SAFETY: boot services have exited and the kernel owns the identity-mapped conventional frames. The reservation is removed from the cursor before the heap receives it.
    // SAFETY REVIEW: owner=kernel frame cursor | bounds=conventional RAM excluding previous reservations | lifetime=pages stay reserved for kernel lifetime | synchronization=exclusive cursor before heap transfer
    let Ok(mut identity_mapped_frames) = unsafe { IdentityMappedFrames::borrow(&mut frames) };

    match Reserved::take().run(&mut identity_mapped_frames) {
      Ok(reserved) => reserved,
      Err(error) => stop(format_args!("could not reserve user pages: {error}")),
    }
  };
  let trap_stack = match reserved.trap_stack() {
    Ok(stack) => stack,
    Err(error) => stop(format_args!(
      "could not reserve the user trap stack: {error}"
    )),
  };
  // SAFETY: boot services have exited, conventional pages are identity-mapped writable RAM, and the frame cursor is transferred to the kernel's only physical heap.
  // SAFETY REVIEW: owner=kernel heap | bounds=unclaimed conventional frames | lifetime=until kernel halt | synchronization=cursor consumed before allocator handover
  let Ok(heap) = unsafe { Heap::new(frames) };
  let Ok(()) = allocator::take_over(heap);
  let Ok(()) = own_exceptions(serial, trap_stack);

  let Ok(()) = check_handover(serial, before_handover);
  let Ok(()) = report_memory(serial, usable);
  let Ok(()) = count_ticks(serial);

  #[cfg(feature = "installed-generation")]
  match background {
    Ok(Some(processor)) => {
      let Ok(()) = processor.start();
    }
    Ok(None) => {}
    Err(fault) => {
      let Ok(()) = say(
        serial,
        format_args!("Background CPU reservation failed: {fault:?}"),
      );
    }
  }

  launch(
    serial,
    reserved,
    trap_stack,
    (acpi_root, calculator_configuration),
  )
}

fn launch(
  serial: &Serial,
  reserved: &mut Reserved,
  trap_stack: Address,
  (acpi_root, calculator_configuration): (
    Option<acpi::Root>,
    firmware::configuration::Calculator,
  ),
) -> ! {
  match (generation::CALCULATOR, generation::MODE) {
    (Some(calculator), _) => start_generation(
      reserved,
      trap_stack,
      acpi_root,
      calculator,
      calculator_configuration,
    ),
    (None, Mode::Desktop) => stop(format_args!("ConsoleOS requires an approved generation")),
    (None, Mode::Preview) => start_fixture(serial, reserved, trap_stack, acpi_root),
  }
}

fn check_handover(serial: &Serial, before_handover: Vec<u8>) -> Result<(), Never> {
  match console_core_computer_concepts::Equality::from(
    before_handover.iter().all(|byte| *byte == 0x5a),
  ) {
    console_core_computer_concepts::Equality::Equal => drop(before_handover),
    console_core_computer_concepts::Equality::Unequal => exit(FAILURE),
  }

  let Ok(()) = heap_check(serial);

  #[cfg(feature = "effect-smoke")]
  match firmware::effect_smoke::run() {
    Ok(()) => {
      let Ok(()) = say(
        serial,
        format_args!("console-kernel: Native Effect scoped retry completed"),
      );
    }
    Err(error) => stop(format_args!("native Effect scoped retry failed: {error}")),
  }

  Ok(())
}

fn report_memory(
  serial: &Serial,
  usable: Result<u64, console_kernel::memory::MemoryError>,
) -> Result<(), Never> {
  match usable {
    Ok(bytes) => say(
      serial,
      format_args!(
        "console-kernel: boot services exited, the kernel owns {} MiB",
        bytes.div_euclid(MEBIBYTE)
      ),
    ),
    Err(error) => {
      let Ok(()) = say(
        serial,
        format_args!("console-kernel: the memory map does not add up: {error}"),
      );

      exit(FAILURE)
    }
  }
}

fn admit_calculator(
  installed: Vec<u8>,
) -> Result<Option<console_operating_system_consoleos::program_runtime::Application>, Never> {
  match installed.as_slice() {
    [] => Ok(None),
    [_, ..] => match console_operating_system_consoleos::program_runtime::Application::admit(
      console_core_state_machine::identity::Program(1),
      "calculator",
      installed,
      console_operating_system_consoleos::file_versions::FileId(*b"calculator-prefs"),
    ) {
      Ok(application) => Ok(Some(application)),
      Err(error) => stop(format_args!("Calculator admission failed: {error}")),
    },
  }
}

fn prepare_memory(reserved: &mut Reserved) -> Result<(), Never> {
  match BootstrapProcessor::run(reserved.prepare()) {
    Ok(()) => Ok(()),
    Err(error) => stop(format_args!("could not prepare user memory: {error}")),
  }
}

fn start_generation(
  reserved: &mut Reserved,
  trap_stack: Address,
  acpi_root: Option<acpi::Root>,
  approved: &'static [u8],
  firmware_settings: firmware::configuration::Calculator,
) -> ! {
  let Ok(()) = prepare_memory(reserved);

  let Ok(machine) = machine();

  let opened = match generation::Host::open(approved, firmware_settings) {
    Ok(opened) => opened,
    Err(error) => stop(format_args!("ConsoleOS refused the system disk: {error}")),
  };
  let Ok(calculator) = admit_calculator(opened.program);

  match opened.admission {
    Some(admission) => {
      let Ok(()) = input::line(format_args!(
        "ConsoleOS opened the installed generation ({admission:?})"
      ));
    }
    None => {}
  }

  match generation::run(
    (acpi_root, machine),
    reserved,
    trap_stack,
    calculator,
    opened.settings,
  ) {
    Ok(()) => exit(GENERATION_EXIT),
    Err(error) => stop(format_args!("USB keyboard stopped: {error}")),
  }
}

fn start_fixture(
  serial: &Serial,
  reserved: &mut Reserved,
  trap_stack: Address,
  acpi_root: Option<acpi::Root>,
) -> ! {
  match (
    cfg!(feature = "native-network"),
    cfg!(feature = "native-hibernation"),
    cfg!(feature = "native-session"),
    cfg!(feature = "virtio-block-recovery"),
    cfg!(feature = "native-interaction-benchmark"),
  ) {
    #[cfg(all(feature = "native-network", feature = "native-session"))]
    (true, false, true, _, _) => native_session(
      serial,
      reserved,
      trap_stack,
      userspace::scheduled::session::Services::LOCAL_ECHO,
    ),
    #[cfg(feature = "driver-network")]
    (true, false, false, false, false) => match machine() {
      Ok(Machine::Physical) => stop(format_args!("the driver fixture requires QEMU")),
      Ok(Machine::Virtual) => driver_fixture(serial),
    },
    #[cfg(feature = "native-network")]
    (true, _, _, _, _) => network(serial),
    #[cfg(feature = "native-hibernation")]
    (false, true, _, _, _) => hibernation(serial, reserved, trap_stack),
    #[cfg(feature = "native-session")]
    (false, false, true, _, _) => native_session(
      serial,
      reserved,
      trap_stack,
      userspace::scheduled::session::Services::OFFLINE,
    ),
    #[cfg(feature = "virtio-block-recovery")]
    (false, false, false, true, _) => storage_recovery(serial),
    #[cfg(feature = "native-interaction-benchmark")]
    (false, false, false, false, true) => match interaction_benchmark(serial, acpi_root) {
      Ok(()) => exit(SUCCESS),
      Err(error) => stop(format_args!("interaction benchmark failed: {error:?}")),
    },
    _ => run_checks(serial, reserved, trap_stack, acpi_root),
  }
}

#[cfg(feature = "native-interaction-benchmark")]
fn interaction_benchmark(
  serial: &Serial,
  root: Option<acpi::Root>,
) -> Result<(), crate::interaction::Failure> {
  use crate::high_precision_timer::{Clock, Counter};
  use crate::interaction::{Failure, Mode, benchmark};
  use console_core_time::Duration;

  let mut tables = root.ok_or(Failure::Clock)?;
  let clock = Clock::start()
    .run(&mut tables)
    .map_err(|_| Failure::Clock)?;

  for mode in Mode::BOTH {
    let mut counter = clock.counter;
    let rows = benchmark(mode, move || {
      let Ok(ticks) = Counter::sample().run(&mut counter);
      counter
        .elapsed_ns(ticks)
        .map(Duration::from_nanos)
        .map_err(|_| Failure::Clock)
    })?;

    for row in rows {
      let Ok(()) = say(serial, format_args!("offscreen[{mode:?}] {row}"));
    }
  }

  Ok(())
}

fn run_checks(
  serial: &Serial,
  reserved: &mut Reserved,
  trap_stack: Address,
  acpi_root: Option<acpi::Root>,
) -> ! {
  let Ok(()) = boot_userspace(serial, reserved, trap_stack);

  #[cfg(feature = "native-task-scheduling")]
  match userspace::scheduled::check(trap_stack).run(reserved) {
    Ok(()) => {}
    Err(error) => stop(format_args!(
      "native task scheduling and interprocess communication check failed: {error}"
    )),
  }

  #[cfg(feature = "native-ipc-benchmark")]
  match userspace::scheduled::benchmark::check(trap_stack, acpi_root).run(reserved) {
    Ok(()) => {}
    Err(error) => stop(format_args!("could not run the IPC benchmark: {error}")),
  }

  let Ok(()) = say(serial, format_args!("console-kernel: every step held"));
  let Ok(pixels) = reserved.frame.pixels();
  let rows = pixels.as_chunks::<{ userspace::FRAME_WIDTH }>().0;
  let Ok(shown) = display::FirmwareDisplay::run(display::draw_frame(rows));

  match shown {
    Presentation::Presented => {
      let Ok(()) = PrimarySerialPort::run(serial::print(
        "console-kernel: the shared test frame is on the panel",
      ));
    }
    Presentation::Skipped => {}
  }

  let Ok(machine) = machine();
  let Ok(preview) =
    BootstrapProcessor::run(userspace::document::Preview::new(reserved, trap_stack));

  match input::run(acpi_root, machine, preview, |active_preview, turn| {
    BootstrapProcessor::run(active_preview.turn(turn))
  }) {
    Ok(()) => exit(SUCCESS),
    Err(error) => stop(format_args!("USB keyboard stopped: {error}")),
  }
}

#[cfg(feature = "native-session")]
fn native_session(
  serial: &Serial,
  reserved: &mut Reserved,
  stack: Address,
  services: userspace::scheduled::session::Services,
) -> ! {
  let Ok(host) = machine();

  match host {
    Machine::Physical => stop(format_args!("the native session fixture requires QEMU")),
    Machine::Virtual => {}
  }

  let Ok(()) = prepare_memory(reserved);

  match userspace::scheduled::session::check(stack, services).run(reserved) {
    Ok(()) => {
      let Ok(()) = say(
        serial,
        format_args!("console-kernel: native session closed"),
      );
      exit(SUCCESS)
    }
    Err(error) => stop(format_args!("native session failed: {error}")),
  }
}

#[cfg(feature = "native-hibernation")]
fn hibernation(serial: &Serial, reserved: &mut Reserved, stack: Address) -> ! {
  use userspace::scheduled::hibernation::{Outcome, check};

  let Ok(machine) = machine();

  match machine {
    Machine::Physical => stop(format_args!("the hibernation fixture requires QEMU")),
    Machine::Virtual => {}
  }

  let line = match check(stack).run(reserved) {
    Ok(Outcome::Saved) => "ring 3 task hibernated",
    Ok(Outcome::Resumed) => "ring 3 task resumed and returned 42",
    Err(error) => stop(format_args!("hibernation failed: {error}")),
  };
  let Ok(()) = say(serial, format_args!("console-kernel: {line}"));
  exit(SUCCESS)
}

#[cfg(feature = "virtio-block-recovery")]
fn storage_recovery(serial: &Serial) -> ! {
  use crate::virtio_block::recovery::{Outcome, check};

  match machine() {
    Ok(Machine::Physical) => stop(format_args!("the storage recovery fixture requires QEMU")),
    Ok(Machine::Virtual) => {}
  }

  let line = match crate::virtio_block::LocalBlockStorage::run(check()) {
    Ok(Outcome::Published) => "console-kernel: document 9001 and receipt revision 1 flushed",
    Ok(Outcome::Recovered) => {
      "console-kernel: reboot recovered document 9001 and receipt revision 1"
    }
    Err(error) => stop(format_args!("durable document check failed: {error}")),
  };
  let Ok(()) = say(serial, format_args!("{line}"));
  exit(SUCCESS)
}

#[cfg(feature = "driver-network")]
fn driver_fixture(serial: &Serial) -> ! {
  let mut port = crate::serial::PrimarySerialPort;
  let Ok(()) = port.discard_input();
  for step in console_network_service::driver_fixture::SESSION {
    let Ok(request) = step.request();
    let Ok(()) = say(serial, format_args!("console-kernel: driver {}", char::from(request)));
    let Ok(answer) = port.answer();
    let Ok(accepted) = step.accept(answer);
    match accepted {
      Some(()) => {}
      None => stop(format_args!("driver refused or expired {step:?}")),
    }
  }
  let Ok(()) = say(serial, format_args!("console-kernel: driver session complete"));
  exit(SUCCESS)
}

#[cfg(feature = "native-network")]
fn network(serial: &Serial) -> ! {
  match machine() {
    Ok(Machine::Physical) => stop(format_args!("the network fixture requires QEMU")),
    Ok(Machine::Virtual) => {}
  }

  match crate::virtio_network::check().run(&mut crate::virtio_network::LocalNetwork) {
    Ok(address) => {
      let Ok(()) = say(
        serial,
        format_args!("console-kernel: replacement received DHCP offer {address:?}"),
      );
      let Ok(()) = say(
        serial,
        format_args!("console-kernel: supervised VirtIO network closed"),
      );
      exit(SUCCESS)
    }
    Err(crate::virtio_network::Error::Route(reason)) => {
      stop(format_args!("network route failed: {reason:?}"))
    }
    Err(error) => stop(format_args!("network failed: {error:?}")),
  }
}

fn boot_userspace(
  serial: &Serial,
  reserved: &mut Reserved,
  trap_stack: Address,
) -> Result<(), Never> {
  #[cfg(feature = "virtio-block-smoke")]
  match machine() {
    Ok(Machine::Virtual) => {
      let checked = crate::virtio_block::LocalBlockStorage::run(crate::virtio_block::run_during(
        reserved,
        |memory| check_userspace(serial, memory, trap_stack),
      ));

      return match checked {
        Ok(()) => {
          let Ok(()) = say(
            serial,
            format_args!(
              "console-kernel: VirtIO latched an early interrupt and resumed after another task ran"
            ),
          );
          let Ok(()) = say(
            serial,
            format_args!(
              "console-kernel: VirtIO reset retired outstanding DMA before the queue pages were reused"
            ),
          );
          say(
            serial,
            format_args!("console-kernel: both VirtIO block reads matched"),
          )
        }
        Err(error) => stop(format_args!("VirtIO storage check failed: {error}")),
      };
    }
    Ok(Machine::Physical) => {}
  }

  verify_userspace(serial, reserved, trap_stack)
}

fn verify_userspace(
  serial: &Serial,
  reserved: &mut Reserved,
  trap_stack: Address,
) -> Result<(), Never> {
  match check_userspace(serial, reserved, trap_stack) {
    Ok(()) => Ok(()),
    Err(error) => stop(format_args!("user tasks failed: {error}")),
  }
}

fn check_userspace(
  serial: &Serial,
  reserved: &mut Reserved,
  trap_stack: Address,
) -> Result<(), userspace::Error> {
  let () = BootstrapProcessor::run(userspace::check(reserved, trap_stack))?;

  let Ok(()) = say(
    serial,
    format_args!(
      "console-kernel: ring 3 syscalls and page faults preserved kernel R12 and XMM15"
    ),
  );
  let Ok(()) = say(
    serial,
    format_args!(
      "console-kernel: the ring 3 renderer wrote a frame, the ring 3 browser read it, and both exited through syscalls"
    ),
  );
  let Ok(()) = say(
    serial,
    format_args!(
      "console-kernel: user mode could neither read the supervisor alias nor write the browser's frame"
    ),
  );
  let Ok(()) = say(
    serial,
    format_args!(
      "console-kernel: the CPU refused a user code write and a user stack instruction fetch"
    ),
  );
  let Ok(()) = say(
    serial,
    format_args!(
      "console-kernel: both browser aliases faulted after revocation and the owner could still read"
    ),
  );
  let Ok(()) = say(
    serial,
    format_args!(
      "console-kernel: closed and exited handles lost both aliases, and the next owner read a zeroed frame"
    ),
  );

  Ok(())
}

fn say(_serial: &Serial, line: fmt::Arguments<'_>) -> Result<(), Never> {
  let Ok(()) = display::FirmwareDisplay::run(display::print(line));
  let _written = write!(Serial, "{line}\r\n");

  Ok(())
}

fn stop(why: core::fmt::Arguments<'_>) -> ! {
  let Ok(()) = display::FirmwareDisplay::run(display::write_without_waiting(format_args!(
    "console-kernel: {why}\n"
  )));
  let _written = write!(Serial, "console-kernel: {why}\r\n");

  exit(FAILURE)
}

fn own_exceptions(serial: &Serial, trap_stack: Address) -> Result<(), Never> {
  match BootstrapProcessor::run(exceptions::install(trap_stack)) {
    Ok(()) => {}
    Err(error) => {
      let Ok(()) = say(
        serial,
        format_args!("console-kernel: the kernel's own tables would not load: {error}"),
      );

      exit(FAILURE)
    }
  }

  let Ok(()) = say(
    serial,
    format_args!(
      "console-kernel: the kernel's own segments, task state and interrupt gates are loaded"
    ),
  );
  let Ok(taken) = exceptions::breakpoint();

  match taken {
    Breakpoint::TakenOnce => say(
      serial,
      format_args!("console-kernel: the breakpoint returned with RAX and XMM15 preserved"),
    ),
    Breakpoint::Miscounted => {
      let Ok(()) = say(
        serial,
        format_args!(
          "console-kernel: a breakpoint returned without its handler having counted it once"
        ),
      );

      exit(FAILURE)
    }
    Breakpoint::RegistersChanged => stop(format_args!(
      "the breakpoint returned with a changed RAX or XMM15"
    )),
  }
}

fn count_ticks(serial: &Serial) -> Result<(), Never> {
  match timer::LocalInterruptTimer::run(timer::count(TICKS)) {
    Ok(counted) => say(
      serial,
      format_args!(
        "console-kernel: the {} timer interrupted {} times, and is masked again",
        counted.mode, counted.ticks
      ),
    ),
    Err(error) => {
      let Ok(()) = say(
        serial,
        format_args!("console-kernel: the timer would not count: {error}"),
      );

      exit(FAILURE)
    }
  }
}

#[doc = "Installed boots verify a single page. Fixtures stress repeated large allocations."]
fn heap_check(serial: &Serial) -> Result<(), Never> {
  let repetitions = match generation::MODE {
    Mode::Desktop => 1,
    Mode::Preview => 16,
  };
  let allocate = |byte| {
    core::hint::black_box(match generation::MODE {
      Mode::Desktop => alloc::vec![byte; 4096],
      Mode::Preview => alloc::vec![byte; 1_048_576],
    })
  };
  let first = allocate(0xa5_u8);
  let address = u64::try_from(first.as_ptr().expose_provenance());

  drop(first);

  for _ in 0..repetitions {
    let again = allocate(0x3c_u8);
    let reused = u64::try_from(again.as_ptr().expose_provenance()) == address;

    match (reused, again.iter().all(|byte| *byte == 0x3c)) {
      (true, true) => drop(again),
      _ => {
        let Ok(()) = say(
          serial,
          format_args!("console-kernel: freed heap memory was not reused"),
        );

        exit(FAILURE)
      }
    }
  }

  say(
    serial,
    format_args!("console-kernel: heap memory freed and reused after firmware handover"),
  )
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "QEMU's debug exit device is reached through a port write and only in a guest"
  )
)]
pub fn exit(answer: u32) -> ! {
  let Ok(platform) = machine();

  match platform {
    Machine::Virtual => {
      // SAFETY: the QEMU test guest connects this port to its debug exit device.
      // SAFETY REVIEW: owner=QEMU exit device | bounds=one 32-bit exit value on EXIT_PORT | lifetime=terminal boot result | synchronization=single outbound I/O instruction
      unsafe { core::arch::asm!("out dx, eax", in("dx") EXIT_PORT, in("eax") answer) };
    }
    Machine::Physical => {}
  }

  halt()
}

fn machine() -> Result<Machine, Never> {
  Ok(match __cpuid(1).ecx & HYPERVISOR_PRESENT {
    0 => Machine::Physical,
    _ => Machine::Virtual,
  })
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the terminal halt loop issues the privileged CPU halt instruction"
  )
)]
pub(super) fn halt() -> ! {
  loop {
    // SAFETY: `hlt` waits for an interrupt and touches no memory.
    // SAFETY REVIEW: owner=halting CPU | bounds=one HLT instruction | lifetime=terminal stop path | synchronization=no shared memory touched
    unsafe { core::arch::asm!("hlt") };
  }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
  let mut serial = Serial;

  let Ok(()) = display::FirmwareDisplay::run(display::write_without_waiting(format_args!(
    "console-kernel: panicked: {info}\n"
  )));
  let Ok(()) = match write!(serial, "console-kernel: panicked: {info}\r\n") {
    Ok(()) | Err(core::fmt::Error) => Ok::<(), Never>(()),
  };

  exit(FAILURE)
}
