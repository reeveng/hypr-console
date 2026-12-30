//! Bits read from the lowest of each byte up, and the canonical prefix codes
//! written in them.
//!
//! Deflate and a lossless WebP are both written this way: every field is a
//! run of bits taken from the low end of what is left, and every symbol is a
//! canonical prefix code, the codes the length of each symbol's code makes,
//! read a bit at a time from the low end. `console-core-zip-files` inflates
//! with them and `console-core-webp-files` reads its pixels with them.
//!
//! [`Bits`] keeps up to sixty-four bits in a word, topped up eight bytes at a
//! time and shifted down as they are taken. Fifty-six are always there after
//! a top-up, which is enough for three codes of fifteen bits, or a code and
//! the most extra bits either format puts after one, so a decoder tops up
//! once or twice a symbol. Past the end the word is topped up with nothing.
//! Whether a bit that was never there has been taken is asked by the decoder
//! when it likes -- at a header field, at the end of a row or a block -- and
//! not once a code, and the answer is the stream cut short whatever was made
//! of the bits past its end.
//!
//! A [`Code`] is undone through a table indexed by its next ten bits, which
//! says the symbol and how long its code is; a code longer than that is
//! counted out from the lengths instead. The table is as large as the longest
//! code needs and no larger, so a code of a few symbols is a few entries.
//! Deflate takes any lengths that do not ask for more codes than there are
//! strings of bits; a WebP's code has to be complete, unless it has one
//! symbol, which is then read in no bits at all.
//!
//! Writing is the same two things the other way round, and `writing` says how
//! a code is chosen when nobody has handed one over.

#![no_std]
#![forbid(unsafe_code)]

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_iteration::reject::*;
extern crate alloc;

use alloc::{vec, vec::Vec};

mod writing;

pub use crate::writing::{BitWriter, Codebook, Field};

use core::cmp::Ordering;

use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

const FULL: u32 = 56;

const PAST_THE_END: u8 = 0;

const QUICK: u32 = 10;

const LONGEST: u32 = 15;

const SYMBOLS: u32 = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PastTheEnd;

impl core::fmt::Display for PastTheEnd {
  fn fmt(&self, to: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    write!(to, "the bits ran out before what they hold did")
  }
}

impl core::error::Error for PastTheEnd {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong;

impl core::fmt::Display for TooLong {
  fn fmt(&self, to: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    write!(to, "these are more bytes than a stream is counted in")
  }
}

impl core::error::Error for TooLong {}

console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum CodeError {
    Oversubscribed => "these lengths ask for more codes than there are",
    Incomplete => "these lengths leave strings of bits that are no code",
    Unused => "no symbol in this code has a length",
    Unknown => "these bits are no code",
    Uncoded => "this symbol has no code to be written in",
    TooManySymbols => "this alphabet has more symbols than a sixteen-bit symbol can name",
  }
}

impl core::error::Error for CodeError {}

pub struct Bits<'a> {
  bytes: &'a [u8],
  at: u32,
  word: u64,
  count: u32,
  there: u64,
}

impl<'a> Bits<'a> {
  pub fn new(bytes: &'a [u8]) -> Result<Bits<'a>, TooLong> {
    let long = match u32::try_from(bytes.len()) {
      Ok(long) => long,
      Err(_fault) => return Err(TooLong),
    };

    Ok(Bits {
      bytes,
      at: 0,
      word: 0,
      count: 0,
      there: u64::from(long).within_limits_multiply(8),
    })
  }

  pub fn bytes(&self) -> Result<&'a [u8], Never> {
    Ok(self.bytes)
  }

  #[inline(always)]
  pub fn fill(&mut self) -> Result<(), Never> {
    let Ok(at) = index(self.at);

    match self.bytes.get(at..).and_then(<[u8]>::first_chunk::<8>) {
      Some(eight) => {
        self.word |= u64::from_le_bytes(*eight).wrapping_shl(self.count);
        self.at = self
          .at
          .within_limits_add(63u32.within_limits_subtract(self.count).wrapping_shr(3));
        self.count |= FULL;
      }
      None => {
        let Ok(()) = self.near_the_end();
      }
    }

    Ok(())
  }

  #[inline(never)]
  fn near_the_end(&mut self) -> Result<(), Never> {
    for _byte in 0..FULL.within_limits_subtract(self.count).div_ceil(8) {
      let Ok(at) = index(self.at);

      let byte = match self.bytes.get(at) {
        Some(byte) => *byte,
        None => PAST_THE_END,
      };

      self.word |= u64::from(byte).wrapping_shl(self.count);
      self.count = self.count.within_limits_add(8);
      self.at = self.at.within_limits_add(1);
    }

    Ok(())
  }

  #[inline(always)]
  pub fn skip(&mut self, count: u32) -> Result<(), Never> {
    self.word = self.word.wrapping_shr(count);
    self.count = self.count.within_limits_subtract(count);

    Ok(())
  }

  #[inline(always)]
  pub fn held(&mut self, count: u32) -> Result<u32, Never> {
    let Ok(value) = fitted::<u64, u32>(self.word & 1u64.wrapping_shl(count).wrapping_sub(1));
    let Ok(()) = self.skip(count);

    Ok(value)
  }

  pub fn take(&mut self, count: u32) -> Result<u32, PastTheEnd> {
    let Ok(()) = self.fill();
    let Ok(value) = self.held(count);

    self.within()?;

    Ok(value)
  }

  pub fn within(&self) -> Result<(), PastTheEnd> {
    let taken = u64::from(self.at)
      .within_limits_multiply(8)
      .within_limits_subtract(u64::from(self.count));

    match taken.cmp(&self.there) {
      Ordering::Less | Ordering::Equal => Ok(()),
      Ordering::Greater => Err(PastTheEnd),
    }
  }

  pub fn aligned(&mut self) -> Result<u32, Never> {
    let Ok(()) = self.skip(self.count & 7);
    let here = self.at.within_limits_subtract(self.count.wrapping_shr(3));
    let Ok(()) = self.moved_to(here);

    Ok(here)
  }

  pub fn moved_to(&mut self, at: u32) -> Result<(), Never> {
    self.at = at;
    self.word = 0;
    self.count = 0;

    Ok(())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quick {
  Longer,
  Code { length: u8, symbol: u16 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
  quick: Vec<Quick>,
  mask: u64,
  count: [u16; 16],
  symbol: Vec<u16>,
}

impl Code {
  pub fn partial(lengths: &[u8]) -> Result<Code, CodeError> {
    let count = counted(lengths)?;
    let _strings_no_code_begins = unused(&count)?;

    built(lengths, count)
  }

  #[cfg_attr(
    dylint_lib = "explicit116_no_unscoped_completion",
    expect(
      explicit116_no_unscoped_completion,
      reason = "complete describes a prefix code with no unused bit strings, built synchronously from symbol lengths"
    )
  )]
  pub fn complete(lengths: &[u8]) -> Result<Code, CodeError> {
    let count = counted(lengths)?;
    let used = count.iter().skip(1).fold(0u32, |used, counted| {
      used.within_limits_add(u32::from(*counted))
    });

    match used {
      0 => return Err(CodeError::Unused),
      1 => return only(lengths),
      2.. => {}
    }

    let left = unused(&count)?;

    Self::build_full_tree(lengths, count, left)
  }

  fn build_full_tree(lengths: &[u8], count: [u16; 16], left: u32) -> Result<Code, CodeError> {
    match left {
      0 => {}
      1.. => return Err(CodeError::Incomplete),
    }

    built(lengths, count)
  }

  pub fn only(&self) -> Result<Option<u16>, Never> {
    Ok(match (self.mask, self.quick.first()) {
      (0, Some(Quick::Code { symbol, .. })) => Some(*symbol),
      (_, _) => None,
    })
  }

  #[inline(always)]
  pub fn decoded(&self, bits: &mut Bits<'_>) -> Result<u16, CodeError> {
    let Ok(at) = index(bits.word & self.mask);

    match self.quick.get(at) {
      Some(Quick::Code { length, symbol }) => {
        let Ok(()) = bits.skip(u32::from(*length));

        Ok(*symbol)
      }
      Some(Quick::Longer) | None => self.longer(bits),
    }
  }

  #[inline(never)]
  fn longer(&self, bits: &mut Bits<'_>) -> Result<u16, CodeError> {
    let word = bits.word;
    let mut read = 0u32;
    let mut first = 0u32;
    let mut passed = 0u32;

    for (length, counted) in (1u32..).zip(self.count.iter().skip(1)) {
      let Ok(bit) = fitted::<u64, u32>(word.wrapping_shr(length.within_limits_subtract(1)) & 1);

      read |= bit;

      let counted_2 = u32::from(*counted);
      let past = first.within_limits_add(counted_2);

      match read.cmp(&past) {
        Ordering::Less => {
          let Ok(slot) = index(passed.within_limits_add(read.within_limits_subtract(first)));
          let Ok(()) = bits.skip(length);

          return match self.symbol.get(slot) {
            Some(symbol) => Ok(*symbol),
            None => Err(CodeError::Unknown),
          };
        }
        Ordering::Equal | Ordering::Greater => {}
      }

      passed = passed.within_limits_add(counted_2);
      first = past.wrapping_shl(1);
      read = read.wrapping_shl(1);
    }

    Err(CodeError::Unknown)
  }
}

fn checked_alphabet<T>(values: &[T]) -> Result<(), CodeError> {
  let count = u32::try_from(values.len()).map_err(|_too_large| CodeError::TooManySymbols)?;

  match count {
    0..=SYMBOLS => Ok(()),
    _too_many => Err(CodeError::TooManySymbols),
  }
}

fn counted(lengths: &[u8]) -> Result<[u16; 16], CodeError> {
  checked_alphabet(lengths)?;

  let mut count = [0u16; 16];

  for length in lengths {
    match *length {
      0 => continue,
      1.. => {}
    }

    counted_for_lengths(&mut count, length)?;
  }

  Ok(count)
}

fn counted_for_lengths(count: &mut [u16; 16], length: &u8) -> Result<(), CodeError> {
  let Ok(at) = index(*length);

  match count.get_mut(at) {
    Some(tally) => {
      let next = tally.checked_add(1).ok_or(CodeError::Oversubscribed)?;

      *tally = next;
    }
    None => return Err(CodeError::Oversubscribed),
  }

  Ok(())
}

fn unused(count: &[u16; 16]) -> Result<u32, CodeError> {
  let left = count.iter().skip(1).try_fold(1u32, |left, counted| {
    left.wrapping_shl(1).checked_sub(u32::from(*counted))
  });

  match left {
    Some(remaining) => Ok(remaining),
    None => Err(CodeError::Oversubscribed),
  }
}

fn only(lengths: &[u8]) -> Result<Code, CodeError> {
  match (0u32..SYMBOLS)
    .zip(lengths)
    .find(|(_, length)| **length > 0)
  {
    Some((position, _)) => {
      let Ok(symbol) = fitted::<u32, u16>(position);

      Ok(Code {
        quick: vec![Quick::Code { length: 0, symbol }],
        mask: 0,
        count: [0; 16],
        symbol: Vec::new(),
      })
    }
    None => Err(CodeError::Unused),
  }
}

fn built(lengths: &[u8], count: [u16; 16]) -> Result<Code, CodeError> {
  let longest =
    (1u32..=LONGEST)
      .zip(count.iter().skip(1))
      .fold(0u32, |longest, (length, counted)| match counted {
        0 => longest,
        1.. => length,
      });

  let looked = longest.min(QUICK);
  let symbol = in_order(lengths, &count)?;
  let Ok(quick) = quick(lengths, (&count, looked));

  Ok(Code {
    quick,
    mask: 1u64.wrapping_shl(looked).wrapping_sub(1),
    count,
    symbol,
  })
}

fn in_order(lengths: &[u8], count: &[u16; 16]) -> Result<Vec<u16>, CodeError> {
  let mut next = [0u16; 16];
  let mut running = 0u16;

  for (offset, counted) in next.iter_mut().zip(count.iter()).skip(1) {
    *offset = running;
    running = running.within_limits_add(*counted);
  }

  let mut symbol = vec![0u16; lengths.iter().reject(|length| **length == 0).count()];

  for (position, length) in (0u32..SYMBOLS).zip(lengths) {
    in_order_named(&mut next, &mut symbol, position, length)?;
  }

  Ok(symbol)
}

fn in_order_named(
  next: &mut [u16; 16],
  symbol: &mut Vec<u16>,
  position: u32,
  length: &u8,
) -> Result<(), CodeError> {
  let Ok(named) = fitted::<u32, u16>(position);
  let Ok(at) = index(*length);

  match (*length, next.get_mut(at)) {
    (0, _) => {}
    (_, Some(offset)) => {
      let Ok(slot) = index(*offset);

      match symbol.get_mut(slot) {
        Some(destination) => *destination = named,
        None => return Err(CodeError::Oversubscribed),
      }

      *offset = offset.within_limits_add(1);
    }
    (_, None) => return Err(CodeError::Oversubscribed),
  }

  Ok(())
}

fn quick(lengths: &[u8], counted: (&[u16; 16], u32)) -> Result<Vec<Quick>, Never> {
  let (count, looked) = counted;
  let mut first = [0u32; 16];
  let mut code = 0u32;
  let shorter = core::iter::once(0u16).chain(count.iter().skip(1).copied());

  for (slot, counted_2) in first.iter_mut().skip(1).zip(shorter) {
    code = code.within_limits_add(u32::from(counted_2)).wrapping_shl(1);
    *slot = code;
  }

  let Ok(entries) = index(1u32.wrapping_shl(looked));
  let mut quick = vec![Quick::Longer; entries.min(1024)];

  for (position, length) in (0u32..SYMBOLS).zip(lengths) {
    let Ok(symbol) = fitted::<u32, u16>(position);
    let Ok(at) = index(*length);

    match (u32::from(*length).cmp(&looked), *length, first.get_mut(at)) {
      (Ordering::Less | Ordering::Equal, 1.., Some(next)) => {
        let Ok(()) = spread(&mut quick, *next, (*length, symbol));

        *next = next.within_limits_add(1);
      }
      (_, _, _) => {}
    }
  }

  Ok(quick)
}

fn spread(quick: &mut [Quick], code: u32, coded: (u8, u16)) -> Result<(), Never> {
  let (length, symbol) = coded;
  let bits = u32::from(length);
  let Ok(from) = index(
    code
      .reverse_bits()
      .wrapping_shr(32u32.within_limits_subtract(bits)),
  );
  let Ok(step) = index(1u32.wrapping_shl(bits));

  for slot in quick.iter_mut().skip(from).step_by(step.max(1)) {
    *slot = Quick::Code { length, symbol };
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::boxed::Box;

  #[test]
  fn fields_are_taken_from_the_low_end_of_each_byte() -> Result<(), TooLong> {
    let mut bits = Bits::new(&[0b1011_0110, 0b0000_0001])?;

    assert_eq!(bits.take(1), Ok(0));
    assert_eq!(bits.take(2), Ok(0b11));
    assert_eq!(bits.take(6), Ok(0b11_0110));

    Ok(())
  }

  #[test]
  fn a_bit_past_the_end_is_the_stream_cut_short() -> Result<(), TooLong> {
    let mut bits = Bits::new(&[0xFF])?;

    assert_eq!(bits.take(8), Ok(0xFF));
    assert_eq!(bits.take(1), Err(PastTheEnd));

    Ok(())
  }

  #[test]
  fn aligning_drops_what_is_left_of_the_byte_and_says_where_the_next_one_is()
  -> Result<(), TooLong> {
    let mut bits = Bits::new(&[0xFF, 0x0F, 0xAA])?;

    assert_eq!(bits.take(3), Ok(0b111));
    assert_eq!(bits.aligned(), Ok(1));
    assert_eq!(bits.take(8), Ok(0x0F));

    Ok(())
  }

  #[test]
  fn a_complete_code_of_one_symbol_is_read_in_no_bits() -> Result<(), Box<dyn core::error::Error>>
  {
    let mut bits = Bits::new(&[0xFF])?;
    let only = Code::complete(&[0, 0, 3, 0])?;

    assert_eq!(only.decoded(&mut bits), Ok(2));
    assert_eq!(bits.take(8), Ok(0xFF));

    Ok(())
  }

  #[test]
  fn a_complete_code_leaves_no_string_of_bits_unused_and_a_partial_one_may() {
    assert_eq!(Code::complete(&[1, 2, 0, 0]), Err(CodeError::Incomplete));
    assert_eq!(Code::complete(&[0, 0, 0]), Err(CodeError::Unused));
    assert_eq!(Code::complete(&[1, 1, 1]), Err(CodeError::Oversubscribed));
    assert_eq!(Code::partial(&[1, 1, 1]), Err(CodeError::Oversubscribed));
    assert_eq!(
      Code::partial(&[1, 2, 0, 0]).map(|partial| partial.mask),
      Ok(0b11)
    );
  }

  #[test]
  fn an_alphabet_larger_than_a_symbol_is_refused() {
    let lengths = vec![0u8; 65_537];

    assert_eq!(Code::partial(&lengths), Err(CodeError::TooManySymbols));
    assert_eq!(Code::complete(&lengths), Err(CodeError::TooManySymbols));
    assert_eq!(
      Codebook::from_lengths(&lengths),
      Err(CodeError::TooManySymbols)
    );
  }

  #[test]
  fn the_largest_symbol_can_be_the_only_code() -> Result<(), Box<dyn core::error::Error>> {
    let mut lengths = vec![0u8; 65_536];
    let last = lengths.last_mut().ok_or(CodeError::Unused)?;

    *last = 1;

    let complete = Code::complete(&lengths)?;
    let partial = Code::partial(&lengths)?;
    let mut bits = Bits::new(&[0])?;

    let Ok(()) = bits.fill();

    assert_eq!(complete.only(), Ok(Some(u16::MAX)));
    assert_eq!(partial.decoded(&mut bits), Ok(u16::MAX));

    Ok(())
  }

  #[test]
  fn the_longest_code_can_use_every_string_of_bits() -> Result<(), Box<dyn core::error::Error>> {
    let lengths = vec![15u8; 32_768];
    let code = Code::complete(&lengths)?;

    for (bytes, expected) in [([0, 0], 0), ([0xff, 0x7f], 32_767)] {
      let mut bits = Bits::new(&bytes)?;

      let Ok(()) = bits.fill();

      assert_eq!(code.decoded(&mut bits), Ok(expected));
    }

    Ok(())
  }

  #[test]
  fn codes_longer_than_the_table_are_counted_out() -> Result<(), Box<dyn core::error::Error>> {
    let lengths = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 15];
    let code = Code::complete(&lengths)?;
    let longest_but_one = [0xFF, 0xBF];
    let mut bits = Bits::new(&longest_but_one)?;

    let Ok(()) = bits.fill();

    assert_eq!(code.decoded(&mut bits), Ok(14));

    Ok(())
  }
}
