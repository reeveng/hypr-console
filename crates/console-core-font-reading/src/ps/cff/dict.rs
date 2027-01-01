//! Parsing for PostScript DICTs.

use super::{
  blend::BlendState,
  stack::{Number, Stack},
};
pub use crate::ps::num::BcdValueScale;
use crate::{
  Cursor, ReadError,
  ps::{
    error::Error,
    hinting::{Blues, StemSnaps},
    num::{self, BcdComponents},
    string::Sid,
    transform::ScaledFontMatrix,
  },
  types::Fixed,
};
use core::ops::Range;

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum Operator {
  Version,
  Notice,
  FullName,
  FamilyName,
  Weight,
  FontBbox,
  CharstringsOffset,
  PrivateDictRange,
  VariationStoreOffset,
  Copyright,
  IsFixedPitch,
  ItalicAngle,
  UnderlinePosition,
  UnderlineThickness,
  PaintType,
  CharstringType,
  FontMatrix,
  StrokeWidth,
  FdArrayOffset,
  FdSelectOffset,
  BlueValues,
  OtherBlues,
  FamilyBlues,
  FamilyOtherBlues,
  SubrsOffset,
  VariationStoreIndex,
  BlueScale,
  BlueShift,
  BlueFuzz,
  LanguageGroup,
  ExpansionFactor,
  Encoding,
  Charset,
  UniqueId,
  Xuid,
  SyntheticBase,
  PostScript,
  BaseFontName,
  BaseFontBlend,
  Ros,
  CidFontVersion,
  CidFontRevision,
  CidFontType,
  CidCount,
  UidBase,
  FontName,
  StdHw,
  StdVw,
  DefaultWidthX,
  NominalWidthX,
  Blend,
  StemSnapH,
  StemSnapV,
  ForceBold,
  InitialRandomSeed,
}

impl Operator {
  #[must_use]
  fn from_opcode(opcode: u8) -> core::result::Result<Option<Self>, console_core_never::Never> {
    use Operator::*;

    Ok(Some(match opcode {
      0 => Version,
      1 => Notice,
      2 => FullName,
      3 => FamilyName,
      4 => Weight,
      5 => FontBbox,
      13 => UniqueId,
      14 => Xuid,
      15 => Charset,
      16 => Encoding,
      17 => CharstringsOffset,
      18 => PrivateDictRange,
      24 => VariationStoreOffset,

      6 => BlueValues,
      7 => OtherBlues,
      8 => FamilyBlues,
      9 => FamilyOtherBlues,
      10 => StdHw,
      11 => StdVw,
      19 => SubrsOffset,
      20 => DefaultWidthX,
      21 => NominalWidthX,
      22 => VariationStoreIndex,
      23 => Blend,

      _ => return Ok(None),
    }))
  }

  #[must_use]
  fn from_extended_opcode(
    opcode: u8,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    use Operator::*;

    Ok(Some(match opcode {
      0 => Copyright,
      1 => IsFixedPitch,
      2 => ItalicAngle,
      3 => UnderlinePosition,
      4 => UnderlineThickness,
      5 => PaintType,
      6 => CharstringType,
      7 => FontMatrix,
      8 => StrokeWidth,
      20 => SyntheticBase,
      21 => PostScript,
      22 => BaseFontName,
      23 => BaseFontBlend,
      30 => Ros,
      31 => CidFontVersion,
      32 => CidFontRevision,
      33 => CidFontType,
      34 => CidCount,
      35 => UidBase,
      36 => FdArrayOffset,
      37 => FdSelectOffset,
      38 => FontName,

      9 => BlueScale,
      10 => BlueShift,
      11 => BlueFuzz,
      12 => StemSnapH,
      13 => StemSnapV,
      14 => ForceBold,
      17 => LanguageGroup,
      18 => ExpansionFactor,
      19 => InitialRandomSeed,
      _ => return Ok(None),
    }))
  }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Token {
  Operator(Operator),
  Operand(Number, Option<BcdComponents>),
}

impl From<Operator> for Token {
  fn from(value: Operator) -> Self {
    Self::Operator(value)
  }
}

impl<T> From<T> for Token
where
  T: Into<Number>,
{
  fn from(value: T) -> Self {
    Self::Operand(
      <_ as ::core::convert::Into<crate::ps::cff::stack::Number>>::into(value),
      None,
    )
  }
}

#[must_use = "iterators are lazy and must be consumed"]
pub fn tokens(
  dict_data: &[u8],
) -> Result<impl Iterator<Item = Result<Token, Error>> + '_ + Clone, console_core_never::Never> {
  let Ok(data) = crate::FontData::new(dict_data);
  let Ok(cursor) = data.cursor();
  Ok(
    core::iter::repeat_n((), dict_data.len()).scan(cursor, |cursor_2, ()| {
      match cursor_2.remaining_bytes() {
        Ok(0) => None,
        Ok(_remaining) => Some(parse_token(cursor_2)),
      }
    }),
  )
}

fn parse_token(cursor: &mut Cursor) -> Result<Token, Error> {
  const ESCAPE: u8 = 12;
  let byte = cursor.read::<u8>()?;

  Ok(match byte {
    ESCAPE => {
      let opcode = cursor.read::<u8>()?;
      let Ok(operator) = Operator::from_extended_opcode(opcode);
      let extended = operator.ok_or(Error::InvalidDictOperator(opcode))?;

      Token::Operator(extended)
    }
    28 | 29 | 32..=254 => {
      let integer = num::parse_int(cursor, byte)?;

      Token::Operand(Number::from(integer), None)
    }
    30 => {
      let components = BcdComponents::parse(cursor)?;
      let Ok(value) = components.value(BcdValueScale::Plain);

      Token::Operand(Number::from(value), Some(components))
    }
    opcode => {
      let Ok(operator) = Operator::from_opcode(opcode);
      let standard = operator.ok_or(Error::InvalidDictOperator(opcode))?;

      Token::Operator(standard)
    }
  })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Boldness {
  Normal,
  Forced,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Entry {
  Version(Sid),
  Notice(Sid),
  FullName(Sid),
  FamilyName(Sid),
  Weight(Sid),
  FontBbox([Fixed; 4]),
  CharstringsOffset(u64),
  PrivateDictRange(Range<u64>),
  VariationStoreOffset(u64),
  Copyright(Sid),
  IsFixedPitch(crate::ps::Pitch),
  ItalicAngle(Fixed),
  UnderlinePosition(Fixed),
  UnderlineThickness(Fixed),
  PaintType(i32),
  CharstringType(i32),
  FontMatrix(ScaledFontMatrix),
  StrokeWidth(Fixed),
  FdArrayOffset(u64),
  FdSelectOffset(u64),
  BlueValues(Blues),
  OtherBlues(Blues),
  FamilyBlues(Blues),
  FamilyOtherBlues(Blues),
  SubrsOffset(u64),
  VariationStoreIndex(u16),
  BlueScale(Fixed),
  BlueShift(Fixed),
  BlueFuzz(Fixed),
  LanguageGroup(i32),
  ExpansionFactor(Fixed),
  Encoding(u64),
  Charset(u64),
  UniqueId(i32),
  Xuid,
  SyntheticBase(i32),
  PostScript(Sid),
  BaseFontName(Sid),
  BaseFontBlend,
  Ros {
    registry: Sid,
    ordering: Sid,
    supplement: Fixed,
  },
  CidFontVersion(Fixed),
  CidFontRevision(Fixed),
  CidFontType(i32),
  CidCount(u32),
  UidBase(i32),
  FontName(Sid),
  StdHw(Fixed),
  StdVw(Fixed),
  DefaultWidthX(Fixed),
  NominalWidthX(Fixed),
  StemSnapH(StemSnaps),
  StemSnapV(StemSnaps),
  ForceBold(Boldness),
  InitialRandomSeed(i32),
}

#[must_use = "iterators are lazy and must be consumed"]
pub fn entries<'a>(
  dict_data: &'a [u8],
  blend_state: Option<BlendState<'a>>,
) -> Result<impl Iterator<Item = Result<Entry, Error>> + 'a, console_core_never::Never> {
  let Ok(data) = crate::FontData::new(dict_data);
  let Ok(cursor) = data.cursor();
  let initial = (
    cursor,
    {
      let Ok(parsed) = Stack::new();
      parsed
    },
    None,
    blend_state,
    0,
  );
  Ok(
    core::iter::repeat_n((), dict_data.len()).scan(initial, move |state, ()| {
      let (cursor_3, stack, last_bcd_components, blend_state_2, cursor_pos) = state;
      let Ok(remaining) = cursor_3.remaining_bytes();

      for _ in 0..remaining {
        let Ok(value_5) = cursor_3.remaining_bytes();

        match value_5 {
          0 => {
            return None;
          }
          _ => {}
        }

        let token = match parse_token(cursor_3) {
          Ok(token) => token,
          Err(Error::InvalidDictOperator(_)) => {
            let Ok(()) = stack.clear();
            continue;
          }
          Err(e) => return Some(Err(e)),
        };

        match token {
          Token::Operand(number, bcd_components) => {
            *last_bcd_components = bcd_components;

            match stack.push(number) {
              Ok(_) => continue,
              Err(e) => return Some(Err(e)),
            }
          }
          Token::Operator(op) => {
            use Operator::*;

            match op {
              VariationStoreIndex => {
                let store = match blend_state_2.as_mut() {
                  Some(active) => active,
                  None => return Some(Err(Error::MissingBlendState)),
                };
                let operand = match stack.get_i32(0) {
                  Ok(value) => value,
                  Err(error) => return Some(Err(error)),
                };
                let Ok(index) = console_core_number_conversion::wrapped::<_, u16>(operand);

                match store.set_store_index(index) {
                  Ok(()) => {}
                  Err(error) => return Some(Err(error)),
                }
              }
              Blend => {
                let active = match blend_state_2.as_ref() {
                  Some(active) => active,
                  None => return Some(Err(Error::MissingBlendState)),
                };

                match stack.apply_blend(active) {
                  Ok(()) => continue,
                  Err(error) => return Some(Err(error)),
                }
              }
              BlueScale => match last_bcd_components.take() {
                Some(components) => {
                  stack
                    .pop_fixed()
                    .map_or_else(|_invalid_bcd_operand| None, Some)?;
                  let Ok(scaled) = components.value(BcdValueScale::BlueScale);
                  stack
                    .push(scaled)
                    .map_or_else(|_operand_stack_full| None, Some)?;
                }
                None => {}
              },
              FontMatrix => {
                let Ok(()) = stack.clear();
                *last_bcd_components = None;
                let Ok(source) = crate::FontData::new(dict_data);
                let Ok(mut matrix_cursor) = source.cursor();
                let Ok(()) = matrix_cursor.advance_by(*cursor_pos);
                let Ok(parse) = ScaledFontMatrix::parse(&mut matrix_cursor);

                match parse {
                  Some(matrix) => return Some(Ok(Entry::FontMatrix(matrix))),
                  None => continue,
                }
              }
              Version | Notice | FullName | FamilyName | Weight | FontBbox
              | CharstringsOffset | PrivateDictRange | VariationStoreOffset | Copyright
              | IsFixedPitch | ItalicAngle | UnderlinePosition | UnderlineThickness
              | PaintType | CharstringType | StrokeWidth | FdArrayOffset | FdSelectOffset
              | BlueValues | OtherBlues | FamilyBlues | FamilyOtherBlues | SubrsOffset
              | BlueShift | BlueFuzz | LanguageGroup | ExpansionFactor | Encoding | Charset
              | UniqueId | Xuid | SyntheticBase | PostScript | BaseFontName | BaseFontBlend
              | Ros | CidFontVersion | CidFontRevision | CidFontType | CidCount | UidBase
              | FontName | StdHw | StdVw | DefaultWidthX | NominalWidthX | StemSnapH
              | StemSnapV | ForceBold | InitialRandomSeed => {}
            }

            *last_bcd_components = None;
            let entry = parse_entry(op, stack);
            let Ok(()) = stack.clear();
            *cursor_pos = match cursor_3.position() {
              Ok(value) => value,
              Err(_invalid_dict_position) => Default::default(),
            };
            return Some(entry);
          }
        }
      }

      None
    }),
  )
}

fn parse_entry(op: Operator, stack: &mut Stack) -> Result<Entry, Error> {
  use Operator::*;
  Ok(match op {
    Version => {
      let pop_i32 = stack.pop_i32()?;

      Entry::Version(<crate::ps::string::Sid as ::core::convert::From<
        ::core::primitive::i32,
      >>::from(pop_i32))
    }
    Notice => {
      let pop_i32 = stack.pop_i32()?;

      Entry::Notice(<crate::ps::string::Sid as ::core::convert::From<
        ::core::primitive::i32,
      >>::from(pop_i32))
    }
    FullName => {
      let pop_i32 = stack.pop_i32()?;

      Entry::FullName(<crate::ps::string::Sid as ::core::convert::From<
        ::core::primitive::i32,
      >>::from(pop_i32))
    }
    FamilyName => {
      let pop_i32 = stack.pop_i32()?;

      Entry::FamilyName(<crate::ps::string::Sid as ::core::convert::From<
        ::core::primitive::i32,
      >>::from(pop_i32))
    }
    Weight => {
      let pop_i32 = stack.pop_i32()?;

      Entry::Weight(<crate::ps::string::Sid as ::core::convert::From<
        ::core::primitive::i32,
      >>::from(pop_i32))
    }
    FontBbox => {
      let left = stack.get_fixed(0)?;
      let bottom = stack.get_fixed(1)?;
      let right = stack.get_fixed(2)?;
      let top = stack.get_fixed(3)?;

      Entry::FontBbox([left, bottom, right, top])
    }
    CharstringsOffset => Entry::CharstringsOffset({
      let pop_i32 = stack.pop_i32()?;
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(pop_i32);
      migrated_value
    }),
    PrivateDictRange => {
      let (start, end) = parse_private_dict_range(stack)?;
      Entry::PrivateDictRange(start..end)
    }
    VariationStoreOffset => Entry::VariationStoreOffset({
      let pop_i32 = stack.pop_i32()?;
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(pop_i32);
      migrated_value
    }),
    Copyright => {
      let pop_i32 = stack.pop_i32()?;

      Entry::Copyright(<crate::ps::string::Sid as ::core::convert::From<
        ::core::primitive::i32,
      >>::from(pop_i32))
    }
    IsFixedPitch => {
      let pop_i32 = stack.pop_i32()?;

      Entry::IsFixedPitch(match pop_i32 {
        0 => crate::ps::Pitch::Proportional,
        _ => crate::ps::Pitch::Fixed,
      })
    }
    ItalicAngle => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::ItalicAngle(pop_fixed)
    }
    UnderlinePosition => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::UnderlinePosition(pop_fixed)
    }
    UnderlineThickness => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::UnderlineThickness(pop_fixed)
    }
    PaintType => {
      let pop_i32 = stack.pop_i32()?;

      Entry::PaintType(pop_i32)
    }
    CharstringType => {
      let pop_i32 = stack.pop_i32()?;

      Entry::CharstringType(pop_i32)
    }
    FontMatrix => {
      return Err(Error::Read(ReadError::MalformedData(
        "unexpected font matrix",
      )));
    }
    StrokeWidth => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::StrokeWidth(pop_fixed)
    }
    FdArrayOffset => Entry::FdArrayOffset({
      let pop_i32 = stack.pop_i32()?;
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(pop_i32);
      migrated_value
    }),
    FdSelectOffset => Entry::FdSelectOffset({
      let pop_i32 = stack.pop_i32()?;
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(pop_i32);
      migrated_value
    }),
    BlueValues => {
      let Ok(()) = stack.apply_delta_prefix_sum();
      Entry::BlueValues({
        let Ok(parsed) = Blues::new({
          let Ok(parsed) = stack.fixed_values();
          parsed
        });
        parsed
      })
    }
    OtherBlues => {
      let Ok(()) = stack.apply_delta_prefix_sum();
      Entry::OtherBlues({
        let Ok(parsed) = Blues::new({
          let Ok(parsed) = stack.fixed_values();
          parsed
        });
        parsed
      })
    }
    FamilyBlues => {
      let Ok(()) = stack.apply_delta_prefix_sum();
      Entry::FamilyBlues({
        let Ok(parsed) = Blues::new({
          let Ok(parsed) = stack.fixed_values();
          parsed
        });
        parsed
      })
    }
    FamilyOtherBlues => {
      let Ok(()) = stack.apply_delta_prefix_sum();
      Entry::FamilyOtherBlues({
        let Ok(parsed) = Blues::new({
          let Ok(parsed) = stack.fixed_values();
          parsed
        });
        parsed
      })
    }
    SubrsOffset => Entry::SubrsOffset({
      let pop_i32 = stack.pop_i32()?;
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(pop_i32);
      migrated_value
    }),
    VariationStoreIndex => Entry::VariationStoreIndex({
      let pop_i32 = stack.pop_i32()?;
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(pop_i32);
      migrated_value
    }),
    BlueScale => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::BlueScale(pop_fixed)
    }
    BlueShift => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::BlueShift(pop_fixed)
    }
    BlueFuzz => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::BlueFuzz(pop_fixed)
    }
    LanguageGroup => {
      let pop_i32 = stack.pop_i32()?;

      Entry::LanguageGroup(pop_i32)
    }
    ExpansionFactor => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::ExpansionFactor(pop_fixed)
    }
    Encoding => Entry::Encoding({
      let pop_i32 = stack.pop_i32()?;
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(pop_i32);
      migrated_value
    }),
    Charset => Entry::Charset({
      let pop_i32 = stack.pop_i32()?;
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(pop_i32);
      migrated_value
    }),
    UniqueId => {
      let pop_i32 = stack.pop_i32()?;

      Entry::UniqueId(pop_i32)
    }
    Xuid => Entry::Xuid,
    SyntheticBase => {
      let pop_i32 = stack.pop_i32()?;

      Entry::SyntheticBase(pop_i32)
    }
    PostScript => {
      let pop_i32 = stack.pop_i32()?;

      Entry::PostScript(<crate::ps::string::Sid as ::core::convert::From<
        ::core::primitive::i32,
      >>::from(pop_i32))
    }
    BaseFontName => {
      let pop_i32 = stack.pop_i32()?;

      Entry::BaseFontName(<crate::ps::string::Sid as ::core::convert::From<
        ::core::primitive::i32,
      >>::from(pop_i32))
    }
    BaseFontBlend => Entry::BaseFontBlend,
    Ros => {
      let registry = stack.get_i32(0)?;
      let ordering = stack.get_i32(1)?;
      let supplement = stack.get_fixed(2)?;

      Entry::Ros {
        registry: Sid::from(registry),
        ordering: Sid::from(ordering),
        supplement,
      }
    }
    CidFontVersion => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::CidFontVersion(pop_fixed)
    }
    CidFontRevision => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::CidFontRevision(pop_fixed)
    }
    CidFontType => {
      let pop_i32 = stack.pop_i32()?;

      Entry::CidFontType(pop_i32)
    }
    CidCount => Entry::CidCount({
      let pop_i32 = stack.pop_i32()?;
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(pop_i32);
      migrated_value
    }),
    UidBase => {
      let pop_i32 = stack.pop_i32()?;

      Entry::UidBase(pop_i32)
    }
    FontName => {
      let pop_i32 = stack.pop_i32()?;

      Entry::FontName(<crate::ps::string::Sid as ::core::convert::From<
        ::core::primitive::i32,
      >>::from(pop_i32))
    }
    StdHw => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::StdHw(pop_fixed)
    }
    StdVw => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::StdVw(pop_fixed)
    }
    DefaultWidthX => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::DefaultWidthX(pop_fixed)
    }
    NominalWidthX => {
      let pop_fixed = stack.pop_fixed()?;

      Entry::NominalWidthX(pop_fixed)
    }
    StemSnapH => {
      let Ok(()) = stack.apply_delta_prefix_sum();
      Entry::StemSnapH({
        let Ok(parsed) = StemSnaps::new({
          let Ok(parsed) = stack.fixed_values();
          parsed
        });
        parsed
      })
    }
    StemSnapV => {
      let Ok(()) = stack.apply_delta_prefix_sum();
      Entry::StemSnapV({
        let Ok(parsed) = StemSnaps::new({
          let Ok(parsed) = stack.fixed_values();
          parsed
        });
        parsed
      })
    }
    ForceBold => {
      let pop_i32 = stack.pop_i32()?;

      Entry::ForceBold(match pop_i32 {
        0 => Boldness::Normal,
        _nonzero => Boldness::Forced,
      })
    }
    InitialRandomSeed => {
      let pop_i32 = stack.pop_i32()?;

      Entry::InitialRandomSeed(pop_i32)
    }

    Blend => {
      return Err(Error::Read(ReadError::MalformedData(
        "unexpected blend operator",
      )));
    }
  })
}

fn parse_private_dict_range(stack: &mut Stack) -> Result<(u64, u64), Error> {
  let len = {
    let checked_value = stack.get_i32(0)?;
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(checked_value);
    migrated_value
  };
  let start = {
    let checked_value_2 = stack.get_i32(1)?;
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(checked_value_2);
    migrated_value
  };
  let end = start.checked_add(len).ok_or(ReadError::OutOfBounds)?;
  Ok((start, end))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{
    FontData, FontRead, FontRef, TableProvider, tables::variations::ItemVariationStore,
    types::F2Dot14,
  };

  #[test]
  fn example_top_dict_tokens() -> Result<(), Error> {
    use Operator::*;
    let top_dict_data = console_core_font_fixtures::cff2::EXAMPLE
      .get(5..12)
      .ok_or(crate::ReadError::OutOfBounds)?;
    let Ok(parsed_tokens) = tokens(top_dict_data);
    let tokens: Vec<_> = parsed_tokens.collect::<Result<_, _>>()?;
    let expected: &[Token] = &[
            <crate::ps::cff::dict::Token as ::core::convert::From<::core::primitive::i32>>::from(
                68,
            ),
            <crate::ps::cff::dict::Token as ::core::convert::From<
                crate::ps::cff::dict::Operator,
            >>::from(FdArrayOffset),
            <crate::ps::cff::dict::Token as ::core::convert::From<::core::primitive::i32>>::from(
                56,
            ),
            <crate::ps::cff::dict::Token as ::core::convert::From<
                crate::ps::cff::dict::Operator,
            >>::from(CharstringsOffset),
            <crate::ps::cff::dict::Token as ::core::convert::From<::core::primitive::i32>>::from(
                16,
            ),
            <crate::ps::cff::dict::Token as ::core::convert::From<
                crate::ps::cff::dict::Operator,
            >>::from(VariationStoreOffset),
        ];
    assert_eq!(&tokens, expected);
    Ok(())
  }

  #[test]
  fn example_top_dict_entries() -> Result<(), Error> {
    use Entry::*;
    let top_dict_data = console_core_font_fixtures::cff2::EXAMPLE
      .get(0x5..=0xB)
      .ok_or(crate::ReadError::OutOfBounds)?;
    let Ok(parsed_entries) = entries(top_dict_data, None);
    let entries: Vec<_> = parsed_entries.collect::<Result<_, _>>()?;
    let expected: &[Entry] = &[
      FdArrayOffset(68),
      CharstringsOffset(56),
      VariationStoreOffset(16),
    ];
    assert_eq!(&entries, expected);
    Ok(())
  }

  #[test]
  fn example_private_dict_entries() -> ::core::result::Result<(), crate::test_support::Failure> {
    use Entry::*;
    let private_dict_data = crate::test_support::fixture_value(
      console_core_font_fixtures::cff2::EXAMPLE.get(0x4f..=0xc0),
      "CFF2 fixture private DICT",
    )?;
    let variation_data = crate::test_support::fixture_value(
      console_core_font_fixtures::cff2::EXAMPLE.get(18..),
      "CFF2 fixture variation store bytes",
    )?;
    let Ok(store_data) = FontData::new(variation_data);
    let store = ItemVariationStore::read(store_data)?;
    let coords = &[F2Dot14::ZERO];
    let blend_state =
      crate::test_support::fixture_value(BlendState::new(store, coords, 0), "CFF2 blend state")?;
    let Ok(parsed_entries_2) = entries(private_dict_data, Some(blend_state));
    let entries: Vec<_> = parsed_entries_2.collect::<Result<_, _>>()?;

    let fixture_fixed = |&value: &f64| {
      let Ok(fixed) = Fixed::from_f64(value);

      fixed
    };

    let Ok(blue_scale) = Fixed::from_f64(0.037506103515625);
    let Ok(std_hw) = Fixed::from_i32(55);
    let Ok(std_vw) = Fixed::from_i32(80);
    let expected: &[Entry] = &[
      BlueValues({
        let Ok(parsed) = Blues::new(
          [
            -20.0, 0.0, 472.0, 490.0, 525.0, 540.0, 645.0, 660.0, 670.0, 690.0, 730.0, 750.0,
          ]
          .iter()
          .map(fixture_fixed),
        );
        parsed
      }),
      OtherBlues({
        let Ok(parsed) = Blues::new([-250.0, -240.0].iter().map(fixture_fixed));
        parsed
      }),
      FamilyBlues({
        let Ok(parsed) = Blues::new(
          [
            -20.0, 0.0, 473.0, 491.0, 525.0, 540.0, 644.0, 659.0, 669.0, 689.0, 729.0, 749.0,
          ]
          .iter()
          .map(fixture_fixed),
        );
        parsed
      }),
      FamilyOtherBlues({
        let Ok(parsed) = Blues::new([-249.0, -239.0].iter().map(fixture_fixed));
        parsed
      }),
      BlueScale(blue_scale),
      BlueFuzz(Fixed::ZERO),
      StdHw(std_hw),
      StdVw(std_vw),
      StemSnapH({
        let Ok(parsed) = StemSnaps::new([40.0, 55.0].iter().map(fixture_fixed));
        parsed
      }),
      StemSnapV({
        let Ok(parsed) = StemSnaps::new([80.0, 90.0].iter().map(fixture_fixed));
        parsed
      }),
      SubrsOffset(114),
    ];
    assert_eq!(&entries, expected);

    Ok(())
  }

  #[test]
  fn noto_serif_display_top_dict_entries()
  -> ::core::result::Result<(), crate::test_support::Failure> {
    use Entry::*;
    let fixture_value = crate::test_support::fixture_value(
      FontRef::new(console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED),
      "fixture value",
    )?;
    let top_dict_data = {
      let Ok(parsed) =
        { crate::test_support::fixture_value(fixture_value.cff(), "fixture value")? }.top_dicts();
      parsed
    }
    .get(0)?;
    let Ok(parsed_entries_3) = entries(top_dict_data, None);
    let entries: Vec<_> = parsed_entries_3.collect::<Result<_, _>>()?;
    let expected = &[
      Version({
        let Ok(parsed) = Sid::new(391);
        parsed
      }),
      Notice({
        let Ok(parsed) = Sid::new(392);
        parsed
      }),
      Copyright({
        let Ok(parsed) = Sid::new(393);
        parsed
      }),
      FullName({
        let Ok(parsed) = Sid::new(394);
        parsed
      }),
      FamilyName({
        let Ok(parsed) = Sid::new(395);
        parsed
      }),
      FontBbox([-693.0, -470.0, 2797.0, 1048.0].map(|argument| {
        let Ok(value_11) = Fixed::from_f64(argument);

        value_11
      })),
      Charset(517),
      PrivateDictRange(549..587),
      CharstringsOffset(521),
    ];
    assert_eq!(&entries, expected);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn private_dict_range_avoid_overflow() {
    let private_dict =
      console_core_font_fixtures::be_buffer! { (29u8), (-1i32), (29u8), (-1i32), (18u8) }
        .to_vec();

    let Ok(parsed_entries_4) = entries(&private_dict, None);
    let _ = parsed_entries_4.count();
  }

  #[test]
  fn read_font_matrix() -> ::core::result::Result<(), crate::test_support::Failure> {
    let dict_data = [
      30u8, 10, 0, 31, 139, 30, 10, 0, 1, 103, 255, 30, 10, 0, 31, 139, 139, 12, 7,
    ];
    let matrix = {
      let Ok(mut parsed_entries_5) = entries(&dict_data, None);
      let fixture_value =
        crate::test_support::fixture_value(parsed_entries_5.next(), "fixture value")?;
      let outcome_matrix = fixture_value?;

      match outcome_matrix {
        Entry::FontMatrix(matched_matrix) => matched_matrix,
        crate::ps::cff::dict::Entry::Version(..)
        | crate::ps::cff::dict::Entry::Notice(..)
        | crate::ps::cff::dict::Entry::FullName(..)
        | crate::ps::cff::dict::Entry::FamilyName(..)
        | crate::ps::cff::dict::Entry::Weight(..)
        | crate::ps::cff::dict::Entry::FontBbox(..)
        | crate::ps::cff::dict::Entry::CharstringsOffset(..)
        | crate::ps::cff::dict::Entry::PrivateDictRange(..)
        | crate::ps::cff::dict::Entry::VariationStoreOffset(..)
        | crate::ps::cff::dict::Entry::Copyright(..)
        | crate::ps::cff::dict::Entry::IsFixedPitch(..)
        | crate::ps::cff::dict::Entry::ItalicAngle(..)
        | crate::ps::cff::dict::Entry::UnderlinePosition(..)
        | crate::ps::cff::dict::Entry::UnderlineThickness(..)
        | crate::ps::cff::dict::Entry::PaintType(..)
        | crate::ps::cff::dict::Entry::CharstringType(..)
        | crate::ps::cff::dict::Entry::StrokeWidth(..)
        | crate::ps::cff::dict::Entry::FdArrayOffset(..)
        | crate::ps::cff::dict::Entry::FdSelectOffset(..)
        | crate::ps::cff::dict::Entry::BlueValues(..)
        | crate::ps::cff::dict::Entry::OtherBlues(..)
        | crate::ps::cff::dict::Entry::FamilyBlues(..)
        | crate::ps::cff::dict::Entry::FamilyOtherBlues(..)
        | crate::ps::cff::dict::Entry::SubrsOffset(..)
        | crate::ps::cff::dict::Entry::VariationStoreIndex(..)
        | crate::ps::cff::dict::Entry::BlueScale(..)
        | crate::ps::cff::dict::Entry::BlueShift(..)
        | crate::ps::cff::dict::Entry::BlueFuzz(..)
        | crate::ps::cff::dict::Entry::LanguageGroup(..)
        | crate::ps::cff::dict::Entry::ExpansionFactor(..)
        | crate::ps::cff::dict::Entry::Encoding(..)
        | crate::ps::cff::dict::Entry::Charset(..)
        | crate::ps::cff::dict::Entry::UniqueId(..)
        | crate::ps::cff::dict::Entry::Xuid
        | crate::ps::cff::dict::Entry::SyntheticBase(..)
        | crate::ps::cff::dict::Entry::PostScript(..)
        | crate::ps::cff::dict::Entry::BaseFontName(..)
        | crate::ps::cff::dict::Entry::BaseFontBlend
        | crate::ps::cff::dict::Entry::Ros { .. }
        | crate::ps::cff::dict::Entry::CidFontVersion(..)
        | crate::ps::cff::dict::Entry::CidFontRevision(..)
        | crate::ps::cff::dict::Entry::CidFontType(..)
        | crate::ps::cff::dict::Entry::CidCount(..)
        | crate::ps::cff::dict::Entry::UidBase(..)
        | crate::ps::cff::dict::Entry::FontName(..)
        | crate::ps::cff::dict::Entry::StdHw(..)
        | crate::ps::cff::dict::Entry::StdVw(..)
        | crate::ps::cff::dict::Entry::DefaultWidthX(..)
        | crate::ps::cff::dict::Entry::NominalWidthX(..)
        | crate::ps::cff::dict::Entry::StemSnapH(..)
        | crate::ps::cff::dict::Entry::StemSnapV(..)
        | crate::ps::cff::dict::Entry::ForceBold(..)
        | crate::ps::cff::dict::Entry::InitialRandomSeed(..) => {
          return Err(crate::test_support::Failure::from(
            "This was totally a font matrix",
          ));
        }
      }
    };

    assert_eq!(
      ({
        let Ok(value) = matrix.matrix.elements();
        value
      }),
      [
        Fixed::ONE,
        Fixed::ZERO,
        ({
          let Ok(explicit_value) = Fixed::from_f64(0.167007446289062);
          explicit_value
        }),
        Fixed::ONE,
        Fixed::ZERO,
        Fixed::ZERO,
      ]
    );
    ::core::result::Result::Ok(())
  }

  #[test]
  fn parse_degenerate_font_matrix() {
    let dict_data = [
      30u8, 0x0F, 30, 0x0F, 30, 0x0F, 30, 0x0F, 30, 0x0F, 30, 0x0F, 12, 7,
    ];

    assert!(
      {
        let Ok(parsed) = entries(&dict_data, None);
        parsed
      }
      .next()
      .is_none()
    );
  }
}
