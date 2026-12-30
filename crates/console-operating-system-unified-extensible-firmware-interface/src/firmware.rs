//! What UEFI hands a program it starts, what is taken from it, and the leaving.
//!
//! The firmware is the only thing on the machine before the kernel is, and
//! for the first few steps the kernel lives inside it: the firmware's pool is
//! where memory comes from until the kernel has a map of its own to allocate
//! from. The map is that handover. It is read into a buffer taken from the
//! pool beforehand, because allocating after the map is read changes the map
//! and makes the key it came with stale, and then boot services are exited
//! with the key. Firmware events can still change the map. A stale key is
//! retried with a fresh map, and a growing map gets a larger buffer. After the
//! first exit attempt, only memory allocation services may be called.
//!
//! The console the firmware drew is not borrowed at all any more: it is a
//! protocol in boot services and goes with them, and `serial` says the lines
//! from the first one.
//!
//! What the firmware drew on is the exception. The graphics output protocol
//! goes with boot services like the rest, but the frame buffer it names is
//! the panel's own memory and stays one, so `graphics` asks where it is and
//! how it is laid out while there is still somebody to ask. Only a pixel of
//! four bytes with its colours in one of the two plain orders is taken: the
//! third format describes a pixel by masks and the fourth has no frame buffer
//! at all, and a kernel with no screen says so on the serial port.
//!
//! The tables are the specification's, in its order, and only as far as the
//! last field read. A field this file never reads is still declared, because
//! the layout is the position and a missing one moves every field after it.

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_computer_concepts::Equality;
use core::alloc::Layout;
use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;
use core::slice;
use core::sync::atomic::{AtomicPtr, Ordering};

use console_core_never::Never;
use console_core_number_conversion::checked_index;
use console_core_state_machine::portable::Effect;
use console_kernel::memory::{MemoryError, MemoryMap};
use console_operating_system_consoleos::display::{Panel, Pixels};

use crate::acpi;

#[cfg(feature = "effect-smoke")]
pub(crate) mod effect_smoke;

pub(super) mod configuration;
mod handoff;

use handoff::{BUFFER_TOO_SMALL, ERROR, MapReply, Reading};
pub use handoff::{FirmwareError, SUCCESS, Status};

pub trait BootFirmware {
  fn publish(&mut self) -> Result<(), Never>;

  fn graphics(&mut self) -> Result<Option<Graphics>, Never>;

  fn hardware_description(&mut self) -> Result<Option<acpi::Root>, Never>;

  fn calculator_configuration(&mut self) -> Result<configuration::Calculator, Never>;

  fn leave(&mut self, image: *const c_void) -> Result<MemoryMap<'static>, FirmwareError>;
}

pub struct LiveBootFirmware(*const SystemTable);

impl LiveBootFirmware {
  pub(super) fn from_entry(system: *const SystemTable) -> Result<Self, Never> {
    Ok(Self(system))
  }
}

impl BootFirmware for LiveBootFirmware {
  fn publish(&mut self) -> Result<(), Never> {
    publish_services(self.0)
  }

  fn graphics(&mut self) -> Result<Option<Graphics>, Never> {
    find_graphics(self.0)
  }

  fn hardware_description(&mut self) -> Result<Option<acpi::Root>, Never> {
    find_hardware_description(self.0)
  }

  fn calculator_configuration(&mut self) -> Result<configuration::Calculator, Never> {
    configuration::calculator(self.0)
  }

  fn leave(&mut self, image: *const c_void) -> Result<MemoryMap<'static>, FirmwareError> {
    finish_boot_services(image)
  }
}

#[must_use = "run while UEFI boot services are live"]
pub fn publish<Firmware: BootFirmware>() -> impl Effect<(), Never, Firmware> {
  Firmware::publish
}

#[must_use = "run while UEFI boot services are live"]
pub fn graphics<Firmware: BootFirmware>() -> impl Effect<Option<Graphics>, Never, Firmware> {
  Firmware::graphics
}

#[must_use = "run while UEFI boot services are live"]
pub fn hardware_description<Firmware: BootFirmware>()
-> impl Effect<Option<acpi::Root>, Never, Firmware> {
  Firmware::hardware_description
}

#[must_use = "run while UEFI boot services are live"]
pub fn calculator_configuration<Firmware: BootFirmware>()
-> impl Effect<configuration::Calculator, Never, Firmware> {
  Firmware::calculator_configuration
}

#[must_use = "run while UEFI boot services are live"]
pub fn exit_boot_services<Firmware: BootFirmware>(
  image: *const c_void,
) -> impl Effect<MemoryMap<'static>, FirmwareError, Firmware> {
  move |firmware: &mut Firmware| firmware.leave(image)
}

pub trait FirmwareMemory {
  fn allocate(&mut self, layout: Layout) -> Result<*mut u8, Never>;

  fn free(&mut self, at: *mut u8) -> Result<(), Never>;
}

pub struct LiveFirmwareMemory;

impl FirmwareMemory for LiveFirmwareMemory {
  fn allocate(&mut self, layout: Layout) -> Result<*mut u8, Never> {
    allocate_from_pool(layout)
  }

  fn free(&mut self, at: *mut u8) -> Result<(), Never> {
    free_from_pool(at)
  }
}

#[must_use = "run while UEFI boot services are live"]
pub fn pool_allocate<Memory: FirmwareMemory>(
  layout: Layout,
) -> impl Effect<*mut u8, Never, Memory> {
  move |memory: &mut Memory| memory.allocate(layout)
}

#[must_use = "run while UEFI boot services are live"]
pub fn pool_free<Memory: FirmwareMemory>(at: *mut u8) -> impl Effect<(), Never, Memory> {
  move |memory: &mut Memory| memory.free(at)
}

const LOADER_DATA: u32 = 2;

const POOL_ALIGNMENT: u64 = 8;

const GRAPHICS_OUTPUT: Guid = Guid {
  first: 0x9042_a9de,
  second: 0x23dc,
  third: 0x4a38,
  rest: [0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a],
};

const ACPI_2: Guid = Guid {
  first: 0x8868_e871,
  second: 0xe4f1,
  third: 0x11d3,
  rest: [0xbc, 0x22, 0, 0x80, 0xc7, 0x3c, 0x88, 0x81],
};

const BY_PROTOCOL: u32 = 2;
const RED_GREEN_BLUE: u32 = 0;

const BLUE_GREEN_RED: u32 = 1;

const BYTES_IN_A_PIXEL: u64 = 4;

#[repr(C)]
struct TableHeader {
  signature: u64,
  revision: u32,
  header_size: u32,
  crc32: u32,
  reserved: u32,
}

#[repr(C)]
pub struct SystemTable {
  header: TableHeader,
  firmware_vendor: *const u16,
  firmware_revision: u32,
  console_in_handle: *const c_void,
  console_in: *const c_void,
  console_out_handle: *const c_void,
  console_out: *const c_void,
  standard_error_handle: *const c_void,
  standard_error: *const c_void,
  runtime_services: *const c_void,
  boot_services: *mut BootServices,
  configuration_count: u64,
  configuration_table: *const ConfigurationTable,
}

#[repr(C)]
struct ConfigurationTable {
  id: Guid,
  address: *const c_void,
}

const _: () = {
  assert!(size_of::<SystemTable>() == 120);
  assert!(core::mem::align_of::<SystemTable>() == 8);
  assert!(core::mem::offset_of!(SystemTable, header) == 0);
  assert!(core::mem::offset_of!(SystemTable, firmware_vendor) == 24);
  assert!(core::mem::offset_of!(SystemTable, firmware_revision) == 32);
  assert!(core::mem::offset_of!(SystemTable, console_in_handle) == 40);
  assert!(core::mem::offset_of!(SystemTable, console_in) == 48);
  assert!(core::mem::offset_of!(SystemTable, console_out_handle) == 56);
  assert!(core::mem::offset_of!(SystemTable, console_out) == 64);
  assert!(core::mem::offset_of!(SystemTable, standard_error_handle) == 72);
  assert!(core::mem::offset_of!(SystemTable, standard_error) == 80);
  assert!(core::mem::offset_of!(SystemTable, runtime_services) == 88);
  assert!(core::mem::offset_of!(SystemTable, boot_services) == 96);
  assert!(core::mem::offset_of!(SystemTable, configuration_count) == 104);
  assert!(core::mem::offset_of!(SystemTable, configuration_table) == 112);
};

type GetMemoryMap = extern "efiapi" fn(*mut u64, *mut u8, *mut u64, *mut u64, *mut u32) -> Status;

#[cfg_attr(
  dylint_lib = "explicit072_no_dynamic_dispatch",
  allow(
    explicit072_no_dynamic_dispatch,
    reason = "these are the firmware's own function-pointer fields, laid out by the UEFI ABI; the call is the firmware's table and not a behaviour this tree chooses"
  )
)]
#[repr(C)]
struct BootServices {
  header: TableHeader,
  raise_tpl: *const c_void,
  restore_tpl: *const c_void,
  allocate_pages: *const c_void,
  free_pages: *const c_void,
  get_memory_map: GetMemoryMap,
  allocate_pool: extern "efiapi" fn(u32, u64, *mut *mut u8) -> Status,
  free_pool: extern "efiapi" fn(*mut u8) -> Status,
  create_event: *const c_void,
  set_timer: *const c_void,
  wait_for_event: *const c_void,
  signal_event: *const c_void,
  close_event: *const c_void,
  check_event: *const c_void,
  install_protocol_interface: *const c_void,
  reinstall_protocol_interface: *const c_void,
  uninstall_protocol_interface: *const c_void,
  handle_protocol:
    extern "efiapi" fn(*const c_void, *const Guid, *mut *const GraphicsOutput) -> Status,
  reserved: *const c_void,
  register_protocol_notify: *const c_void,
  locate_handle: *const c_void,
  locate_device_path: *const c_void,
  install_configuration_table: *const c_void,
  load_image: *const c_void,
  start_image: *const c_void,
  exit: *const c_void,
  unload_image: *const c_void,
  exit_boot_services: extern "efiapi" fn(*const c_void, u64) -> Status,
  get_next_monotonic_count: *const c_void,
  stall: *const c_void,
  set_watchdog_timer: *const c_void,
  connect_controller: *const c_void,
  disconnect_controller: *const c_void,
  open_protocol: *const c_void,
  close_protocol: *const c_void,
  open_protocol_information: *const c_void,
  protocols_per_handle: *const c_void,
  locate_handle_buffer: extern "efiapi" fn(
    u32,
    *const Guid,
    *const c_void,
    *mut u64,
    *mut *const *const c_void,
  ) -> Status,
}

#[derive(PartialEq, Eq)]
#[repr(C)]
struct Guid {
  first: u32,
  second: u16,
  third: u16,
  rest: [u8; 8],
}

const _: () = {
  assert!(size_of::<Guid>() == 16);
  assert!(core::mem::align_of::<Guid>() == 4);
  assert!(core::mem::offset_of!(Guid, first) == 0);
  assert!(core::mem::offset_of!(Guid, second) == 4);
  assert!(core::mem::offset_of!(Guid, third) == 6);
  assert!(core::mem::offset_of!(Guid, rest) == 8);
};
const _: [(); 24] = [(); size_of::<ConfigurationTable>()];
const _: [(); 16] = [(); core::mem::offset_of!(ConfigurationTable, address)];

#[cfg_attr(
  dylint_lib = "explicit096_no_unchecked_memory",
  expect(
    explicit096_no_unchecked_memory,
    reason = "the UEFI configuration table describes this many initialized entries before handoff"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this is the UEFI ABI boundary that borrows the firmware's live configuration entries"
  )
)]
fn find_hardware_description(system: *const SystemTable) -> Result<Option<acpi::Root>, Never> {
  // SAFETY: efi_main received the live x86-64 UEFI system table.
  // SAFETY REVIEW: owner=UEFI entry | bounds=one supplied system table | lifetime=before boot services exit | synchronization=boot CPU read only
  let table = unsafe { &*system };

  match (
    table.configuration_table.is_null(),
    table.configuration_count,
  ) {
    (false, 1..=1024) => {}
    (_, _) => return Ok(None),
  }

  let Ok(count) = console_core_number_conversion::index(table.configuration_count);

  // SAFETY: UEFI owns configuration_count live ConfigurationTable entries during this call.
  // SAFETY REVIEW: owner=firmware configuration tables | bounds=configuration_count initialized entries | lifetime=during ACPI discovery | synchronization=immutable boot-time enumeration
  let entries = unsafe { slice::from_raw_parts(table.configuration_table, count) };

  firmware_root(entries)
}

fn firmware_root(entries: &[ConfigurationTable]) -> Result<Option<acpi::Root>, Never> {
  for entry in entries {
    match Equality::from(entry.id == ACPI_2) {
      Equality::Equal => {
        let address = match u64::try_from(entry.address.expose_provenance()) {
          Ok(address) => address,
          Err(_too_wide) => return Ok(None),
        };

        return Ok(Some(acpi::Root(address)));
      }
      Equality::Unequal => {}
    }
  }

  Ok(None)
}

#[repr(C)]
struct GraphicsOutput {
  query_mode: *const c_void,
  set_mode: *const c_void,
  block_transfer: *const c_void,
  mode: *const GraphicsMode,
}

const _: () = {
  assert!(size_of::<GraphicsOutput>() == 32);
  assert!(core::mem::align_of::<GraphicsOutput>() == 8);
  assert!(core::mem::offset_of!(GraphicsOutput, query_mode) == 0);
  assert!(core::mem::offset_of!(GraphicsOutput, set_mode) == 8);
  assert!(core::mem::offset_of!(GraphicsOutput, block_transfer) == 16);
  assert!(core::mem::offset_of!(GraphicsOutput, mode) == 24);
};

#[repr(C)]
struct GraphicsMode {
  max_mode: u32,
  mode: u32,
  information: *const ModeInformation,
  information_size: u64,
  frame_buffer_base: u64,
  frame_buffer_size: u64,
}

#[repr(C)]
struct ModeInformation {
  version: u32,
  horizontal_resolution: u32,
  vertical_resolution: u32,
  pixel_format: u32,
  pixel_information: [u32; 4],
  pixels_per_scan_line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Graphics {
  pub base: u64,
  pub pixels: u64,
  pub panel: Panel,
  pub channels: console_operating_system_consoleos::display::Channels,
}

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "the global allocator is the language's, one per program and called by `alloc` with a layout and nothing else, so the table it allocates from can only be where the whole program can reach it; it is filled once, before the first allocation, from the table the firmware handed `efi_main`, and emptied when boot services are exited"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "the Rust global allocator has no firmware context parameter, and this table pointer is cleared exactly once at handover"
  )
)]
static BOOT_SERVICES: AtomicPtr<BootServices> = AtomicPtr::new(ptr::null_mut());

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the efiapi entry supplies the live UEFI system table for the global allocation adapter"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit069_lock_discipline",
  expect(
    explicit069_lock_discipline,
    reason = "this Release publishes the live table to the allocator and map readers that use Acquire"
  )
)]
fn publish_services(system: *const SystemTable) -> Result<(), Never> {
  // SAFETY: the firmware hands `efi_main` a system table that stays valid until boot services are exited, and nothing reads it after that.
  // SAFETY REVIEW: owner=UEFI entry | bounds=one supplied system table | lifetime=through boot services lookup | synchronization=boot CPU read only
  let table = unsafe { &*system };

  BOOT_SERVICES.store(table.boot_services, Ordering::Release);

  Ok(())
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the GOP adapter borrows the firmware system table and its firmware-owned handle buffer"
  )
)]
fn find_graphics(system: *const SystemTable) -> Result<Option<Graphics>, Never> {
  // SAFETY: efi_main passes the live UEFI system table before boot services exit.
  // SAFETY REVIEW: owner=firmware display discovery | bounds=one supplied system table | lifetime=before boot services exit | synchronization=boot CPU read only
  let table = unsafe { &*system };
  // SAFETY: the live system table references the firmware boot-services table.
  // SAFETY REVIEW: owner=UEFI system table | bounds=one boot services table | lifetime=before handoff | synchronization=synchronous firmware calls on boot CPU
  let services = unsafe { &*table.boot_services };
  let Ok(console) = graphics_on(services, table.console_out_handle);

  match console {
    Some(graphics) => return Ok(Some(graphics)),
    None => {}
  }

  graphics_handles(table, services)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the GOP adapter borrows the firmware system table and its firmware-owned handle buffer"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit096_no_unchecked_memory",
  expect(
    explicit096_no_unchecked_memory,
    reason = "successful LocateHandleBuffer supplies count initialized handles in one live pool buffer"
  )
)]
fn graphics_handles(
  table: &SystemTable,
  services: &BootServices,
) -> Result<Option<Graphics>, Never> {
  let mut count = 0_u64;
  let mut handles = ptr::null();
  let status = (services.locate_handle_buffer)(
    BY_PROTOCOL,
    &GRAPHICS_OUTPUT,
    ptr::null(),
    &mut count,
    &mut handles,
  );

  let candidates = match (status, ptr::NonNull::new(handles.cast_mut())) {
    (SUCCESS, Some(allocation)) => allocation.as_ptr(),
    _unavailable => return Ok(None),
  };

  let found = match checked_index(count) {
    Ok(length) => {
      // SAFETY: success gives one firmware allocation with length initialized handles, retained through the search.
      // SAFETY REVIEW: owner=firmware handle search | bounds=length handles from successful locate | lifetime=until search releases allocation | synchronization=exclusive result buffer
      let listed = unsafe { slice::from_raw_parts(candidates, length) };
      let Ok(found) = scan_graphics(services, listed, table.console_out_handle);

      found
    }
    Err(_wide) => None,
  };
  let _released = (services.free_pool)(candidates.cast());

  Ok(found)
}

fn scan_graphics(
  services: &BootServices,
  candidates: &[*const c_void],
  console: *const c_void,
) -> Result<Option<Graphics>, Never> {
  for &handle in candidates {
    match Equality::from(handle == console) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    let Ok(candidate) = graphics_on(services, handle);

    match candidate {
      Some(graphics) => return Ok(Some(graphics)),
      None => {}
    }
  }

  Ok(None)
}

fn graphics_on(
  services: &BootServices,
  handle: *const c_void,
) -> Result<Option<Graphics>, Never> {
  let verified = match ptr::NonNull::new(handle.cast_mut()) {
    Some(pointer) => pointer.as_ptr().cast_const(),
    None => return Ok(None),
  };

  let mut output: *const GraphicsOutput = ptr::null();
  let status = (services.handle_protocol)(verified, &GRAPHICS_OUTPUT, &mut output);

  match status {
    SUCCESS => {}
    _ => return Ok(None),
  }

  active_graphics(output)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "successful HandleProtocol temporarily lends GOP, the current mode pointer and its size-checked info"
  )
)]
fn active_graphics(output: *const GraphicsOutput) -> Result<Option<Graphics>, Never> {
  // SAFETY: a successful lookup supplies the firmware's GOP and its active mode until boot services exit.
  // SAFETY REVIEW: owner=firmware graphics protocol | bounds=one optional protocol and active mode | lifetime=during mode discovery | synchronization=no concurrent mode changes
  let available = unsafe { output.as_ref().and_then(|gop| gop.mode.as_ref()) };
  let mode = match available {
    Some(mode) => mode,
    None => return Ok(None),
  };

  graphics_information(mode)
}

fn graphics_information(mode: &GraphicsMode) -> Result<Option<Graphics>, Never> {
  match u64::try_from(size_of::<ModeInformation>()) {
    Ok(required) => match mode.information_size.cmp(&required) {
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
      core::cmp::Ordering::Less => return Ok(None),
    },
    Err(_wide) => return Ok(None),
  }

  read_graphics(mode)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "successful HandleProtocol temporarily lends GOP, the current mode pointer and its size-checked info"
  )
)]
fn read_graphics(mode: &GraphicsMode) -> Result<Option<Graphics>, Never> {
  // SAFETY: GOP reports the size of this mode's information structure, checked above.
  // SAFETY REVIEW: owner=active GOP mode | bounds=one checked mode information structure | lifetime=current mode inspection | synchronization=read only before handoff
  let parameters = unsafe { mode.information.as_ref() };
  let information = match parameters {
    Some(information) => information,
    None => return Ok(None),
  };
  framebuffer(mode, information)
}

fn framebuffer(
  mode: &GraphicsMode,
  information: &ModeInformation,
) -> Result<Option<Graphics>, Never> {
  let base = mode.frame_buffer_base;
  let pixels = mode.frame_buffer_size.div_euclid(BYTES_IN_A_PIXEL);

  match (
    information.pixel_format,
    base,
    base.is_multiple_of(BYTES_IN_A_PIXEL),
  ) {
    (RED_GREEN_BLUE | BLUE_GREEN_RED, 1.., true) => {
      let Ok(geometry) = framebuffer_geometry(information, pixels);
      Ok(geometry.map(|panel| Graphics {
        base,
        pixels,
        panel,
        channels: match information.pixel_format {
          RED_GREEN_BLUE => console_operating_system_consoleos::display::Channels::RedFirst,
          _ => console_operating_system_consoleos::display::Channels::BlueFirst,
        },
      }))
    }
    _ => Ok(None),
  }
}

fn framebuffer_geometry(
  information: &ModeInformation,
  pixels: u64,
) -> Result<Option<Panel>, Never> {
  let stride = u64::from(information.pixels_per_scan_line);
  let height = u64::from(information.vertical_resolution);
  let width = u64::from(information.horizontal_resolution);
  let needed = stride.within_limits_multiply(height);

  match (width, height, stride >= width, needed <= pixels) {
    (1.., 1.., true, true) => Ok(Some(Panel {
      width: Pixels(width),
      height: Pixels(height),
      scan_line: Pixels(stride),
    })),
    _ => Ok(None),
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "ExitBootServices must be called through the live firmware table with its latest map key"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit069_lock_discipline",
  expect(
    explicit069_lock_discipline,
    reason = "Acquire reads the boot table published by borrow"
  )
)]
fn finish_boot_services(image: *const c_void) -> Result<MemoryMap<'static>, FirmwareError> {
  let services = BOOT_SERVICES.load(Ordering::Acquire);
  handoff::finish(
    &BOOT_SERVICES,
    |buffer| read(services, buffer),
    |key| {
      // SAFETY: the live table and its latest key come from the immediately preceding map read.
      // SAFETY REVIEW: owner=boot image | bounds=current map key and matching image handle | lifetime=final handoff attempt | synchronization=boot CPU immediately after map read
      unsafe { ((*services).exit_boot_services)(image, key) }
    },
  )
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "GetMemoryMap writes the size and key through the firmware ABI into the buffer owned by this call"
  )
)]
fn read(services: *mut BootServices, buffer: &mut [u8]) -> Result<MapReply, FirmwareError> {
  let size = u64::try_from(buffer.len())
    .map_err(|_too_wide| FirmwareError::Memory(MemoryError::Overflow))?;
  let mut reading = Reading {
    size,
    key: 0,
    descriptor_size: 0,
  };
  let mut version = 0_u32;
  let output = match buffer {
    [] => ptr::null_mut(),
    [_, ..] => buffer.as_mut_ptr(),
  };

  // SAFETY: the output has `size` writable bytes. A null pointer with size zero asks only for the required size.
  // SAFETY REVIEW: owner=boot memory map reader | bounds=size writable bytes or null sizing query | lifetime=synchronous firmware call | synchronization=exclusive output and descriptor arguments
  let status = unsafe {
    ((*services).get_memory_map)(
      &mut reading.size,
      output,
      &mut reading.key,
      &mut reading.descriptor_size,
      &mut version,
    )
  };

  memory_map_status(reading, status)
}

fn memory_map_status(reading: Reading, status: u64) -> Result<MapReply, FirmwareError> {
  match status {
    SUCCESS => Ok(MapReply::Ready(reading)),
    BUFFER_TOO_SMALL => Ok(MapReply::NeedsBuffer(reading.size)),
    failure => Err(FirmwareError::MemoryMap(failure)),
  }
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the firmware global-allocation adapter calls AllocatePool through the table borrowed before handoff"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit069_lock_discipline",
  expect(
    explicit069_lock_discipline,
    reason = "Acquire observes the live table published by boot or the null pointer published at handoff"
  )
)]
fn allocate_from_pool(layout: Layout) -> Result<*mut u8, Never> {
  let services = BOOT_SERVICES.load(Ordering::Acquire);
  let Ok(alignment) = console_core_number_conversion::fixed_index(layout.align());
  let Ok(bytes) = console_core_number_conversion::fixed_index(layout.size());
  let table = match (ptr::NonNull::new(services), alignment.cmp(&POOL_ALIGNMENT)) {
    (Some(table), core::cmp::Ordering::Less | core::cmp::Ordering::Equal) => table.as_ptr(),
    (None, _) | (_, core::cmp::Ordering::Greater) => return Ok(ptr::null_mut()),
  };

  let mut at = ptr::null_mut();
  // SAFETY: The firmware's boot services table stays live until handoff,
  // and `at` is writable storage for the allocation pointer.
  // SAFETY REVIEW: owner=firmware pool | bounds=requested bytes and one writable pointer slot | lifetime=until free or retained at handoff | synchronization=boot allocator lock
  let status = unsafe { ((*table).allocate_pool)(LOADER_DATA, bytes, &mut at) };

  Ok(match status {
    SUCCESS => at,
    _ => ptr::null_mut(),
  })
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "only this firmware allocator adapter returns live firmware allocations to FreePool"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit069_lock_discipline",
  expect(
    explicit069_lock_discipline,
    reason = "Acquire observes the table publication or its removal once firmware services have exited"
  )
)]
fn free_from_pool(at: *mut u8) -> Result<(), Never> {
  let services = BOOT_SERVICES.load(Ordering::Acquire);

  match ptr::NonNull::new(services) {
    None => {}
    Some(table) => {
      // SAFETY: `at` came from `allocate_pool` on this same table, which is still there because it has not been emptied.
      // SAFETY REVIEW: owner=firmware pool | bounds=one pointer returned by this allocator | lifetime=before boot services retire | synchronization=allocator lock excludes phase changes
      let _status = unsafe { ((*table.as_ptr()).free_pool)(at) };
    }
  }

  Ok(())
}
