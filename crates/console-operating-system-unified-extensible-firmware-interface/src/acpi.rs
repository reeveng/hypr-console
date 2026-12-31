//! ACPI tables handed over by UEFI. The xHCI driver uses the IVRS requester
//! scopes to determine whether AMD-Vi can translate a controller's DMA.

use console_core_computer_concepts::Equality;
use core::cmp::Ordering;
use core::slice;

use console_core_state_machine::portable::Effect;

const MAX_SIZE: u32 = 65_536;
const HEADER_SIZE: u32 = 36;

#[derive(Clone, Copy)]
pub(super) struct Root(pub(super) u64);

#[derive(Debug)]
pub(super) enum Error {
  Address,
  Checksum,
  Length,
  Signature,
}

impl core::fmt::Display for Error {
  fn fmt(&self, out: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    out.write_str(match self {
      Self::Address => "invalid ACPI table address",
      Self::Checksum => "invalid ACPI table checksum",
      Self::Length => "invalid ACPI table length",
      Self::Signature => "invalid ACPI root signature",
    })
  }
}

#[must_use = "run against the firmware ACPI root"]
pub(super) fn input_output_virtualization_table()
-> impl Effect<Option<&'static [u8]>, Error, Root> {
  |root: &mut Root| root.find(b"IVRS")
}

#[cfg(any(
  feature = "native-ipc-benchmark",
  feature = "native-interaction-benchmark",
  feature = "installed-generation"
))]
#[must_use = "run against the firmware ACPI root"]
pub(super) fn high_precision_event_timer_address() -> impl Effect<Option<u64>, Error, Root> {
  |root: &mut Root| {
    let found = root.find(b"HPET")?;
    let hpet = match found {
      Some(hpet) => hpet,
      None => return Ok(None),
    };
    let (space, address) = match hpet.get(40..52) {
      Some([space, _, 0, _, a, b, c, d, e, f, g, h]) => {
        (*space, u64::from_le_bytes([*a, *b, *c, *d, *e, *f, *g, *h]))
      }
      Some(_) | None => return Err(Error::Length),
    };

    checked_timer_address(space, address)
  }
}

#[cfg(any(
  feature = "native-ipc-benchmark",
  feature = "native-interaction-benchmark",
  feature = "installed-generation"
))]
fn checked_timer_address(space: u8, address: u64) -> Result<Option<u64>, Error> {
  match (space, address, address.is_multiple_of(4096)) {
    (0, 1.., true) => Ok(Some(address)),
    _ => Err(Error::Address),
  }
}

impl Root {
  fn find(self, wanted: &[u8; 4]) -> Result<Option<&'static [u8]>, Error> {
    let prefix = bytes(self.0, HEADER_SIZE);
    let rsdp = prefix?;
    let header = rsdp.first_chunk::<36>().ok_or(Error::Length);
    let complete = header?;
    let (revision, length, address) = match *complete {
      [
        b'R',
        b'S',
        b'D',
        b' ',
        b'P',
        b'T',
        b'R',
        b' ',
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        revision,
        _,
        _,
        _,
        _,
        len_a,
        len_b,
        len_c,
        len_d,
        a,
        b,
        c,
        e,
        f,
        g,
        h,
        i,
        _,
        _,
        _,
        _,
      ] => (
        revision,
        u32::from_le_bytes([len_a, len_b, len_c, len_d]),
        u64::from_le_bytes([a, b, c, e, f, g, h, i]),
      ),
      _ => return Err(Error::Signature),
    };

    legacy_root(rsdp)?;

    self.checked_root(wanted, revision, length, address)
  }

  fn checked_root(
    self,
    wanted: &[u8; 4],
    revision: u8,
    length: u32,
    address: u64,
  ) -> Result<Option<&'static [u8]>, Error> {
    match revision {
      2.. => {}
      _ => return Err(Error::Signature),
    }

    let full_checksum = bytes(self.0, length);
    extended_root(wanted, address, full_checksum)
  }
}

fn legacy_root(rsdp: &[u8]) -> Result<(), Error> {
  let short_checksum = rsdp.get(..20).ok_or(Error::Length);
  let legacy = short_checksum?;
  let () = checksum(legacy)?;
  Ok(())
}

fn extended_root(
  wanted: &[u8; 4],
  address: u64,
  full_checksum: Result<&[u8], Error>,
) -> Result<Option<&'static [u8]>, Error> {
  let extended = full_checksum?;
  let () = checksum(extended)?;
  let (signature, xsdt) = table(address)?;

  match signature {
    [b'X', b'S', b'D', b'T'] => find_table(xsdt, wanted),
    _ => Err(Error::Signature),
  }
}

fn find_table(bytes: &[u8], wanted: &[u8; 4]) -> Result<Option<&'static [u8]>, Error> {
  let body = bytes.get(36..).ok_or(Error::Length);
  let entries = body?;
  let (addresses, tail) = entries.as_chunks::<8>();

  match tail {
    [] => {}
    _ => return Err(Error::Length),
  }

  find_signature(wanted, addresses)
}

fn find_signature(
  wanted: &[u8; 4],
  addresses: &[[u8; 8]],
) -> Result<Option<&'static [u8]>, Error> {
  for encoded in addresses {
    let address = u64::from_le_bytes(*encoded);
    let prefix = bytes_at(address, 4)?;

    match Equality::from(prefix == wanted) {
      Equality::Equal => {
        let (_, found) = table(address)?;

        return Ok(Some(found));
      }
      Equality::Unequal => {}
    }
  }

  Ok(None)
}

fn table(address: u64) -> Result<([u8; 4], &'static [u8]), Error> {
  let header = bytes_at(address, HEADER_SIZE)?;
  let prefix = header.first_chunk::<8>().ok_or(Error::Length);
  let signature_length = prefix?;
  let [a, b, c, d, low, mid, high, top] = *signature_length;
  let length = u32::from_le_bytes([low, mid, high, top]);

  let data = bytes(address, length)?;
  let () = checksum(data)?;

  Ok(([a, b, c, d], data))
}

fn bytes(address: u64, length: u32) -> Result<&'static [u8], Error> {
  match length.cmp(&HEADER_SIZE) {
    Ordering::Equal | Ordering::Greater => bytes_at(address, length),
    Ordering::Less => Err(Error::Length),
  }
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the firmware address and validated byte length become a Rust pointer and slice only here"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit096_no_unchecked_memory",
  expect(
    explicit096_no_unchecked_memory,
    reason = "the validated range comes from the UEFI configuration table or ACPI SDT, which UEFI keeps mapped and reserves in the memory map"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this is the boundary that borrows raw firmware memory as a bounded ACPI table"
  )
)]
fn bytes_at(address: u64, length: u32) -> Result<&'static [u8], Error> {
  match (
    address,
    address.checked_add(u64::from(length)),
    length.cmp(&MAX_SIZE),
  ) {
    (1.., Some(_end), Ordering::Less | Ordering::Equal) => {}
    (0, _, _) | (_, None, _) | (_, _, Ordering::Greater) => return Err(Error::Address),
  }

  let decoded_address = usize::try_from(address).map_err(|_error| Error::Address);
  let base = decoded_address?;
  let decoded_length = usize::try_from(length).map_err(|_error| Error::Length);
  let count = decoded_length?;

  // SAFETY: the validated firmware table serves immutable bytes, identity mapped and kept reserved for the kernel's lifetime.
  // SAFETY REVIEW: owner=firmware ACPI reservation | bounds=validated table length from the mapped base | lifetime=kernel lifetime | synchronization=read-only table held outside the heap
  Ok(unsafe { slice::from_raw_parts(core::ptr::with_exposed_provenance(base), count) })
}

fn checksum(bytes: &[u8]) -> Result<(), Error> {
  match bytes.iter().copied().fold(0_u8, u8::wrapping_add) {
    0 => Ok(()),
    _ => Err(Error::Checksum),
  }
}

#[doc = "Recognize only the Q35 fixed power button and its known PM1 status port."]
#[cfg(feature = "installed-generation")]
pub(super) fn q35_power_button(root: Root) -> Result<Option<()>, Error> {
  let table = {
    let optional_table = root.find(b"FACP")?;

    match optional_table {
      Some(matched_table) => matched_table,
      None => return Ok(None),
    }
  };

  match (
    table.get(10..16),
    table.get(56..60),
    table.get(88),
    table.get(112).map(|flags| flags & 0x10),
  ) {
    (Some(b"BOCHS "), Some([0, 6, 0, 0]), Some(4), Some(0)) => Ok(Some(())),
    _ => Ok(None),
  }
}
