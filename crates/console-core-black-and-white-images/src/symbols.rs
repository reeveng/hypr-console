//! Symbol dictionaries: the bitmaps text regions are made of, decoded a height class at a time.

use alloc::boxed::Box;
use alloc::vec::Vec;
use console_core_arithmetic::{
  SignedValue, WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract,
};

use console_core_facsimile_images::Color;
use console_core_geometry::{Point, Size};
use console_core_mq_decoding::{Context, Decoder};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use core::cmp::Ordering;

use crate::arithmetic;
use crate::bitmap::{Bitmap, Operator};
use crate::error::DecodeError;
use crate::generic::{self, Prediction, Settings, Template, parse_adaptive};
use crate::huffman::HuffmanTable;
use crate::integers::Integer;
use crate::mmr;
use crate::neighbourhood::Reference;
use crate::reading::Reader;
use crate::refinement;
use crate::standard::Standard;
use crate::text::{
  self, CornerPosition, Integers, Orientation, Refining, Selection, Selections, Source,
  code_length,
};

const MAX_SYMBOLS: u32 = 65_535;

const MAX_DICTIONARY_PIXELS: u64 = 1 << 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entropy {
  Huffman,
  Decoder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Aggregation {
  Refined,
  Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Contexts {
  Reused,
  Fresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Retention {
  Preserve,
  Dropped,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Flags {
  entropy: Entropy,
  aggregation: Aggregation,
  delta_height: Selection,
  delta_width: Selection,
  collective_size: Selection,
  aggregate_count: Selection,
  contexts: Contexts,
  retention: Retention,
  template: Template,
  refinement_template: refinement::Template,
}

#[derive(Debug, Clone)]
pub(crate) struct Header<'a> {
  flags: Flags,
  adaptive: [Point<i8>; 4],
  refinement_adaptive: [Point<i8>; 2],
  exported: u32,
  new: u32,
  data: &'a [u8],
}

#[derive(Debug, Clone)]
pub(crate) struct Retained {
  generic: Vec<Context>,
  refinement: Vec<Context>,
}

#[derive(Debug, Clone)]
pub(crate) struct SymbolDictionary {
  pub(crate) exported: Vec<Bitmap>,
  pub(crate) retained: Option<Retained>,
}

fn parse_flags(word: u16) -> Result<Flags, DecodeError> {
  let Ok((entropy, aggregation)) = parse_entropy(word);
  let delta_height = parse_delta_height(word)?;
  let delta_width = parse_delta_width(word)?;
  let Ok((collective_size, aggregate_count)) = parse_collective_size(word);
  let Ok((contexts, retention)) = parse_contexts(word);
  let template = u8::try_from(word.wrapping_shr(10) & 0x03).map_err(|_| DecodeError::Overflow)?;
  let refinement_template =
    u8::try_from(word.wrapping_shr(12) & 0x01).map_err(|_| DecodeError::Overflow)?;
  let Ok(template_2) = Template::from_bits(template);
  let Ok(refinement_template_2) = refinement::Template::from_bits(refinement_template);

  Ok(Flags {
    entropy,
    aggregation,
    delta_height,
    delta_width,
    collective_size,
    aggregate_count,
    contexts,
    retention,
    template: template_2,
    refinement_template: refinement_template_2,
  })
}

fn parse_entropy(word: u16) -> Result<(Entropy, Aggregation), Never> {
  let entropy = match word & 0x0001 {
    0 => Entropy::Decoder,
    _ => Entropy::Huffman,
  };
  let aggregation = match word & 0x0002 {
    0 => Aggregation::Plain,
    _ => Aggregation::Refined,
  };
  Ok((entropy, aggregation))
}

fn parse_delta_height(word: u16) -> Result<Selection, DecodeError> {
  Ok(match word.wrapping_shr(2) & 0x03 {
    0 => Selection::Standard(Standard::B4),
    1 => Selection::Standard(Standard::B5),
    3 => Selection::Custom,
    _ => return Err(DecodeError::InvalidTableSelection),
  })
}

fn parse_delta_width(word: u16) -> Result<Selection, DecodeError> {
  Ok(match word.wrapping_shr(4) & 0x03 {
    0 => Selection::Standard(Standard::B2),
    1 => Selection::Standard(Standard::B3),
    3 => Selection::Custom,
    _ => return Err(DecodeError::InvalidTableSelection),
  })
}

fn parse_collective_size(word: u16) -> Result<(Selection, Selection), Never> {
  let collective_size = match word & 0x0040 {
    0 => Selection::Standard(Standard::B1),
    _ => Selection::Custom,
  };
  let aggregate_count = match word & 0x0080 {
    0 => Selection::Standard(Standard::B1),
    _ => Selection::Custom,
  };
  Ok((collective_size, aggregate_count))
}

fn parse_contexts(word: u16) -> Result<(Contexts, Retention), Never> {
  let contexts = match word & 0x0100 {
    0 => Contexts::Fresh,
    _ => Contexts::Reused,
  };
  let retention = match word & 0x0200 {
    0 => Retention::Dropped,
    _ => Retention::Preserve,
  };
  Ok((contexts, retention))
}

pub(crate) fn parse<'a>(reader: &mut Reader<'a>) -> Result<Header<'a>, DecodeError> {
  let (flags, adaptive) = parse_for_flags(reader)?;
  let refinement_adaptive = match (flags.aggregation, flags.refinement_template) {
    (Aggregation::Refined, refinement::Template::Zero) => refinement::parse_adaptive(reader)?,
    (Aggregation::Refined, refinement::Template::One) | (Aggregation::Plain, _) => {
      [Point { x: 0, y: 0 }; 2]
    }
  };
  parse_refinement_adaptive(reader, flags, adaptive, refinement_adaptive)
}

fn parse_for_flags<'a>(reader: &mut Reader<'a>) -> Result<(Flags, [Point<i8>; 4]), DecodeError> {
  let word = reader.u16()?;
  let flags = parse_flags(word)?;
  let adaptive = match flags.entropy {
    Entropy::Decoder => {
      let Ok(count) = flags.template.adaptive_count();

      parse_adaptive(reader, count)?
    }
    Entropy::Huffman => [Point { x: 0, y: 0 }; 4],
  };
  Ok((flags, adaptive))
}

fn parse_refinement_adaptive<'a>(
  reader: &mut Reader<'a>,
  flags: Flags,
  adaptive: [Point<i8>; 4],
  refinement_adaptive: [Point<i8>; 2],
) -> Result<Header<'a>, DecodeError> {
  let exported = reader.u32()?;
  let new = reader.u32()?;

  match ::core::cmp::PartialOrd::partial_cmp(&(exported.within_limits_add(new)), &(MAX_SYMBOLS)) {
    Some(::core::cmp::Ordering::Greater) => return Err(DecodeError::Overflow),
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
  }

  let data = reader.tail()?;

  Ok(Header {
    flags,
    adaptive,
    refinement_adaptive,
    exported,
    new,
    data,
  })
}

struct Huffman<'a> {
  height: HuffmanTable,
  width: HuffmanTable,
  collective: HuffmanTable,
  aggregate: HuffmanTable,
  export: HuffmanTable,
  offset: HuffmanTable,
  size: HuffmanTable,
  reader: Reader<'a>,
}

#[allow(
  clippy::large_enum_variant,
  reason = "the enclosing arithmetic decoder is already boxed and owns the integer contexts together"
)]
enum TextContexts {
  Uninitialized,
  Ready(Integers),
}

impl TextContexts {
  fn integers(&mut self) -> Result<&mut Integers, DecodeError> {
    match self {
      Self::Ready(integers) => Ok(integers),
      Self::Uninitialized => Err(DecodeError::InvalidSymbol),
    }
  }
}

enum ExportRun {
  Skip,
  Emit,
}

struct Arithmetical<'a> {
  decoder: Decoder<'a>,
  height: Integer,
  width: Integer,
  export: Integer,
  aggregate: Integer,
  text: TextContexts,
}

enum Coder<'a> {
  Huffman(Box<Huffman<'a>>),
  Decoder(Box<Arithmetical<'a>>),
}

fn coder<'a>(header: &Header<'a>, custom: &[&HuffmanTable]) -> Result<Coder<'a>, DecodeError> {
  match header.flags.entropy {
    Entropy::Huffman => {
      let mut next = custom.iter();
      let height = text::pick(header.flags.delta_height, &mut next)?;
      let width = text::pick(header.flags.delta_width, &mut next)?;
      coder_for_huffman(header, &mut next, height, width)
    }
    Entropy::Decoder => coder_for_decoder(header),
  }
}

fn coder_for_huffman<'a>(
  header: &Header<'a>,
  next: &mut core::slice::Iter<'_, &HuffmanTable>,
  height: HuffmanTable,
  width: HuffmanTable,
) -> Result<Coder<'a>, DecodeError> {
  let collective = text::pick(header.flags.collective_size, next)?;
  let aggregate = text::pick(header.flags.aggregate_count, next)?;
  let export = HuffmanTable::standard(Standard::B1)?;
  let offset = HuffmanTable::standard(Standard::B15)?;
  let size = HuffmanTable::standard(Standard::B1)?;
  let Ok(reader) = Reader::new(header.data);

  Ok(Coder::Huffman(Box::new(Huffman {
    height,
    width,
    collective,
    aggregate,
    export,
    offset,
    size,
    reader,
  })))
}

fn coder_for_decoder<'a>(header: &Header<'a>) -> Result<Coder<'a>, DecodeError> {
  let Ok(decoder) = Decoder::new(header.data);
  let height = Integer::new()?;
  let width = Integer::new()?;
  let export = Integer::new()?;
  let aggregate = Integer::new()?;

  Ok(Coder::Decoder(Box::new(Arithmetical {
    decoder,
    height,
    width,
    export,
    aggregate,
    text: TextContexts::Uninitialized,
  })))
}

struct Dictionary<'a, 'h> {
  header: &'h Header<'a>,
  input: &'h [&'h Bitmap],
  coder: Coder<'a>,
  generic: Vec<Context>,
  refinement: Vec<Context>,
  new: Vec<Bitmap>,
  widths: Vec<u32>,
  height: u32,
  total_width: u32,
  pixels: u64,
  decoded: u32,
  class_start: u32,
}

fn in_band(decoded: Result<Option<i32>, DecodeError>) -> Result<i32, DecodeError> {
  match decoded {
    Ok(Some(value)) => Ok(value),
    Ok(None) => Err(DecodeError::UnexpectedOutOfBand),
    Err(fault) => Err(fault),
  }
}

pub(crate) fn decode(
  header: &Header<'_>,
  input: &[&Bitmap],
  custom: &[&HuffmanTable],
  retained: Option<&Retained>,
) -> Result<SymbolDictionary, DecodeError> {
  let (generic, refinement) = match (header.flags.contexts, retained) {
    (Contexts::Reused, Some(kept)) => (kept.generic.clone(), kept.refinement.clone()),
    (Contexts::Reused, None) => return Err(DecodeError::InvalidSymbol),
    (Contexts::Fresh, _) => {
      let Ok(generic_bits) = header.flags.template.context_bits();
      let Ok(refinement_bits) = header.flags.refinement_template.context_bits();

      let generic = arithmetic::contexts(generic_bits)?;
      let refinement = arithmetic::contexts(refinement_bits)?;

      (generic, refinement)
    }
  };
  decode_refinement(header, input, custom, generic, refinement)
}

fn decode_refinement(
  header: &Header<'_>,
  input: &[&Bitmap],
  custom: &[&HuffmanTable],
  generic: Vec<Context>,
  refinement: Vec<Context>,
) -> Result<SymbolDictionary, DecodeError> {
  let coder = coder(header, custom)?;
  let mut dictionary = Dictionary {
    header,
    input,
    coder,
    generic,
    refinement,
    new: Vec::new(),
    widths: Vec::new(),
    height: 0,
    total_width: 0,
    pixels: 0,
    decoded: 0,
    class_start: 0,
  };

  dictionary.classes()?;

  let exported = dictionary.export()?;
  let retained_2 = match header.flags.retention {
    Retention::Preserve => Some(Retained {
      generic: dictionary.generic,
      refinement: dictionary.refinement,
    }),
    Retention::Dropped => None,
  };

  Ok(SymbolDictionary {
    exported,
    retained: retained_2,
  })
}

impl Dictionary<'_, '_> {
  fn total(&self) -> Result<u32, DecodeError> {
    let Ok(held) = fitted::<_, u32>(self.input.len());

    held
      .checked_add(self.header.new)
      .ok_or(DecodeError::Overflow)
  }

  fn height_delta(&mut self) -> Result<i32, DecodeError> {
    match &mut self.coder {
      Coder::Huffman(huffman) => huffman.height.decode_in_band(&mut huffman.reader),
      Coder::Decoder(arithmetical) => {
        in_band(arithmetical.height.decode(&mut arithmetical.decoder))
      }
    }
  }

  fn width_delta(&mut self) -> Result<Option<i32>, DecodeError> {
    match &mut self.coder {
      Coder::Huffman(huffman) => huffman.width.decode(&mut huffman.reader),
      Coder::Decoder(arithmetical) => arithmetical.width.decode(&mut arithmetical.decoder),
    }
  }

  fn classes(&mut self) -> Result<(), DecodeError> {
    for _class in 0..MAX_SYMBOLS {
      match ::core::cmp::PartialOrd::partial_cmp(&(self.decoded), &(self.header.new)) {
        Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => return Ok(()),
        Some(::core::cmp::Ordering::Less) | None => {}
      }

      let delta = self.height_delta()?;

      self.classes_for_class(delta)?;
    }

    self.classes_partial_cmp()
  }

  fn classes_for_class(&mut self, delta: i32) -> Result<(), DecodeError> {
    let height = self
      .height
      .checked_add_signed(delta)
      .ok_or(DecodeError::Overflow)?;

    self.height = height;
    self.total_width = 0;
    self.class_start = self.decoded;
    self.widths_of_class()?;

    match (self.header.flags.entropy, self.header.flags.aggregation) {
      (Entropy::Huffman, Aggregation::Plain) => self.collective()?,
      (Entropy::Huffman, Aggregation::Refined) | (Entropy::Decoder, _) => {}
    }

    Ok(())
  }

  fn classes_partial_cmp(&mut self) -> Result<(), DecodeError> {
    match ::core::cmp::PartialOrd::partial_cmp(&(self.decoded), &(self.header.new)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => Ok(()),
      Some(::core::cmp::Ordering::Less) | None => Err(DecodeError::NoSymbols),
    }
  }

  fn widths_of_class(&mut self) -> Result<(), DecodeError> {
    let mut width = 0u32;

    for _symbol in 0..=self.header.new {
      let delta = self.width_delta()?;
      let delta_3 = match delta {
        Some(delta_2) => delta_2,
        None => return Ok(()),
      };

      self.widths_of_class_on_symbol(&mut width, delta_3)?;
      self.decoded = self.decoded.within_limits_add(1);
    }

    Ok(())
  }

  fn widths_of_class_on_symbol(
    &mut self,
    width: &mut u32,
    delta_3: i32,
  ) -> Result<(), DecodeError> {
    match ::core::cmp::PartialOrd::partial_cmp(&(self.decoded), &(self.header.new)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
        return Err(DecodeError::TooManySymbols);
      }
      Some(::core::cmp::Ordering::Less) | None => {}
    }

    self.widths_of_class_for_symbol(width, delta_3)?;
    Ok(())
  }

  fn widths_of_class_for_symbol(
    &mut self,
    width: &mut u32,
    delta_3: i32,
  ) -> Result<(), DecodeError> {
    let widened = width
      .checked_add_signed(delta_3)
      .ok_or(DecodeError::Overflow)?;
    let total_width = self
      .total_width
      .checked_add(widened)
      .ok_or(DecodeError::Overflow)?;

    *width = widened;
    self.total_width = total_width;
    self.pixels = self
      .pixels
      .within_limits_add(u64::from(*width).within_limits_multiply(u64::from(self.height)));

    match ::core::cmp::PartialOrd::partial_cmp(&(self.pixels), &(MAX_DICTIONARY_PIXELS)) {
      Some(::core::cmp::Ordering::Greater) => return Err(DecodeError::Overflow),
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    self.symbol(*width)?;
    Ok(())
  }

  fn symbol(&mut self, width: u32) -> Result<(), DecodeError> {
    let size = Size {
      width,
      height: self.height,
    };

    match (self.header.flags.entropy, self.header.flags.aggregation) {
      (Entropy::Decoder, Aggregation::Plain) => {
        self.symbol_for_plain(size)?;
      }
      (Entropy::Huffman, Aggregation::Plain) => self.widths.push(width),
      (_, Aggregation::Refined) => {
        let symbol = self.refined(size)?;

        self.new.push(symbol);
      }
    }

    Ok(())
  }

  fn symbol_for_plain(&mut self, size: Size<u32>) -> Result<(), DecodeError> {
    let mut region = Bitmap::white(size)?;
    let settings = Settings {
      template: self.header.flags.template,
      adaptive: self.header.adaptive,
      prediction: Prediction::Plain,
      skip: None,
    };

    match &mut self.coder {
      Coder::Decoder(arithmetical) => generic::decode(
        &mut region,
        &mut arithmetical.decoder,
        &mut self.generic,
        &settings,
      )?,
      Coder::Huffman(_) => return Err(DecodeError::InvalidSymbol),
    }

    self.new.push(region);
    Ok(())
  }

  fn aggregate_count(&mut self) -> Result<i32, DecodeError> {
    match &mut self.coder {
      Coder::Huffman(huffman) => huffman.aggregate.decode_in_band(&mut huffman.reader),
      Coder::Decoder(arithmetical) => {
        in_band(arithmetical.aggregate.decode(&mut arithmetical.decoder))
      }
    }
  }

  fn refined(&mut self, size: Size<u32>) -> Result<Bitmap, DecodeError> {
    let count = self.aggregate_count()?;

    match count.cmp(&1) {
      Ordering::Equal => self.single(size),
      Ordering::Greater => {
        let count_2 = u32::try_from(count).map_err(|_| DecodeError::Overflow)?;

        self.aggregated(size, count_2)
      }
      Ordering::Less => Err(DecodeError::InvalidSymbol),
    }
  }

  fn text_integers(&mut self, length: u32) -> Result<(), DecodeError> {
    match &mut self.coder {
      Coder::Decoder(arithmetical) => match arithmetical.text {
        TextContexts::Ready(_) => Ok(()),
        TextContexts::Uninitialized => {
          let integers = Integers::new(length)?;

          arithmetical.text = TextContexts::Ready(integers);

          Ok(())
        }
      },
      Coder::Huffman(_) => Ok(()),
    }
  }
}

fn lookup<'s>(
  input: &'s [&'s Bitmap],
  new: &'s [Bitmap],
  id: u32,
) -> Result<&'s Bitmap, DecodeError> {
  let Ok(at) = index(id);
  let found = match at.checked_sub(input.len()) {
    None => input.get(at).copied(),
    Some(later) => new.get(later),
  };

  found.ok_or(DecodeError::SymbolOutOfRange)
}

fn refinement_settings(header: &Header<'_>) -> Result<refinement::Settings, Never> {
  Ok(refinement::Settings {
    template: header.flags.refinement_template,
    adaptive: header.refinement_adaptive,
    prediction: Prediction::Plain,
  })
}

impl Dictionary<'_, '_> {
  fn single(&mut self, size: Size<u32>) -> Result<Bitmap, DecodeError> {
    let total = self.total()?;
    let Ok(length) = code_length(total);

    self.text_integers(length)?;

    let Dictionary {
      header,
      input,
      coder,
      refinement,
      new,
      ..
    } = self;
    let Ok(settings) = refinement_settings(header);
    let mut region = Bitmap::white(size)?;

    match coder {
      Coder::Huffman(huffman) => {
        let id = huffman.reader.bits(length.max(1))?;
        let x = huffman.offset.decode_in_band(&mut huffman.reader)?;
        let y = huffman.offset.decode_in_band(&mut huffman.reader)?;
        let bitmap = lookup(input, new, id)?;
        let against = Reference {
          bitmap,
          shift: Point { x, y },
        };
        let bytes = huffman.size.decode_in_band(&mut huffman.reader)?;
        let bytes_2 = u32::try_from(bytes).map_err(|_| DecodeError::Overflow)?;
        let Ok(()) = huffman.reader.align();
        let data = huffman.reader.bytes(bytes_2)?;
        let Ok(mut decoder) = Decoder::new(data);

        refinement::decode(&mut region, &mut decoder, refinement, &against, &settings)?;
      }
      Coder::Decoder(arithmetical) => {
        let integers = arithmetical.text.integers()?;
        let id = integers.identifier.decode(&mut arithmetical.decoder)?;
        let x = in_band(integers.x.decode(&mut arithmetical.decoder))?;
        let y = in_band(integers.y.decode(&mut arithmetical.decoder))?;
        let bitmap = lookup(input, new, id)?;
        let against = Reference {
          bitmap,
          shift: Point { x, y },
        };

        refinement::decode(
          &mut region,
          &mut arithmetical.decoder,
          refinement,
          &against,
          &settings,
        )?;
      }
    }

    Ok(region)
  }

  fn aggregated(&mut self, size: Size<u32>, count: u32) -> Result<Bitmap, DecodeError> {
    let total = self.total()?;
    let Ok(length) = code_length(total);

    self.text_integers(length)?;

    let Dictionary {
      header,
      input,
      coder,
      refinement,
      new,
      ..
    } = self;
    let Ok(refinement_settings) = refinement_settings(header);
    let settings = text::Settings {
      refining: Refining::Allowed,
      log_strip_size: 0,
      corner: CornerPosition::TopLeft,
      orientation: Orientation::Upright,
      operator: Operator::Or,
      default_pixel: Color::White,
      delta_s_offset: 0,
      refinement: refinement_settings,
      instances: count,
    };
    let mut all: Vec<&Bitmap> = input.to_vec();

    all.extend(new.iter());

    let mut region = Bitmap::white(size)?;

    match coder {
      Coder::Huffman(huffman) => {
        let Ok(selections) = Selections::aggregating();
        let tables = selections.resolve(&[])?;
        let Ok(prefix) = crate::huffman::prefix_of(length);
        let codes = HuffmanTable::uniform(total, prefix)?;
        let source = Source::Huffman {
          reader: &mut huffman.reader,
          tables,
          codes: &codes,
          contexts: refinement,
        };

        text::decode_with(source, &all, &settings, &mut region)?;
      }
      Coder::Decoder(arithmetical) => {
        let integers = arithmetical.text.integers()?;
        let source = Source::Decoder {
          decoder: &mut arithmetical.decoder,
          integers,
          contexts: refinement,
        };

        text::decode_with(source, &all, &settings, &mut region)?;
      }
    }

    Ok(region)
  }

  fn collective(&mut self) -> Result<(), DecodeError> {
    let size = Size {
      width: self.total_width,
      height: self.height,
    };
    let mut collective = Bitmap::white(size)?;

    match &mut self.coder {
      Coder::Huffman(huffman) => {
        let bytes_2 = Self::collective_on_huffman(huffman)?;
        let Ok(()) = huffman.reader.align();

        Self::collective_for_huffman(&mut collective, huffman, bytes_2)?;
      }
      Coder::Decoder(_) => return Err(DecodeError::InvalidSymbol),
    }

    self.collective_offset(&collective)
  }

  fn collective_on_huffman(huffman: &mut Box<Huffman<'_>>) -> Result<u32, DecodeError> {
    let bytes = huffman.collective.decode_in_band(&mut huffman.reader)?;
    u32::try_from(bytes).map_err(|_| DecodeError::Overflow)
  }

  fn collective_for_huffman(
    collective: &mut Bitmap,
    huffman: &mut Box<Huffman<'_>>,
    bytes_2: u32,
  ) -> Result<(), DecodeError> {
    match bytes_2 {
      0 => raw(collective, &mut huffman.reader)?,
      _ => {
        let data = huffman.reader.bytes(bytes_2)?;
        let _read = mmr::decode(collective, data)?;
      }
    }

    Ok(())
  }

  fn collective_offset(&mut self, collective: &Bitmap) -> Result<(), DecodeError> {
    let mut offset = 0u32;

    for at in self.class_start..self.decoded {
      let Ok(slot) = index(at);
      let held = self.widths.get(slot).ok_or(DecodeError::InvalidSymbol)?;
      let width = *held;
      let mut symbol = Bitmap::white(Size {
        width,
        height: self.height,
      })?;
      let start = i32::try_from(offset).map_err(|_| DecodeError::Overflow)?;
      let Ok(()) = symbol.combine(
        collective,
        Point {
          x: start.within_limits_reverse_sign(),
          y: 0,
        },
        Operator::Replace,
      );

      self.new.push(symbol);
      let advanced = offset.checked_add(width).ok_or(DecodeError::Overflow)?;

      offset = advanced;
    }

    Ok(())
  }

  fn run_length(&mut self) -> Result<u32, DecodeError> {
    let value = match &mut self.coder {
      Coder::Huffman(huffman) => huffman.export.decode_in_band(&mut huffman.reader),
      Coder::Decoder(arithmetical) => {
        in_band(arithmetical.export.decode(&mut arithmetical.decoder))
      }
    };
    let value_2 = value?;

    u32::try_from(value_2).map_err(|_| DecodeError::InvalidHuffmanCode)
  }

  fn export(&mut self) -> Result<Vec<Bitmap>, DecodeError> {
    let total = self.total()?;
    let mut exported = Vec::new();
    let mut at = 0u32;
    let mut export_run = ExportRun::Skip;

    for _run in 0..total.within_limits_multiply(2).within_limits_add(2) {
      match ::core::cmp::PartialOrd::partial_cmp(&(at), &(total)) {
        Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => break,
        Some(::core::cmp::Ordering::Less) | None => {}
      }

      let run = self.run_length()?;
      let end = at.checked_add(run).ok_or(DecodeError::Overflow)?;

      match ::core::cmp::PartialOrd::partial_cmp(&(end), &(total)) {
        Some(::core::cmp::Ordering::Greater) => return Err(DecodeError::SymbolOutOfRange),
        Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
      }

      export_run = match export_run {
        ExportRun::Emit => {
          for id in at..end {
            let found = lookup(self.input, &self.new, id)?;

            exported.push(found.clone());
          }

          ExportRun::Skip
        }
        ExportRun::Skip => ExportRun::Emit,
      };

      at = end;
    }

    let Ok(count) = fitted::<_, u32>(exported.len());

    match (at >= total, count == self.header.exported) {
      (true, true) => Ok(exported),
      (false, _) | (_, false) => Err(DecodeError::NoSymbols),
    }
  }
}

fn raw(collective: &mut Bitmap, reader: &mut Reader<'_>) -> Result<(), DecodeError> {
  let size = collective.size;

  for y in 0..size.height {
    for byte_x in 0..size.width.div_ceil(8) {
      let byte = reader.byte()?;

      for bit in 0..8u32 {
        let x = byte_x.within_limits_multiply(8).within_limits_add(bit);
        let pixel = u32::from(byte).wrapping_shr(7u32.within_limits_subtract(bit)) & 1;
        let Ok(()) = collective.put(Point { x, y }, pixel);
      }
    }
  }

  Ok(())
}
