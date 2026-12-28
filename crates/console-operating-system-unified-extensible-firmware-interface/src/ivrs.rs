//! The IVRS describes which AMD-Vi unit owns each PCI requester. This boot
//! path supports a single unit on PCI segment zero. A USB requester must
//! appear directly in its scope. An IVMD reservation needs a platform
//! mapping that survives handoff, so that configuration stays with firmware.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use core::fmt;

#[derive(Clone, Copy)]
pub(super) struct Requester(pub(super) u16);

#[derive(Clone, Copy)]
pub(super) struct Ivrs<'a>(&'a [u8]);

#[derive(Clone, Copy)]
pub(super) struct Unit<'a> {
  pub(super) registers: u64,
  device: u16,
  kind: u8,
  scope: &'a [u8],
}

#[derive(Debug)]
pub(super) enum Error {
  Length,
  MultipleUnits,
  FirmwareMemory,
  Unsupported,
}

impl fmt::Display for Error {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str(match self {
      Self::Length => "truncated IVRS block",
      Self::MultipleUnits => "IVRS describes multiple AMD-Vi units",
      Self::FirmwareMemory => "IVRS describes firmware DMA memory reservations",
      Self::Unsupported => "unsupported IVRS segment or requester scope",
    })
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Coverage {
  Assigned,
  Skipped,
}

struct Block<'a> {
  kind: u8,
  device: u16,
  bytes: &'a [u8],
}

impl<'a> Ivrs<'a> {
  pub(super) fn new(table: &'a [u8]) -> Result<Self, Error> {
    let body = table.get(48..).ok_or(Error::Length);
    let blocks = body?;

    Ok(Self(blocks))
  }

  pub(super) fn unit(self) -> Result<Option<Unit<'a>>, Error> {
    let mut selected: Option<Unit<'a>> = None;
    let mut remaining = self.0;

    for _record in 0..=16_384_u32 {
      let action = consider(&mut selected, &mut remaining)?;

      match action {
        Walk::Continue => {}
        Walk::Finished => return Ok(selected),
      }
    }

    Err(Error::Length)
  }
}

enum UnitStep<'a> {
  Done,
  Skip,
  Found(Unit<'a>),
}

enum Walk {
  Continue,
  Finished,
}

fn same_unit<'a>(previous: Unit<'a>, candidate: Unit<'a>) -> Result<Option<Unit<'a>>, Error> {
  match (
    (previous.registers, previous.device) == (candidate.registers, candidate.device),
    previous.kind >= candidate.kind,
  ) {
    (false, _) => Err(Error::MultipleUnits),
    (true, true) => Ok(Some(previous)),
    (true, false) => Ok(Some(candidate)),
  }
}

fn prefer<'a>(
  selected: Option<Unit<'a>>,
  candidate: Unit<'a>,
) -> Result<Option<Unit<'a>>, Error> {
  match selected {
    None => Ok(Some(candidate)),
    Some(previous) => same_unit(previous, candidate),
  }
}

fn step_of<'a>(candidate_block: Option<Block<'a>>) -> Result<UnitStep<'a>, Error> {
  let block = match candidate_block {
    Some(found) => found,
    None => return Ok(UnitStep::Done),
  };
  let hardware = block.hardware()?;

  match hardware {
    Some(candidate) => Ok(UnitStep::Found(candidate)),
    None => Ok(UnitStep::Skip),
  }
}

fn keep<'a>(selected: &mut Option<Unit<'a>>, candidate: Unit<'a>) -> Result<(), Error> {
  let chosen = prefer(*selected, candidate)?;
  *selected = chosen;

  Ok(())
}

fn apply_step<'a>(selected: &mut Option<Unit<'a>>, step: UnitStep<'a>) -> Result<Walk, Error> {
  match step {
    UnitStep::Done => Ok(Walk::Finished),
    UnitStep::Skip => Ok(Walk::Continue),
    UnitStep::Found(candidate) => {
      keep(selected, candidate)?;

      Ok(Walk::Continue)
    }
  }
}

fn consider<'a>(
  selected: &mut Option<Unit<'a>>,
  remaining: &mut &'a [u8],
) -> Result<Walk, Error> {
  let next = take_block(remaining)?;
  let step = step_of(next)?;

  apply_step(selected, step)
}

impl<'a> Block<'a> {
  fn hardware(self) -> Result<Option<Unit<'a>>, Error> {
    let header = unit_header(self.kind)?;
    let header_end = match header {
      Some(header_end) => header_end,
      None => return Ok(None),
    };
    let registers = registers_of(self.bytes)?;
    let (_, scope) = split(self.bytes, header_end)?;

    Ok(Some(Unit {
      registers,
      device: self.device,
      kind: self.kind,
      scope,
    }))
  }
}

fn registers_of(bytes: &[u8]) -> Result<u64, Error> {
  let header = bytes.first_chunk::<20>().ok_or(Error::Length);
  let fields = header?;
  let [
    _,
    _,
    _,
    _,
    _,
    _,
    _,
    _,
    a,
    b,
    c,
    d,
    e,
    f,
    g,
    h,
    lower,
    upper,
    _,
    _,
  ] = *fields;
  let registers = u64::from_le_bytes([a, b, c, d, e, f, g, h]);
  let segment = u16::from_le_bytes([lower, upper]);
  aligned_unit(segment, registers)?;

  Ok(registers)
}

fn unit_header(kind: u8) -> Result<Option<u16>, Error> {
  match kind {
    0x10 => Ok(Some(24)),
    0x11 | 0x40 => Ok(Some(40)),
    0x20..=0x22 => Err(Error::FirmwareMemory),
    _ => Ok(None),
  }
}

fn aligned_unit(segment: u16, registers: u64) -> Result<(), Error> {
  match (segment, registers) {
    (0, 1..) => registers
      .is_multiple_of(16_384)
      .then_some(())
      .ok_or(Error::Unsupported),
    _ => Err(Error::Unsupported),
  }
}

#[derive(Clone, Copy)]
enum Range {
  Direct(u16),
  Aliased(u16),
  Closed,
}

impl Range {
  fn close(self, end: u16, requester: Requester) -> Result<Option<Coverage>, Error> {
    let (start, coverage) = match self {
      Self::Direct(start) => (start, Coverage::Assigned),
      Self::Aliased(start) => (start, Coverage::Skipped),
      Self::Closed => return Err(Error::Unsupported),
    };

    Ok((start..=end).contains(&requester.0).then_some(coverage))
  }
}

struct Seen<'a> {
  coverage: &'a mut Coverage,
  range: &'a mut Range,
  bytes: &'a [u8],
  kind: u8,
  device: u16,
  requester: Requester,
}

enum ScopeWalk {
  Continue,
  Finished(Coverage),
}

impl Unit<'_> {
  pub(super) fn covers(self, requester: Requester) -> Result<Coverage, Error> {
    let mut entries = self.scope;
    let mut coverage = Coverage::Skipped;
    let mut range = Range::Closed;

    for _record in 0..=16_384_u32 {
      let action = walk_entry(&mut entries, &mut coverage, &mut range, requester)?;

      match action {
        ScopeWalk::Continue => {}
        ScopeWalk::Finished(final_coverage) => return Ok(final_coverage),
      }
    }

    Err(Error::Length)
  }
}

fn scope_end(entries: &[u8], range: Range, coverage: Coverage) -> Result<Coverage, Error> {
  match (entries.is_empty(), range) {
    (true, Range::Closed) => Ok(coverage),
    (true, Range::Direct(_) | Range::Aliased(_)) | (false, _) => Err(Error::Length),
  }
}

struct ScopeEntry<'a> {
  bytes: &'a [u8],
  kind: u8,
  device: u16,
  tail: &'a [u8],
}

fn read_scope(entries: &[u8]) -> Result<Option<ScopeEntry<'_>>, Error> {
  let header = match entries.first_chunk::<4>() {
    Some(header) => header,
    None => return Ok(None),
  };
  let [kind, low, high, _settings] = *header;
  let device = u16::from_le_bytes([low, high]);
  let size = entry_length(entries, kind)?;
  let (entry, tail) = split(entries, size)?;

  Ok(Some(ScopeEntry {
    bytes: entry,
    kind,
    device,
    tail,
  }))
}

fn walk_entry(
  entries: &mut &[u8],
  coverage: &mut Coverage,
  range: &mut Range,
  requester: Requester,
) -> Result<ScopeWalk, Error> {
  let read = read_scope(entries)?;

  match read {
    Some(ScopeEntry {
      bytes,
      kind,
      device,
      tail,
    }) => {
      *entries = tail;

      after_entry(Seen {
        coverage,
        range,
        bytes,
        kind,
        device,
        requester,
      })
    }
    None => scope_end(entries, *range, *coverage).map(ScopeWalk::Finished),
  }
}

fn after_entry(seen: Seen<'_>) -> Result<ScopeWalk, Error> {
  let applied = apply_entry(seen)?;

  match applied {
    Some(done) => Ok(ScopeWalk::Finished(done)),
    None => Ok(ScopeWalk::Continue),
  }
}

fn assign_device(seen: &mut Seen<'_>) -> Result<(), console_core_never::Never> {
  match Equality::from(seen.device == seen.requester.0) {
    Equality::Equal => *seen.coverage = Coverage::Assigned,
    Equality::Unequal => {}
  }

  Ok(())
}

fn alias_matches(
  fields: &[u8; 8],
  device: u16,
  requester: Requester,
) -> Result<Equality, console_core_never::Never> {
  let [_, _, _, _, _, a, b, _] = *fields;

  Ok(Equality::from(
    [u16::from_le_bytes([a, b]), device].contains(&requester.0),
  ))
}

fn note_alias(seen: &mut Seen<'_>) -> Result<(), console_core_never::Never> {
  *seen.range = match seen.kind {
    0x43 => Range::Aliased(seen.device),
    _ => Range::Closed,
  };
  Ok(())
}

fn alias_entry(seen: &mut Seen<'_>) -> Result<Option<Coverage>, Error> {
  let fields = seen.bytes.first_chunk::<8>().ok_or(Error::Length)?;

  let Ok(matched) = alias_matches(fields, seen.device, seen.requester);

  match matched {
    Equality::Equal => Ok(Some(Coverage::Skipped)),
    Equality::Unequal => {
      let Ok(()) = note_alias(seen);

      Ok(None)
    }
  }
}

fn close_range(seen: &mut Seen<'_>) -> Result<Option<Coverage>, Error> {
  let matched = seen.range.close(seen.device, seen.requester)?;

  match matched {
    Some(Coverage::Assigned) => {
      *seen.coverage = Coverage::Assigned;
      *seen.range = Range::Closed;

      Ok(None)
    }
    Some(Coverage::Skipped) => Ok(Some(Coverage::Skipped)),
    None => {
      *seen.range = Range::Closed;

      Ok(None)
    }
  }
}

fn other_entry(mut seen: Seen<'_>) -> Result<Option<Coverage>, Error> {
  match seen.kind {
    0x42 | 0x43 => alias_entry(&mut seen),
    _ => Ok(None),
  }
}

fn apply_entry(mut seen: Seen<'_>) -> Result<Option<Coverage>, Error> {
  match seen.kind {
    0x01 => {
      *seen.coverage = Coverage::Assigned;

      Ok(None)
    }
    0x02 | 0x46 => {
      let Ok(()) = assign_device(&mut seen);

      Ok(None)
    }
    0x03 | 0x47 => {
      *seen.range = Range::Direct(seen.device);

      Ok(None)
    }
    0x04 => close_range(&mut seen),
    _ => other_entry(seen),
  }
}

fn entry_length(bytes: &[u8], kind: u8) -> Result<u16, Error> {
  match kind {
    0xf0 => {
      let prefix = bytes.first_chunk::<22>().ok_or(Error::Length);
      let fields = prefix?;
      let [.., length] = *fields;

      Ok(22_u16.within_limits_add(u16::from(length)))
    }
    0..=0xbf => Ok(4_u16.wrapping_shl(u32::from(kind.wrapping_shr(6)))),
    _ => Err(Error::Unsupported),
  }
}

fn block_prefix(remaining: &[u8]) -> Result<Option<&[u8; 6]>, Error> {
  match remaining.first_chunk::<6>() {
    Some(prefix) => Ok(Some(prefix)),
    None => match remaining.len() {
      0 => Ok(None),
      1.. => Err(Error::Length),
    },
  }
}

fn long_enough(length: u16) -> Result<(), Error> {
  match ::core::cmp::PartialOrd::partial_cmp(&length, &6) {
    Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => Ok(()),
    Some(::core::cmp::Ordering::Less) | None => Err(Error::Length),
  }
}

fn take_block<'a>(remaining: &mut &'a [u8]) -> Result<Option<Block<'a>>, Error> {
  let start = block_prefix(remaining)?;
  let prefix = match start {
    Some(prefix) => prefix,
    None => return Ok(None),
  };
  let [kind, _, low, high, low_id, high_id] = *prefix;
  let length = u16::from_le_bytes([low, high]);
  long_enough(length)?;
  let (bytes, next) = split(remaining, length)?;
  *remaining = next;

  Ok(Some(Block {
    kind,
    device: u16::from_le_bytes([low_id, high_id]),
    bytes,
  }))
}

fn split(bytes: &[u8], length: u16) -> Result<(&[u8], &[u8]), Error> {
  let Ok(end) = console_core_number_conversion::index(length);
  bytes.split_at_checked(end).ok_or(Error::Length)
}
