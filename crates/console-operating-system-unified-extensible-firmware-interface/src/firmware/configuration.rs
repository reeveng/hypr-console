//! The native Calculator's configuration capability, backed by one UEFI variable.

use core::ffi::c_void;
use core::ptr;

use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_program_runtime::configuration::{Error, File};

use super::{BUFFER_TOO_SMALL, Guid, SUCCESS, Status, SystemTable, TableHeader};

const CALCULATOR: Guid = Guid {
  first: 0x6416_2aaf,
  second: 0xc520,
  third: 0x437e,
  rest: [0xb1, 0x48, 0x0b, 0x32, 0xce, 0x19, 0xd5, 0x76],
};
const NUMBER_FORMAT: [u16; 13] = [78, 117, 109, 98, 101, 114, 70, 111, 114, 109, 97, 116, 0];

const NOT_FOUND: Status = super::ERROR | 14;
const OUT_OF_RESOURCES: Status = super::ERROR | 9;
const DEVICE_ERROR: Status = super::ERROR | 7;
const NON_VOLATILE: u32 = 1;
const BOOTSERVICE_ACCESS: u32 = 2;
const RUNTIME_ACCESS: u32 = 4;
const ATTRIBUTES: u32 = NON_VOLATILE | BOOTSERVICE_ACCESS | RUNTIME_ACCESS;

type GetVariable =
  extern "efiapi" fn(*const u16, *const Guid, *mut u32, *mut u64, *mut u8) -> Status;
type SetVariable = extern "efiapi" fn(*const u16, *const Guid, u32, u64, *const u8) -> Status;

#[repr(C)]
struct RuntimeServices {
  header: TableHeader,
  get_time: *const c_void,
  set_time: *const c_void,
  get_wakeup_time: *const c_void,
  set_wakeup_time: *const c_void,
  set_virtual_address_map: *const c_void,
  convert_pointer: *const c_void,
  get_variable: GetVariable,
  get_next_variable: *const c_void,
  set_variable: SetVariable,
}

const _: () = {
  assert!(core::mem::offset_of!(RuntimeServices, get_variable) == 72);
  assert!(core::mem::offset_of!(RuntimeServices, set_variable) == 88);
};

pub struct Calculator(Option<(GetVariable, SetVariable)>);

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this UEFI adapter borrows the system table supplied by efi_main and copies the runtime variable entry points"
  )
)]
pub(crate) fn calculator(system: *const SystemTable) -> Result<Calculator, Never> {
  // SAFETY: efi_main receives the live UEFI system table. Its runtime services
  // table and the entry points copied here remain mapped at physical addresses.
  // SAFETY REVIEW: owner=UEFI runtime variable service | bounds=one runtime table and its variable function pointers | lifetime=retained physical runtime mapping | synchronization=copied by the boot CPU before handover
  let services = unsafe {
    system
      .as_ref()
      .and_then(|table| table.runtime_services.cast::<RuntimeServices>().as_ref())
  };

  Ok(Calculator(
    services.map(|table| (table.get_variable, table.set_variable)),
  ))
}

impl File for Calculator {
  fn read<const N: usize>(&mut self) -> Result<Option<[u8; N]>, Error> {
    let (get, _) = self.0.ok_or(Error::Unavailable)?;
    let Ok(capacity) = fixed_index(N);
    let mut size = capacity;
    let mut data = [0; N];
    let status = get(
      NUMBER_FORMAT.as_ptr(),
      ptr::from_ref(&CALCULATOR),
      ptr::null_mut(),
      &mut size,
      data.as_mut_ptr(),
    );

    match (status, size == capacity) {
      (SUCCESS, true) => Ok(Some(data)),
      (SUCCESS | BUFFER_TOO_SMALL, _) => Err(Error::InvalidData),
      (NOT_FOUND, _) => Ok(None),
      _ => Err(Error::Unavailable),
    }
  }

  fn replace(&mut self, bytes: &[u8]) -> Result<(), Error> {
    match bytes {
      [] => return Err(Error::InvalidData),
      [_, ..] => {}
    }

    let (_, set) = self.0.ok_or(Error::Unavailable)?;
    let Ok(size) = fixed_index(bytes.len());
    let status = set(
      NUMBER_FORMAT.as_ptr(),
      ptr::from_ref(&CALCULATOR),
      ATTRIBUTES,
      size,
      bytes.as_ptr(),
    );

    check_response(status)
  }
}

fn check_response(status: u64) -> Result<(), Error> {
  match status {
    SUCCESS => Ok(()),
    OUT_OF_RESOURCES => Err(Error::Full),
    DEVICE_ERROR => Err(Error::DurabilityUnknown),
    _ => Err(Error::Unavailable),
  }
}
