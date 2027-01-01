//! PostScript encodings.
//!
//! This maps font specific character codes to string ids.
//!
//! See "Glyph Organization" at <https://adobe-type-tools.github.io/font-tech-notes/pdfs/5176.CFF.pdf#page=18>
//! for an explanation of how charsets, encodings and glyphs are related.

use super::charset::Charset;
use crate::{
  Cursor, FontData, GlyphId, Presence, ReadError,
  ps::{encoding::PredefinedEncoding, string::Sid},
};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_schema::{Effect, Identity, Schema, first_by_key};

pub type Range1 = super::v1::EncodingRange1;
pub type Supplement = super::v1::EncodingSupplement;

#[derive(Clone)]
pub enum Encoding<'a> {
  Predefined(PredefinedEncoding),
  Custom(CustomEncoding<'a>),
}

impl<'a> Encoding<'a> {
  pub fn new(data: &'a [u8], offset: u64) -> Result<Self, ReadError> {
    match offset {
      0 => Ok(Self::Predefined(PredefinedEncoding::Standard)),
      1 => Ok(Self::Predefined(PredefinedEncoding::Expert)),
      _ => {
        let Ok(value_4) = console_core_number_conversion::indices_from(offset..);

        let checked_value = data.get(value_4).ok_or(ReadError::OutOfBounds)?;
        CustomEncoding::new(checked_value).map(Self::Custom)
      }
    }
  }

  pub fn map(
    &self,
    charset: &Charset,
    code: u8,
  ) -> Result<Option<GlyphId>, console_core_never::Never> {
    match self {
      Self::Predefined(predefined) => {
        let Ok(sid) = predefined.sid(code);
        Ok(sid.and_then(|id| match charset.glyph_id(id) {
          Ok(glyph) => Some(glyph),
          Err(_unreadable_charset) => None,
        }))
      }
      Self::Custom(custom) => custom.map(charset, code),
    }
  }
}

#[derive(Clone)]
pub enum CustomEncoding<'a> {
  Format0(&'a [u8], &'a [Supplement]),
  Format1(&'a [Range1], &'a [Supplement]),
}

impl<'a> CustomEncoding<'a> {
  pub fn new(data: &'a [u8]) -> Result<Self, ReadError> {
    let Ok(value_1) = FontData::new(data);

    let Ok(mut cursor) = value_1.cursor();
    let header = cursor.read::<u8>()?;
    let Ok(supplement) = Self::prepare_supplement(header);
    let format = header & 0x7F;

    match format {
      0 => Self::read_format0(&mut cursor, supplement),
      1 => Self::read_format1(&mut cursor, supplement),
      _ => Err(ReadError::InvalidFormat({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i64>(format);
        migrated_value
      })),
    }
  }

  fn prepare_supplement(header: u8) -> core::result::Result<Presence, console_core_never::Never> {
    Ok(match header & 0x80 {
      0 => Presence::Absent,
      _ => Presence::Present,
    })
  }

  fn read_format0(cursor: &mut Cursor<'a>, supplement: Presence) -> Result<Self, ReadError> {
    let count = cursor.read::<u8>()?;
    let codes = cursor.read_array(u64::from(count))?;
    let extra = Self::read_supplement(cursor, supplement)?;
    Ok(Self::Format0(codes, extra))
  }

  fn read_format1(cursor: &mut Cursor<'a>, supplement: Presence) -> Result<Self, ReadError> {
    let count = cursor.read::<u8>()?;
    let ranges = cursor.read_array(u64::from(count))?;
    let extra = Self::read_supplement(cursor, supplement)?;
    Ok(Self::Format1(ranges, extra))
  }

  fn read_supplement(
    cursor: &mut Cursor<'a>,
    supplement: Presence,
  ) -> Result<&'a [Supplement], ReadError> {
    match supplement {
      Presence::Absent => Ok(&[]),
      Presence::Present => {
        let count = cursor.read::<u8>()?;
        cursor.read_array(u64::from(count))
      }
    }
  }

  pub fn map(
    &self,
    charset: &Charset,
    code: u8,
  ) -> Result<Option<GlyphId>, console_core_never::Never> {
    let read_sup = |sup: &[Supplement]| {
      let Ok(found) = first_by_key(sup, &code, |s| &s.code).run(&mut ());
      found.and_then(|s| {
        let Ok(value_2) = s.glyph.get();

        charset
          .glyph_id({
            let Ok(parsed) = Sid::new(value_2);
            parsed
          })
          .map_or_else(|_unreadable_font_data| None, Some)
      })
    };

    Ok(match self {
      Self::Format0(codes, sup) => read_sup(sup).or_else(|| {
        let Ok(position) = Identity::<u8>::SCHEMA
          .position_by_key(codes, &code, |c| c)
          .run(&mut ());
        position.map(|gid| {
          let Ok(value_5) = GlyphId::new(::core::primitive::u32::wrapping_add(
            {
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(gid);
              migrated_value
            },
            1,
          ));

          value_5
        })
      }),
      Self::Format1(ranges, sup) => read_sup(sup).or_else(|| {
        let mut gid = 1u32;

        for range in ranges.iter() {
          let end = range.first.within_limits_add(range.n_left);

          match console_core_arithmetic::checked_in(code, range.first..=end) {
            Ok(_) => {
              {
                let (explicit_arithmetic_amount, explicit_arithmetic_place) = (
                  {
                    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(
                      ::core::primitive::u8::wrapping_sub(code, range.first),
                    );
                    migrated_value
                  },
                  &mut gid,
                );
                *explicit_arithmetic_place = ::core::primitive::u32::wrapping_add(
                  *explicit_arithmetic_place,
                  explicit_arithmetic_amount,
                )
              };

              let Ok(value_3) = GlyphId::new(gid);

              return Some(value_3);
            }
            Err(_out_of_range) => {
              let (explicit_arithmetic_amount, explicit_arithmetic_place) = (
                ::core::primitive::u32::wrapping_add(
                  {
                    let Ok(migrated_value) =
                      console_core_number_conversion::wrapped::<_, u32>(range.n_left);
                    migrated_value
                  },
                  1,
                ),
                &mut gid,
              );
              *explicit_arithmetic_place = ::core::primitive::u32::wrapping_add(
                *explicit_arithmetic_place,
                explicit_arithmetic_amount,
              )
            }
          }
        }

        None
      }),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn predefined_standard() -> ::core::result::Result<(), crate::test_support::Failure> {
    let encoding = Encoding::Predefined(PredefinedEncoding::Standard);
    let charset = iso_adobe_charset()?;

    for code in 0..=255 {
      let Ok(gid) = encoding.map(&charset, code);
      let fixture_value = crate::test_support::fixture_value(gid, "fixture value")?;
      assert_eq!(fixture_value, {
        crate::test_support::fixture_value(
          charset.glyph_id({
            crate::test_support::fixture_value(
              {
                let Ok(parsed) = PredefinedEncoding::Standard.sid(code);
                parsed
              },
              "fixture value",
            )?
          }),
          "fixture value",
        )?
      });
    }

    Ok(())
  }

  #[test]
  fn predefined_expert() -> ::core::result::Result<(), crate::test_support::Failure> {
    let encoding = Encoding::Predefined(PredefinedEncoding::Expert);
    let charset = iso_expert_charset()?;

    for code in 0..=255 {
      let Ok(gid) = encoding.map(&charset, code);
      let fixture_value = crate::test_support::fixture_value(gid, "fixture value")?;
      assert_eq!(fixture_value, {
        crate::test_support::fixture_value(
          charset.glyph_id({
            crate::test_support::fixture_value(
              {
                let Ok(parsed) = PredefinedEncoding::Expert.sid(code);
                parsed
              },
              "fixture value",
            )?
          }),
          "fixture value",
        )?
      });
    }

    Ok(())
  }

  #[test]
  fn custom_format_0() -> ::core::result::Result<(), crate::test_support::Failure> {
    let codes = [3, 8, 9, 10, 11];
    let encoding = Encoding::Custom(CustomEncoding::Format0(&codes, &[]));
    let charset = iso_adobe_charset()?;

    for (i, code) in codes.into_iter().enumerate() {
      let Ok(parsed_map) = encoding.map(&charset, code);
      let fixture_value = crate::test_support::fixture_value(parsed_map, "fixture value")?;
      assert_eq!(fixture_value, {
        let Ok(value) = GlyphId::new(::core::primitive::u32::wrapping_add(
          {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
            migrated_value
          },
          1,
        ));
        value
      });
    }

    Ok(())
  }

  #[test]
  fn custom_format_1() -> Result<(), ReadError> {
    let ranges = [(51, 4), (250, 5)].map(|(first, n_left)| Range1 { first, n_left });
    let encoding = Encoding::Custom(CustomEncoding::Format1(&ranges, &[]));
    let charset = iso_adobe_charset()?;

    for code in 0..=255 {
      let Ok(gid) = encoding.map(&charset, code);
      let expected = match code {
        51..=55 => Some(::core::primitive::u32::wrapping_sub(
          {
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(code);
            migrated_value
          },
          50,
        )),
        250..=255 => Some(::core::primitive::u32::wrapping_add(
          ::core::primitive::u32::wrapping_sub(
            {
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(code);
              migrated_value
            },
            250,
          ),
          6,
        )),
        _ => None,
      };
      assert_eq!(
        gid,
        expected.map(|argument| {
          let Ok(value_7) = GlyphId::new(argument);

          value_7
        })
      );
    }

    Ok(())
  }

  #[test]
  fn supplemental() -> ::core::result::Result<(), crate::test_support::Failure> {
    let supplement = [(40, 91), (122, 9)].map(|(code, glyph)| Supplement {
      code,
      glyph:
        <::console_core_font_types::BigEndian<::core::primitive::u16> as ::core::convert::From<
          ::core::primitive::u16,
        >>::from(glyph),
    });
    let encoding = Encoding::Custom(CustomEncoding::Format0(&[], &supplement));
    let charset = iso_adobe_charset()?;
    assert_eq!(
      ({
        let fixture_value = crate::test_support::fixture_value(
          {
            let Ok(parsed) = encoding.map(&charset, 40);
            parsed
          },
          "fixture value",
        )?;
        let Ok(value) = fixture_value.to_u32();
        value
      }),
      91
    );
    assert_eq!(
      ({
        let fixture_value = crate::test_support::fixture_value(
          {
            let Ok(parsed) = encoding.map(&charset, 122);
            parsed
          },
          "fixture value",
        )?;
        let Ok(value) = fixture_value.to_u32();
        value
      }),
      9
    );
    let fixture_value = crate::test_support::fixture_value(
      match charset.string_id(<::console_core_font_types::GlyphId as ::core::convert::From<
        ::core::primitive::u32,
      >>::from(91u32))
      {
        ::core::result::Result::Ok(read_value) => read_value,
        ::core::result::Result::Err(read_error) => {
          return ::core::result::Result::Err(crate::test_support::Failure::from(read_error));
        }
      }
      .resolve_standard(),
      "fixture value",
    )?;
    assert_eq!(fixture_value, b"z");
    assert_eq!(
      {
        crate::test_support::fixture_value(
          match charset.string_id(
            <::console_core_font_types::GlyphId as ::core::convert::From<
              ::core::primitive::u32,
            >>::from(9u32),
          ) {
            ::core::result::Result::Ok(read_value) => read_value,
            ::core::result::Result::Err(read_error) => {
              return ::core::result::Result::Err(crate::test_support::Failure::from(read_error));
            }
          }
          .resolve_standard(),
          "fixture value",
        )?
      },
      b"parenleft"
    );
    ::core::result::Result::Ok(())
  }

  fn iso_adobe_charset() -> Result<Charset<'static>, ReadError> {
    Charset::new(Default::default(), 0, 256)
  }

  fn iso_expert_charset() -> Result<Charset<'static>, ReadError> {
    Charset::new(Default::default(), 1, 256)
  }
}
