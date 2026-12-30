//! Huffman tables: the standard ones, the ones a segment carries, and the ones made to fit a text region.
//!
//! A table is a list of lines, each a range of values, the length of the prefix that says it and how many
//! bits follow to say where in the range. Codes of one length are handed out in the order the lines are
//! listed (B.3), and decoding walks a tree of them one bit at a time.

use alloc::vec;
use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;

use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

use crate::error::DecodeError;
use crate::reading::Reader;
use crate::standard::Standard;

const LONGEST_PREFIX: u32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
  Range,
  Lower,
  OutOfBand,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Line {
  pub(crate) low: i32,
  pub(crate) prefix: u8,
  pub(crate) range: u8,
  pub(crate) kind: Kind,
}

#[derive(Debug, Clone, Copy)]
enum Node {
  Branch { zero: Option<u32>, one: Option<u32> },
  Leaf(Line),
}

#[derive(Debug, Clone)]
pub(crate) struct HuffmanTable {
  nodes: Vec<Node>,
}

impl HuffmanTable {
  pub(crate) fn standard(which: Standard) -> Result<HuffmanTable, DecodeError> {
    let Ok(lines) = which.lines();

    HuffmanTable::build(lines)
  }

  pub(crate) fn uniform(symbols: u32, length: u8) -> Result<HuffmanTable, DecodeError> {
    let mut lines = Vec::new();

    for value in 0..symbols {
      let low = i32::try_from(value).map_err(|_| DecodeError::Overflow)?;

      lines.push(Line {
        low,
        prefix: length,
        range: 0,
        kind: Kind::Range,
      });
    }

    HuffmanTable::build(&lines)
  }

  pub(crate) fn build(lines: &[Line]) -> Result<HuffmanTable, DecodeError> {
    let codes = assign(lines)?;
    let mut nodes = vec![Node::Branch {
      zero: None,
      one: None,
    }];

    for (line, code) in lines.iter().zip(codes) {
      match line.prefix {
        0 => {}
        _ => insert(&mut nodes, line, code)?,
      }
    }

    Ok(HuffmanTable { nodes })
  }

  pub(crate) fn decode(&self, reader: &mut Reader<'_>) -> Result<Option<i32>, DecodeError> {
    let mut at = 0u32;

    for _step in 0..=LONGEST_PREFIX {
      let Ok(slot) = index(at);

      match self.nodes.get(slot) {
        Some(Node::Branch { zero, one }) => {
          let following = Self::decode_branch(reader, zero, one)?;

          at = following;
        }
        Some(Node::Leaf(line)) => return value(line, reader),
        None => return Err(DecodeError::InvalidHuffmanCode),
      }
    }

    Err(DecodeError::InvalidHuffmanCode)
  }

  fn decode_branch(
    reader: &mut Reader<'_>,
    zero: &Option<u32>,
    one: &Option<u32>,
  ) -> Result<u32, DecodeError> {
    let bit = reader.bit()?;
    let next = match bit {
      0 => zero,
      _ => one,
    };
    (*next).ok_or(DecodeError::InvalidHuffmanCode)
  }

  pub(crate) fn decode_in_band(&self, reader: &mut Reader<'_>) -> Result<i32, DecodeError> {
    let decoded = self.decode(reader)?;

    decoded.ok_or(DecodeError::UnexpectedOutOfBand)
  }

  pub(crate) fn read_custom(reader: &mut Reader<'_>) -> Result<HuffmanTable, DecodeError> {
    let flags = reader.byte()?;
    let prefix_bits = u32::from(flags.wrapping_shr(1) & 7).within_limits_add(1);
    let range_bits = u32::from(flags.wrapping_shr(4) & 7).within_limits_add(1);
    let minimum = reader.i32()?;
    let maximum = reader.i32()?;
    let mut lines = Vec::new();
    let mut low = minimum;
    let Ok(budget) = reader.remaining();

    let bits = budget
      .checked_mul(8)
      .ok_or(DecodeError::InvalidHuffmanCode)?;

    for _line in 0..bits {
      match ::core::cmp::PartialOrd::partial_cmp(&(low), &(maximum)) {
        Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => break,
        Some(::core::cmp::Ordering::Less) => {
          let prefix = prefix_in(reader, prefix_bits)?;
          let advanced = Self::read_line(reader, range_bits, &mut lines, low, prefix)?;

          low = advanced;
        }
      }
    }

    let below = minimum
      .checked_sub(1)
      .ok_or(DecodeError::InvalidHuffmanCode)?;
    let lower = prefix_in(reader, prefix_bits)?;
    let upper = prefix_in(reader, prefix_bits)?;

    lines.push(Line {
      low: below,
      prefix: lower,
      range: 32,
      kind: Kind::Lower,
    });
    lines.push(Line {
      low,
      prefix: upper,
      range: 32,
      kind: Kind::Range,
    });

    Self::read_lines(reader, flags, prefix_bits, &mut lines)
  }

  fn read_line(
    reader: &mut Reader<'_>,
    range_bits: u32,
    lines: &mut Vec<Line>,
    low: i32,
    prefix: u8,
  ) -> Result<i32, DecodeError> {
    let range = prefix_in(reader, range_bits)?;
    let size = 1i64
      .checked_shl(u32::from(range))
      .ok_or(DecodeError::InvalidHuffmanCode)?;
    let next = i64::from(low)
      .checked_add(size)
      .ok_or(DecodeError::InvalidHuffmanCode)?;

    lines.push(Line {
      low,
      prefix,
      range,
      kind: Kind::Range,
    });
    i32::try_from(next).map_err(|_| DecodeError::InvalidHuffmanCode)
  }

  fn read_lines(
    reader: &mut Reader<'_>,
    flags: u8,
    prefix_bits: u32,
    lines: &mut Vec<Line>,
  ) -> Result<HuffmanTable, DecodeError> {
    match flags & 1 {
      0 => {}
      _ => {
        let prefix = prefix_in(reader, prefix_bits)?;

        lines.push(Line {
          low: 0,
          prefix,
          range: 0,
          kind: Kind::OutOfBand,
        });
      }
    }

    HuffmanTable::build(lines)
  }
}

pub(crate) fn prefix_of(bits: u32) -> Result<u8, Never> {
  fitted::<_, u8>(bits)
}

fn prefix_in(reader: &mut Reader<'_>, count: u32) -> Result<u8, DecodeError> {
  let taken = reader.bits(count)?;
  let Ok(prefix) = prefix_of(taken);

  Ok(prefix)
}

fn assign(lines: &[Line]) -> Result<Vec<u32>, DecodeError> {
  let longest = assign_longest(lines)?;

  let Ok(width) = index(longest.within_limits_add(1));
  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "the measured prefix length is checked against LONGEST_PREFIX before allocating one count per length including zero"
    )
  )]
  let mut counts = vec![0u32; width];

  let codes = assign_for_codes(lines, longest, &mut counts)?;

  Ok(codes)
}

fn assign_for_codes(
  lines: &[Line],
  longest: u32,
  counts: &mut Vec<u32>,
) -> Result<Vec<u32>, DecodeError> {
  let mut codes = assign_codes(lines, counts)?;
  let mut first = 0u32;

  for length in 1..=longest {
    let Ok(below) = index(length.within_limits_subtract(1));
    let held = counts
      .get(below)
      .copied()
      .ok_or(DecodeError::InvalidHuffmanCode)?;

    let doubled = first
      .within_limits_add(held)
      .checked_mul(2)
      .ok_or(DecodeError::InvalidHuffmanCode)?;

    first = doubled;

    let mut next = first;

    assign_code(lines, &mut codes, length, &mut next)?;
  }

  Ok(codes)
}

fn assign_longest(lines: &[Line]) -> Result<u32, DecodeError> {
  let longest = match lines.iter().map(|line| u32::from(line.prefix)).max() {
    Some(longest) => longest,
    None => 0,
  };

  match ::core::cmp::PartialOrd::partial_cmp(&(longest), &(LONGEST_PREFIX)) {
    Some(::core::cmp::Ordering::Greater) => return Err(DecodeError::PrefixTooLong),
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
  }

  Ok(longest)
}

fn assign_codes(lines: &[Line], counts: &mut Vec<u32>) -> Result<Vec<u32>, DecodeError> {
  for line in lines {
    let Ok(length) = index(line.prefix);

    match counts.get_mut(length) {
      Some(count) => *count = count.within_limits_add(1),
      None => return Err(DecodeError::InvalidHuffmanCode),
    }
  }

  match counts.first_mut() {
    Some(count) => *count = 0,
    None => return Err(DecodeError::InvalidHuffmanCode),
  }

  let codes = vec![0u32; lines.len()];
  Ok(codes)
}

fn assign_code(
  lines: &[Line],
  codes: &mut Vec<u32>,
  length: u32,
  next: &mut u32,
) -> Result<(), DecodeError> {
  for (line, code) in lines.iter().zip(codes.iter_mut()) {
    match Equality::from(u32::from(line.prefix) == length) {
      Equality::Equal => {
        let following = next.checked_add(1).ok_or(DecodeError::InvalidHuffmanCode)?;

        *code = *next;
        *next = following;
      }
      Equality::Unequal => {}
    }
  }

  Ok(())
}

fn insert(nodes: &mut Vec<Node>, line: &Line, code: u32) -> Result<(), DecodeError> {
  let mut at = 0u32;

  for place in (0..u32::from(line.prefix)).rev() {
    let bit = code.wrapping_shr(place) & 1;
    let Ok(slot) = index(at);
    let child = match nodes.get(slot) {
      Some(Node::Branch { zero, one }) => {
        let Ok(selected_bit) = insert_bit(bit, zero, one);
        selected_bit
      }
      Some(Node::Leaf(_)) | None => return Err(DecodeError::ConflictingCodes),
    };

    at = match child {
      Some(child_2) => child_2,
      None => {
        let Ok(made) = fitted::<_, u32>(nodes.len());

        nodes.push(Node::Branch {
          zero: None,
          one: None,
        });

        match nodes.get_mut(slot) {
          Some(Node::Branch { zero, one }) => match bit {
            0 => *zero = Some(made),
            _ => *one = Some(made),
          },
          Some(Node::Leaf(_)) | None => return Err(DecodeError::ConflictingCodes),
        }

        made
      }
    };
  }

  insert_slot(nodes, line, at)
}

fn insert_bit(bit: u32, zero: &Option<u32>, one: &Option<u32>) -> Result<Option<u32>, Never> {
  Ok(match bit {
    0 => *zero,
    _ => *one,
  })
}

fn insert_slot(nodes: &mut Vec<Node>, line: &Line, at: u32) -> Result<(), DecodeError> {
  let Ok(slot) = index(at);

  match nodes.get_mut(slot) {
    Some(node) => *node = Node::Leaf(*line),
    None => return Err(DecodeError::ConflictingCodes),
  }

  Ok(())
}

fn value(line: &Line, reader: &mut Reader<'_>) -> Result<Option<i32>, DecodeError> {
  match line.kind {
    Kind::OutOfBand => Ok(None),
    Kind::Range | Kind::Lower => {
      let taken = reader.bits(u32::from(line.range))?;
      let offset = i64::from(taken);
      let low = i64::from(line.low);
      let placed = match line.kind {
        Kind::Lower => low.within_limits_subtract(offset),
        Kind::Range | Kind::OutOfBand => low.within_limits_add(offset),
      };
      value_with_placed(placed)
    }
  }
}

fn value_with_placed(placed: i64) -> Result<Option<i32>, DecodeError> {
  let found = i32::try_from(placed).map_err(|_| DecodeError::InvalidHuffmanCode)?;

  Ok(Some(found))
}

pub(crate) fn symbol_table(
  reader: &mut Reader<'_>,
  symbols: u32,
) -> Result<HuffmanTable, DecodeError> {
  let runs = symbol_table_runs(reader)?;
  let mut lengths: Vec<u8> = Vec::new();
  let Ok(wanted) = index(symbols);

  for _step in 0..symbols {
    match ::core::cmp::PartialOrd::partial_cmp(&(lengths.len()), &(wanted)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => break,
      Some(::core::cmp::Ordering::Less) | None => {}
    }

    let code = runs.decode_in_band(reader)?;

    repeat(&mut lengths, code, reader)?;
  }

  (lengths.len() == wanted)
    .then_some(())
    .ok_or(DecodeError::InvalidHuffmanCode)?;

  let Ok(()) = reader.align();

  let mut lines = Vec::new();

  for (symbol, length) in (0i32..).zip(&lengths) {
    lines.push(Line {
      low: symbol,
      prefix: *length,
      range: 0,
      kind: Kind::Range,
    });
  }

  HuffmanTable::build(&lines)
}

fn symbol_table_runs(reader: &mut Reader<'_>) -> Result<HuffmanTable, DecodeError> {
  let mut run_lines = Vec::new();

  for code in 0..35i32 {
    let prefix = prefix_in(reader, 4)?;

    run_lines.push(Line {
      low: code,
      prefix,
      range: 0,
      kind: Kind::Range,
    });
  }

  HuffmanTable::build(&run_lines)
}

fn repeat(lengths: &mut Vec<u8>, code: i32, reader: &mut Reader<'_>) -> Result<(), DecodeError> {
  let (value, count) = match code {
    0..=31 => {
      let length = u8::try_from(code).map_err(|_| DecodeError::InvalidHuffmanCode)?;

      (length, 1u32)
    }
    32 => {
      let previous = lengths
        .last()
        .copied()
        .ok_or(DecodeError::InvalidHuffmanCode)?;
      let extra = reader.bits(2)?;

      (previous, extra.within_limits_add(3))
    }
    33 => {
      let extra = reader.bits(3)?;

      (0, extra.within_limits_add(3))
    }
    34 => {
      let extra = reader.bits(7)?;

      (0, extra.within_limits_add(11))
    }
    _ => return Err(DecodeError::InvalidHuffmanCode),
  };

  for _copy in 0..count {
    lengths.push(value);
  }

  Ok(())
}
