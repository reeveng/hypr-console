//! Streaming forgiving Base64 decoding, with invalid input and writer failures
//! kept distinct. Padding is accepted only after the alphabet has ended.
//! [`decode_canonical`] requires a single RFC 4648 payload. [`decode_padded`]
//! also accepts concatenated padded blocks for cover art. Both check unused
//! trailing bits. Unpadded decoding requires only alphabet characters.
//! [`encode`] returns a padded string and [`display`] streams it to a formatter.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use core::fmt;

use crate::Bytes;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidBase64(InvalidBase64Details);

impl fmt::Display for InvalidBase64 {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self.0 {
      InvalidBase64Details::UnexpectedSymbol(symbol) => {
        write!(to, "symbol with codepoint {symbol} not expected")
      }
      InvalidBase64Details::AlphabetSymbolAfterPadding => {
        write!(to, "alphabet symbol present after padding")
      }
      InvalidBase64Details::LoneAlphabetSymbol => write!(to, "lone alphabet symbol present"),
      InvalidBase64Details::Padding => write!(to, "incorrect padding"),
      InvalidBase64Details::TrailingBits => write!(to, "nonzero trailing bits"),
    }
  }
}

impl core::error::Error for InvalidBase64 {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InvalidBase64Details {
  UnexpectedSymbol(u8),
  AlphabetSymbolAfterPadding,
  LoneAlphabetSymbol,
  Padding,
  TrailingBits,
}

#[derive(Debug)]
pub enum DecodeError<E> {
  InvalidBase64(InvalidBase64),
  WriteError(E),
}

impl<E: fmt::Display> fmt::Display for DecodeError<E> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidBase64(inner) => write!(to, "base64 not valid: {inner}"),
      Self::WriteError(fault) => write!(to, "write error: {fault}"),
    }
  }
}

impl<E: core::error::Error> core::error::Error for DecodeError<E> {}

impl<E> From<InvalidBase64Details> for DecodeError<E> {
  fn from(details: InvalidBase64Details) -> Self {
    Self::InvalidBase64(InvalidBase64(details))
  }
}

impl From<DecodeError<Never>> for InvalidBase64 {
  fn from(fault: DecodeError<Never>) -> Self {
    match fault {
      DecodeError::InvalidBase64(invalid) => invalid,
      DecodeError::WriteError(never) => never.absurd(),
    }
  }
}

pub fn decode_to_vec(input: &[u8]) -> Result<Vec<u8>, InvalidBase64> {
  let bytes = decode(input)?;
  let Ok(output) = bytes.into_vec();

  Ok(output)
}

pub fn decode(input: &[u8]) -> Result<Bytes, InvalidBase64> {
  decode_with(input, Whitespace::Forgiving)
}

pub fn decode_canonical(input: &[u8]) -> Result<Bytes, InvalidBase64> {
  decode_blocks(input, Payloads::Single)
}

pub fn decode_padded(input: &[u8]) -> Result<Bytes, InvalidBase64> {
  decode_blocks(input, Payloads::Concatenated)
}

enum Payloads {
  Single,
  Concatenated,
  Finished,
}

fn decode_blocks(input: &[u8], mut state: Payloads) -> Result<Bytes, InvalidBase64> {
  let (blocks, tail) = input.as_chunks::<4>();
  tail
    .is_empty()
    .then_some(())
    .ok_or(InvalidBase64(InvalidBase64Details::Padding))?;
  let mut output = Vec::with_capacity(blocks.len().within_limits_multiply(3));

  for &block in blocks {
    let next = state.read(block, &mut output)?;
    state = next;
  }

  Ok(Bytes::from(output))
}

impl Payloads {
  fn read(self, block: [u8; 4], output: &mut Vec<u8>) -> Result<Self, InvalidBase64> {
    match self {
      Self::Finished => Err(InvalidBase64(InvalidBase64Details::Padding)),
      Self::Concatenated => decode_block(block, output).map(|_padding| Self::Concatenated),
      Self::Single => decode_block(block, output).map(|padding| match padding {
        Padding::None => Self::Single,
        Padding::One | Padding::Two => Self::Finished,
      }),
    }
  }
}

fn decode_block(
  [first, second, third, fourth]: [u8; 4],
  output: &mut Vec<u8>,
) -> Result<Padding, InvalidBase64> {
  let a = alphabet_value(first)?;
  let b = alphabet_value(second)?;
  output.push(a.wrapping_shl(2) | b.wrapping_shr(4));

  match (third, fourth) {
    (b'=', b'=') => check_trailing_bits(b & 0x0f).map(|()| Padding::Two),
    (c, d) => decode_tail(b, [c, d], output),
  }
}

fn decode_tail(
  b: u8,
  [third, fourth]: [u8; 2],
  output: &mut Vec<u8>,
) -> Result<Padding, InvalidBase64> {
  let c = alphabet_value(third)?;
  output.push(b.wrapping_shl(4) | c.wrapping_shr(2));

  match fourth {
    b'=' => check_trailing_bits(c & 0x03).map(|()| Padding::One),
    last => {
      let d = alphabet_value(last)?;
      output.push(c.wrapping_shl(6) | d);
      Ok(Padding::None)
    }
  }
}

fn check_trailing_bits(bits: u8) -> Result<(), InvalidBase64> {
  match bits {
    0 => Ok(()),
    _nonzero => Err(InvalidBase64(InvalidBase64Details::TrailingBits)),
  }
}

pub fn decode_unpadded(input: &[u8]) -> Result<Bytes, InvalidBase64> {
  decode_with(input, Whitespace::Reject)
}

enum Whitespace {
  Forgiving,
  Reject,
}

fn decode_with(input: &[u8], mode: Whitespace) -> Result<Bytes, InvalidBase64> {
  let mut bytes = Vec::new();
  let output = &mut bytes;
  let Ok(mut decoder) = Decoder::new(move |part| {
    output.extend_from_slice(part);

    Ok::<(), Never>(())
  });

  decoder.feed_with(input, mode)?;

  decoder.finish()?;

  Ok(Bytes::from(bytes))
}

fn alphabet_value(byte: u8) -> Result<u8, InvalidBase64> {
  match byte {
    b'A'..=b'Z' => Ok(byte.wrapping_sub(b'A')),
    b'a'..=b'z' => Ok(byte.wrapping_sub(b'a').wrapping_add(26)),
    b'0'..=b'9' => Ok(byte.wrapping_sub(b'0').wrapping_add(52)),
    other => punctuation_value(other),
  }
}

fn punctuation_value(byte: u8) -> Result<u8, InvalidBase64> {
  match byte {
    b'+' => Ok(62),
    b'/' => Ok(63),
    other => Err(InvalidBase64(InvalidBase64Details::UnexpectedSymbol(other))),
  }
}

pub struct Decoder<F, E>
where
  F: FnMut(&[u8]) -> Result<(), E>,
{
  write_bytes: F,
  bit_buffer: u32,
  buffer_bit_length: u8,
  padding_symbols: u8,
}

impl<F, E> Decoder<F, E>
where
  F: FnMut(&[u8]) -> Result<(), E>,
{
  pub fn new(write_bytes: F) -> Result<Self, Never> {
    Ok(Self {
      write_bytes,
      bit_buffer: 0,
      buffer_bit_length: 0,
      padding_symbols: 0,
    })
  }

  fn feed_with(&mut self, input: &[u8], mode: Whitespace) -> Result<(), DecodeError<E>> {
    match mode {
      Whitespace::Forgiving => self.feed(input),
      Whitespace::Reject => {
        for &byte in input {
          self.symbol(byte)?;
        }

        Ok(())
      }
    }
  }

  pub fn feed(&mut self, input: &[u8]) -> Result<(), DecodeError<E>> {
    for &byte in input {
      match byte {
        b'=' => self.padding_symbols = self.padding_symbols.within_limits_add(1),
        b' ' | b'\t' | b'\n' | b'\r' | b'\x0C' => {}
        symbol => self.symbol(symbol)?,
      }
    }

    Ok(())
  }

  fn symbol(&mut self, byte: u8) -> Result<(), DecodeError<E>> {
    let value = alphabet_value(byte).map_err(DecodeError::InvalidBase64)?;

    self.alphabet(value)
  }

  fn alphabet(&mut self, value: u8) -> Result<(), DecodeError<E>> {
    match self.padding_symbols {
      0 => {}
      _padding => {
        return Err(DecodeError::from(
          InvalidBase64Details::AlphabetSymbolAfterPadding,
        ));
      }
    }

    self.bit_buffer = self.bit_buffer.wrapping_shl(6) | u32::from(value);

    match self.buffer_bit_length {
      ..18 => self.buffer_bit_length = self.buffer_bit_length.within_limits_add(6),
      18.. => {
        let [_high, first, second, third] = self.bit_buffer.to_be_bytes();

        (self.write_bytes)(&[first, second, third]).map_err(DecodeError::WriteError)?;

        self.buffer_bit_length = 0;
      }
    }

    Ok(())
  }

  pub fn finish(mut self) -> Result<(), DecodeError<E>> {
    match (self.buffer_bit_length, self.padding_symbols) {
      (0, 0) => Ok(()),
      (12, 2) | (12, 0) => {
        let [_first, _second, _third, last] = self.bit_buffer.wrapping_shr(4).to_be_bytes();
        (self.write_bytes)(&[last]).map_err(DecodeError::WriteError)
      }
      (18, 1) | (18, 0) => {
        let [_first, _second, _third, first] = self.bit_buffer.wrapping_shr(10).to_be_bytes();
        let [_first, _second, _third, second] = self.bit_buffer.wrapping_shr(2).to_be_bytes();
        (self.write_bytes)(&[first, second]).map_err(DecodeError::WriteError)
      }
      (6, _) => Err(DecodeError::from(InvalidBase64Details::LoneAlphabetSymbol)),
      _invalid_padding => Err(DecodeError::from(InvalidBase64Details::Padding)),
    }
  }
}

pub fn encode(input: impl AsRef<[u8]>) -> Result<String, Never> {
  let Ok(encoded) = display(input.as_ref());
  Ok(encoded.to_string())
}

#[must_use]
pub fn display(bytes: &[u8]) -> Result<impl fmt::Display + '_, Never> {
  Ok(Encoded(bytes))
}

struct Encoded<'a>(&'a [u8]);

impl fmt::Display for Encoded<'_> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    let (groups, tail) = self.0.as_chunks::<3>();

    let mut buffer = [0; 1024];
    let (output, _) = buffer.as_chunks_mut::<4>();

    for block in groups.chunks(256) {
      Self::fmt_for_block(to, output, block)?;
    }

    let Ok(last) = match tail {
      [a] => quartet([*a, 0, 0], Padding::Two),
      [a, b] => quartet([*a, *b, 0], Padding::One),
      [] | [_, _, _, ..] => return Ok(()),
    };

    write_ascii(to, &last)
  }
}

impl Encoded<'_> {
  fn fmt_for_block(
    to: &mut fmt::Formatter<'_>,
    output: &mut [[u8; 4]],
    block: &[[u8; 3]],
  ) -> fmt::Result {
    for (&group, slot) in block.iter().zip(output.iter_mut()) {
      let Ok(encoded) = quartet(group, Padding::None);
      *slot = encoded;
    }

    let Ok(group_count) = fixed_index(block.len());
    let Ok(written) = index(group_count.within_limits_multiply(4));
    let portion = output.as_flattened().get(..written).ok_or(fmt::Error)?;

    write_ascii(to, portion)?;
    Ok(())
  }
}

enum Padding {
  None,
  One,
  Two,
}

#[must_use]
fn quartet([a, b, c]: [u8; 3], padding: Padding) -> Result<[u8; 4], Never> {
  let Ok(first) = encoded_symbol(a.wrapping_shr(2));
  let Ok(second) = encoded_symbol((a & 3).wrapping_shl(4) | b.wrapping_shr(4));
  let Ok(third) = encoded_symbol((b & 15).wrapping_shl(2) | c.wrapping_shr(6));
  let Ok(fourth) = encoded_symbol(c & 63);

  Ok(match padding {
    Padding::None => [first, second, third, fourth],
    Padding::One => [first, second, third, b'='],
    Padding::Two => [first, second, b'=', b'='],
  })
}

#[must_use]
fn encoded_symbol(value: u8) -> Result<u8, Never> {
  Ok(match value {
    0..=25 => b'A'.wrapping_add(value),
    26..=51 => b'a'.wrapping_add(value.wrapping_sub(26)),
    52..=61 => b'0'.wrapping_add(value.wrapping_sub(52)),
    62 => b'+',
    _ => b'/',
  })
}

fn write_ascii(to: &mut fmt::Formatter<'_>, group: &[u8]) -> fmt::Result {
  match core::str::from_utf8(group) {
    Ok(text) => to.write_str(text),
    Err(_outside_alphabet) => Err(fmt::Error),
  }
}
