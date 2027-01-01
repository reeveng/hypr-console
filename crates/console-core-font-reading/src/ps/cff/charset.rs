//! CFF charset support.

use crate::ps::string::Sid;
use crate::{FontData, FontRead, GlyphId, ReadError};

use console_core_arithmetic::WithinLimitsAdd;
use console_core_schema::{Effect, Identity, Schema};

pub use super::v1::CustomCharset;

pub type Format0<'a> = super::v1::CharsetFormat0<'a>;
pub type Format1<'a> = super::v1::CharsetFormat1<'a>;
pub type Format2<'a> = super::v1::CharsetFormat2<'a>;
pub type Range1 = super::v1::CharsetRange1;
pub type Range2 = super::v1::CharsetRange2;

#[derive(Clone)]
pub struct Charset<'a> {
  kind: CharsetKind<'a>,
  num_glyphs: u32,
}

impl<'a> Charset<'a> {
  pub fn new(
    cff_data: FontData<'a>,
    charset_offset: u64,
    num_glyphs: u32,
  ) -> Result<Self, ReadError> {
    let kind = match charset_offset {
      0 => CharsetKind::IsoAdobe,
      1 => CharsetKind::Expert,
      2 => CharsetKind::ExpertSubset,
      _ => custom_charset_kind(cff_data, charset_offset)?,
    };
    Ok(Self { kind, num_glyphs })
  }

  pub fn kind(&self) -> Result<&CharsetKind<'a>, console_core_never::Never> {
    Ok(&self.kind)
  }

  pub fn num_glyphs(&self) -> Result<u32, console_core_never::Never> {
    Ok(self.num_glyphs)
  }

  pub fn string_id(&self, glyph_id: GlyphId) -> Result<Sid, ReadError> {
    let Ok(gid) = glyph_id.to_u32();

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(gid),
      &::core::convert::identity(self.num_glyphs),
    ) {
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {
        return Err(ReadError::OutOfBounds);
      }
      ::core::cmp::Ordering::Less => {}
    }

    charset_string_id(&self.kind, gid, glyph_id)
  }

  pub fn glyph_id(&self, string_id: Sid) -> Result<GlyphId, ReadError> {
    let Ok(value_13) = string_id.to_u16();

    let sid = value_13;

    charset_glyph_id(&self.kind, sid, string_id)
  }

  pub fn iter(&self) -> Result<Iter<'a>, console_core_never::Never> {
    Ok(match &self.kind {
      CharsetKind::IsoAdobe
      | CharsetKind::Expert
      | CharsetKind::ExpertSubset
      | CharsetKind::Custom(CustomCharset::Format0(_)) => Iter(IterKind::Simple(self.clone(), 0)),
      CharsetKind::Custom(CustomCharset::Format1(custom)) => {
        let Ok(ranges) = custom.ranges();

        let Ok(range_iter) = RangeIter::new(ranges, self.num_glyphs);

        Iter(IterKind::Custom1(range_iter))
      }
      CharsetKind::Custom(CustomCharset::Format2(custom)) => {
        let Ok(ranges) = custom.ranges();

        let Ok(range_iter) = RangeIter::new(ranges, self.num_glyphs);

        Iter(IterKind::Custom2(range_iter))
      }
    })
  }
}

#[derive(Clone)]
pub enum CharsetKind<'a> {
  IsoAdobe,
  Expert,
  ExpertSubset,
  Custom(CustomCharset<'a>),
}

impl Format0<'_> {
  fn string_id(&self, glyph_id: GlyphId) -> Result<Sid, ReadError> {
    let Ok(value_3) = glyph_id.to_u32();

    let gid = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(value_3);
      migrated_value
    };

    match gid {
      0 => Ok({
        let Ok(parsed) = Sid::new(0);
        parsed
      }),
      _ => {
        let Ok(value_25) =
          console_core_number_conversion::index(::core::primitive::u64::wrapping_sub(gid, 1));

        let Ok(glyph) = self.glyph();

        glyph
          .get(value_25)
          .map(|id| {
            let Ok(value_4) = id.get();

            let Ok(parsed_new) = Sid::new(value_4);
            parsed_new
          })
          .ok_or(ReadError::OutOfBounds)
      }
    }
  }

  fn glyph_id(&self, string_id: Sid) -> Result<GlyphId, ReadError> {
    let Ok(value_20) = string_id.to_u16();

    match value_20 {
      0 => {
        return Ok(GlyphId::NOTDEF);
      }
      _ => {}
    }

    let Ok(glyph) = self.glyph();

    let Ok(position) = Identity::<u16>::SCHEMA
      .position_by_key(glyph, &value_20, |n| {
        let Ok(id) = n.get();
        id
      })
      .run(&mut ());
    position
      .map(|n| {
        GlyphId::from(
          ({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(n);
            migrated_value
          })
          .within_limits_add(1),
        )
      })
      .ok_or(ReadError::OutOfBounds)
  }
}

impl Format1<'_> {
  fn string_id(&self, glyph_id: GlyphId) -> Result<Sid, ReadError> {
    let Ok(ranges) = self.ranges();

    string_id_from_ranges(ranges, glyph_id)
  }

  fn glyph_id(&self, string_id: Sid) -> Result<GlyphId, ReadError> {
    let Ok(ranges) = self.ranges();

    glyph_id_from_ranges(ranges, string_id)
  }
}

impl Format2<'_> {
  fn string_id(&self, glyph_id: GlyphId) -> Result<Sid, ReadError> {
    let Ok(ranges) = self.ranges();

    string_id_from_ranges(ranges, glyph_id)
  }

  fn glyph_id(&self, string_id: Sid) -> Result<GlyphId, ReadError> {
    let Ok(ranges) = self.ranges();

    glyph_id_from_ranges(ranges, string_id)
  }
}

fn string_id_from_ranges<T: CharsetRange>(
  ranges: &[T],
  glyph_id: GlyphId,
) -> Result<Sid, ReadError> {
  let Ok(mut gid) = glyph_id.to_u32();

  match gid {
    0 => {
      return Ok({
        let Ok(parsed) = Sid::new(0);
        parsed
      });
    }
    _ => {}
  }

  gid = ::core::primitive::u32::wrapping_sub(gid, 1);
  string_id_from_ranges_with_gid(ranges, gid)
}

fn string_id_from_ranges_with_gid<T: CharsetRange>(
  ranges: &[T],
  gid: u32,
) -> Result<Sid, ReadError> {
  let mut end = 0u32;

  for range in ranges {
    let next = end
      .checked_add(::core::primitive::u32::wrapping_add(range.n_left(), 1))
      .ok_or(ReadError::OutOfBounds)?;

    match gid.cmp(&next) {
      ::core::cmp::Ordering::Less => {
        let offset = gid.checked_sub(end).ok_or(ReadError::OutOfBounds)?;

        return sid_from_range_offset(offset, range);
      }
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => end = next,
    }
  }

  Err(ReadError::OutOfBounds)
}

fn sid_from_range_offset<T: CharsetRange>(offset: u32, range: &T) -> Result<Sid, ReadError> {
  offset
    .checked_add(range.first())
    .and_then(|sid| match sid.try_into() {
      ::core::result::Result::Ok(value__) => ::core::option::Option::Some(value__),
      ::core::result::Result::Err(_outside_integer_range) => ::core::option::Option::None,
    })
    .ok_or(ReadError::OutOfBounds)
    .map(|arg0| {
      let Ok(parsed) = Sid::new(arg0);
      parsed
    })
}

fn glyph_id_from_ranges<T: CharsetRange>(
  ranges: &[T],
  string_id: Sid,
) -> Result<GlyphId, ReadError> {
  let Ok(value_22) = string_id.to_u16();

  let sid = {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(value_22);
    migrated_value
  };

  match sid {
    0 => {
      return Ok(GlyphId::NOTDEF);
    }
    _ => {}
  }

  let mut gid = 1u32;

  for range in ranges {
    let first = range.first();
    let n_left = range.n_left();

    let last = first.wrapping_add(n_left);
    let position = (first..=last)
      .contains(&sid)
      .then(|| sid.wrapping_sub(first));

    match position {
      Some(offset) => {
        let Ok(glyph) = GlyphId::new(gid.wrapping_add(offset));
        return Ok(glyph);
      }
      None => {}
    }

    {
      let (explicit_arithmetic_amount, explicit_arithmetic_place) =
        (::core::primitive::u32::wrapping_add(n_left, 1), &mut gid);
      *explicit_arithmetic_place = ::core::primitive::u32::wrapping_add(
        *explicit_arithmetic_place,
        explicit_arithmetic_amount,
      )
    };
  }

  Err(ReadError::OutOfBounds)
}

trait CharsetRange {
  fn first(&self) -> u32;

  fn n_left(&self) -> u32;
}

impl CharsetRange for Range1 {
  fn first(&self) -> u32 {
    let Ok(value_6) = self.first.get();

    {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(value_6);
      migrated_value
    }
  }

  fn n_left(&self) -> u32 {
    {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(self.n_left);
      migrated_value
    }
  }
}

impl CharsetRange for Range2 {
  fn first(&self) -> u32 {
    let Ok(value_7) = self.first.get();

    {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(value_7);
      migrated_value
    }
  }

  fn n_left(&self) -> u32 {
    let Ok(value_8) = self.n_left.get();

    {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(value_8);
      migrated_value
    }
  }
}

#[derive(Clone)]
pub struct Iter<'a>(IterKind<'a>);

impl Iterator for Iter<'_> {
  type Item = (GlyphId, Sid);

  fn next(&mut self) -> Option<Self::Item> {
    match &mut self.0 {
      IterKind::Simple(charset, cur) => {
        let Ok(gid) = GlyphId::new(*cur);
        let sid = match charset.string_id(gid) {
          Ok(sid) => sid,
          Err(_unreadable_font_data) => return None,
        };
        let next = cur.checked_add(1)?;
        *cur = next;

        Some((gid, sid))
      }
      IterKind::Custom1(custom) => {
        let Ok(next) = custom.next();

        next
      }
      IterKind::Custom2(custom) => {
        let Ok(next) = custom.next();

        next
      }
    }
  }
}

#[derive(Clone)]
enum IterKind<'a> {
  Simple(Charset<'a>, u32),
  Custom1(RangeIter<'a, Range1>),
  Custom2(RangeIter<'a, Range2>),
}

#[derive(Clone)]
struct RangeIter<'a, T> {
  ranges: core::slice::Iter<'a, T>,
  num_glyphs: u32,
  gid: u32,
  first: u32,
  end: u32,
  prev_end: u32,
}

impl<'a, T> RangeIter<'a, T>
where
  T: CharsetRange,
{
  #[must_use]
  fn new(
    ranges: &'a [T],
    num_glyphs: u32,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let mut ranges_2 = ranges.iter();
    let Ok(range) = next_range(&mut ranges_2);
    let (first, end) = match range {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => (0, 0),
    };

    Ok(Self {
      ranges: ranges_2,
      num_glyphs,
      gid: 0,
      first,
      end,
      prev_end: 0,
    })
  }

  fn next(&mut self) -> core::result::Result<Option<(GlyphId, Sid)>, console_core_never::Never> {
    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(self.gid),
      &::core::convert::identity(self.num_glyphs),
    ) {
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {
        return Ok(None);
      }
      ::core::cmp::Ordering::Less => {}
    }

    match self.gid {
      0 => {
        {
          let (explicit_arithmetic_amount, explicit_arithmetic_place) = (1, &mut self.gid);
          *explicit_arithmetic_place = ::core::primitive::u32::wrapping_add(
            *explicit_arithmetic_place,
            explicit_arithmetic_amount,
          )
        };

        let Ok(value_11) = GlyphId::new(0);

        return Ok(Some((value_11, {
          let Ok(parsed) = Sid::new(0);
          parsed
        })));
      }
      _ => {}
    }

    let gid = ::core::primitive::u32::wrapping_sub(self.gid, 1);
    let checked_value_2 = match self.gid.checked_add(1) {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    self.gid = checked_value_2;

    match gid.cmp(&self.end) {
      core::cmp::Ordering::Less => {}
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        for range in self.ranges.by_ref() {
          self.prev_end = self.end;
          self.first = range.first();
          let length = range.n_left().wrapping_add(1);
          self.end = match self.prev_end.checked_add(length) {
            Some(end) => end,
            None => return Ok(None),
          };

          match gid.cmp(&self.end) {
            core::cmp::Ordering::Less => break,
            core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
          }
        }
      }
    }

    match gid.cmp(&self.end) {
      core::cmp::Ordering::Less => {}
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => return Ok(None),
    }

    let checked_value = match self.first.checked_add({
      match gid.checked_sub(self.prev_end) {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }
    }) {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let sid = match checked_value.try_into() {
      ::core::result::Result::Ok(value__) => value__,
      ::core::result::Result::Err(_outside_integer_range) => return Ok(None),
    };
    let Ok(value_12) = GlyphId::new(::core::primitive::u32::wrapping_add(gid, 1));

    Ok(Some((value_12, {
      let Ok(parsed) = Sid::new(sid);
      parsed
    })))
  }
}

fn custom_charset_kind(
  cff_data: FontData<'_>,
  charset_offset: u64,
) -> Result<CharsetKind<'_>, ReadError> {
  let Ok(value_1) = cff_data.split_off(charset_offset);
  let data = value_1.ok_or(ReadError::OutOfBounds)?;
  let read = CustomCharset::read(data)?;

  Ok(CharsetKind::Custom(read))
}

fn charset_string_id(
  kind: &CharsetKind<'_>,
  gid: u32,
  glyph_id: GlyphId,
) -> Result<Sid, ReadError> {
  match kind {
    CharsetKind::IsoAdobe => iso_adobe_string_id(gid),
    CharsetKind::Expert => predefined_string_id(EXPERT_CHARSET, gid),
    CharsetKind::ExpertSubset => predefined_string_id(EXPERT_SUBSET_CHARSET, gid),
    CharsetKind::Custom(custom) => custom_string_id(custom, glyph_id),
  }
}

fn iso_adobe_string_id(gid: u32) -> Result<Sid, ReadError> {
  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(gid),
    &::core::convert::identity(228),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => Ok({
      let Ok(parsed) = Sid::new({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(gid);
        migrated_value
      });
      parsed
    }),
    ::core::cmp::Ordering::Greater => Err(ReadError::OutOfBounds),
  }
}

fn predefined_string_id(table: &[u16], gid: u32) -> Result<Sid, ReadError> {
  let Ok(value_14) = console_core_number_conversion::index({
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(gid);
    migrated_value
  });

  table
    .get(value_14)
    .copied()
    .ok_or(ReadError::OutOfBounds)
    .map(|arg0| {
      let Ok(parsed) = Sid::new(arg0);
      parsed
    })
}

fn custom_string_id(custom: &CustomCharset<'_>, glyph_id: GlyphId) -> Result<Sid, ReadError> {
  match custom {
    CustomCharset::Format0(fmt) => fmt.string_id(glyph_id),
    CustomCharset::Format1(fmt) => fmt.string_id(glyph_id),
    CustomCharset::Format2(fmt) => fmt.string_id(glyph_id),
  }
}

fn charset_glyph_id(
  kind: &CharsetKind<'_>,
  sid: u16,
  string_id: Sid,
) -> Result<GlyphId, ReadError> {
  match kind {
    CharsetKind::IsoAdobe => iso_adobe_glyph_id(sid),
    CharsetKind::Expert => predefined_glyph_id(EXPERT_CHARSET, sid),
    CharsetKind::ExpertSubset => predefined_glyph_id(EXPERT_SUBSET_CHARSET, sid),
    CharsetKind::Custom(custom) => custom_glyph_id(custom, string_id),
  }
}

fn iso_adobe_glyph_id(sid: u16) -> Result<GlyphId, ReadError> {
  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(sid),
    &::core::convert::identity(228),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => Ok(GlyphId::from(sid)),
    ::core::cmp::Ordering::Greater => Err(ReadError::OutOfBounds),
  }
}

fn predefined_glyph_id(table: &[u16], sid: u16) -> Result<GlyphId, ReadError> {
  let Ok(position) = Identity::<u16>::SCHEMA
    .position_by_key(table, &sid, |id| id)
    .run(&mut ());
  position
    .map(|pos| {
      let Ok(value_17) = GlyphId::new({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(pos);
        migrated_value
      });

      value_17
    })
    .ok_or(ReadError::OutOfBounds)
}

fn custom_glyph_id(custom: &CustomCharset<'_>, string_id: Sid) -> Result<GlyphId, ReadError> {
  match custom {
    CustomCharset::Format0(fmt) => fmt.glyph_id(string_id),
    CustomCharset::Format1(fmt) => fmt.glyph_id(string_id),
    CustomCharset::Format2(fmt) => fmt.glyph_id(string_id),
  }
}

fn next_range<T: CharsetRange>(
  ranges: &mut core::slice::Iter<T>,
) -> core::result::Result<Option<(u32, u32)>, console_core_never::Never> {
  Ok(ranges.next().map(|range| {
    (
      range.first(),
      ::core::primitive::u32::wrapping_add(range.n_left(), 1),
    )
  }))
}

#[rustfmt::skip]
const EXPERT_CHARSET: &[u16] = &[
      0,    1,  229,  230,  231,  232,  233,  234,  235,  236,  237,  238,   13,   14,   15,   99,
    239,  240,  241,  242,  243,  244,  245,  246,  247,  248,   27,   28,  249,  250,  251,  252,
    253,  254,  255,  256,  257,  258,  259,  260,  261,  262,  263,  264,  265,  266,  109,  110,
    267,  268,  269,  270,  271,  272,  273,  274,  275,  276,  277,  278,  279,  280,  281,  282,
    283,  284,  285,  286,  287,  288,  289,  290,  291,  292,  293,  294,  295,  296,  297,  298,
    299,  300,  301,  302,  303,  304,  305,  306,  307,  308,  309,  310,  311,  312,  313,  314,
    315,  316,  317,  318,  158,  155,  163,  319,  320,  321,  322,  323,  324,  325,  326,  150,
    164,  169,  327,  328,  329,  330,  331,  332,  333,  334,  335,  336,  337,  338,  339,  340,
    341,  342,  343,  344,  345,  346,  347,  348,  349,  350,  351,  352,  353,  354,  355,  356,
    357,  358,  359,  360,  361,  362,  363,  364,  365,  366,  367,  368,  369,  370,  371,  372,
    373,  374,  375,  376,  377,  378,
];

#[rustfmt::skip]
const EXPERT_SUBSET_CHARSET: &[u16] = &[
      0,    1,  231,  232,  235,  236,  237,  238,   13,   14,   15,   99,  239,  240,  241,  242,
    243,  244,  245,  246,  247,  248,   27,   28,  249,  250,  251,  253,  254,  255,  256,  257,
    258,  259,  260,  261,  262,  263,  264,  265,  266,  109,  110,  267,  268,  269,  270,  272,
    300,  301,  302,  305,  314,  315,  158,  155,  163,  320,  321,  322,  323,  324,  325,  326,
    150,  164,  169,  327,  328,  329,  330,  331,  332,  333,  334,  335,  336,  337,  338,  339,
    340,  341,  342,  343,  344,  345,  346
];

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn iso_adobe_charset() -> Result<(), crate::test_support::Failure> {
    let charset_offset = 0;
    let num_glyphs = 64;

    let expected = |gid: GlyphId| {
      Some({
        let Ok(value) = gid.to_u32();
        value
      })
    };
    test_simple_mapping(charset_offset, num_glyphs, expected)
  }

  #[test]
  fn expert_charset() -> Result<(), crate::test_support::Failure> {
    let charset_offset = 1;
    let num_glyphs = 64;

    let expected = |gid: GlyphId| {
      EXPERT_CHARSET
        .get({
          let Ok(explicit_index) = console_core_number_conversion::index({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
              let Ok(explicit_value) = gid.to_u32();
              explicit_value
            });
            migrated_value
          });
          explicit_index
        })
        .map(|id| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(*id);
          migrated_value
        })
    };
    test_simple_mapping(charset_offset, num_glyphs, expected)
  }

  #[test]
  fn expert_subset_charset() -> Result<(), crate::test_support::Failure> {
    let charset_offset = 2;
    let num_glyphs = 64;

    let expected = |gid: GlyphId| {
      EXPERT_SUBSET_CHARSET
        .get({
          let Ok(explicit_index) = console_core_number_conversion::index({
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
              let Ok(explicit_value) = gid.to_u32();
              explicit_value
            });
            migrated_value
          });
          explicit_index
        })
        .map(|id| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(*id);
          migrated_value
        })
    };
    test_simple_mapping(charset_offset, num_glyphs, expected)
  }

  fn test_simple_mapping(
    charset_offset: u64,
    num_glyphs: u32,
    expected: impl Fn(GlyphId) -> Option<u32>,
  ) -> Result<(), crate::test_support::Failure> {
    let Ok(data) = FontData::new(&[]);
    let charset = Charset::new(data, charset_offset, num_glyphs)?;

    for id in 0..num_glyphs {
      let Ok(glyph) = GlyphId::new(id);
      let raw_sid =
        crate::test_support::fixture_value(expected(glyph), "expected CFF string ID")?;
      let round_trip = test_round_trip(&charset, glyph, raw_sid)?;
      assert_eq!(round_trip, glyph);
    }

    for id in num_glyphs..u32::from(u16::MAX) {
      let Ok(glyph) = GlyphId::new(id);
      assert!(matches!(charset.string_id(glyph), Err(_missing_glyph)));
    }

    Ok(())
  }

  fn test_round_trip(
    charset: &Charset<'_>,
    glyph: GlyphId,
    raw_sid: u32,
  ) -> Result<GlyphId, crate::test_support::Failure> {
    let sid = charset.string_id(glyph)?;
    let Ok(actual) = sid.to_u16();
    assert_eq!(u32::from(actual), raw_sid);
    let expected_sid = u16::try_from(raw_sid)?;
    let round_trip = charset.glyph_id({
      let Ok(parsed) = Sid::new(expected_sid);
      parsed
    })?;
    Ok(round_trip)
  }

  #[test]
  fn custom_mapping_format0() -> Result<(), crate::test_support::Failure> {
    let mut buf = console_core_font_fixtures::bebuffer::BeBuffer::default();
    let glyph_count = 6;
    buf.extend([0u8; 4]);
    buf.extend([0u8]);
    buf.extend([2u16, 4, 6, 8, 10]);
    let Ok(data) = FontData::new(&buf);
    let charset = Charset::new(data, 4, glyph_count)?;

    for number in 0..glyph_count {
      let Ok(glyph) = GlyphId::new(number);
      let sid = charset.string_id(glyph)?;
      let Ok(id) = sid.to_u16();
      assert_eq!(u32::from(id), number.wrapping_mul(2));
    }

    let Ok(parsed_iter) = charset.iter();

    for (glyph, sid) in parsed_iter {
      let Ok(number) = glyph.to_u32();
      let Ok(id) = sid.to_u16();
      assert_eq!(u32::from(id), number.wrapping_mul(2));
    }

    let Ok(parsed_iter_2) = charset.iter();
    let Ok(iterated) = console_core_number_conversion::fitted::<_, u32>(parsed_iter_2.count());
    assert_eq!(iterated, glyph_count);

    for number in glyph_count..u32::from(u16::MAX) {
      let Ok(glyph) = GlyphId::new(number);
      assert!(matches!(charset.string_id(glyph), Err(_missing_glyph)));
    }

    Ok(())
  }

  #[test]
  fn custom_mapping_format1() -> Result<(), crate::test_support::Failure> {
    let mut buf = console_core_font_fixtures::bebuffer::BeBuffer::default();
    let num_glyphs = 7;

    buf.extend([0u8; 4]);

    buf.extend([1u8]);

    {
      buf.extend([8u16]);
      buf.extend([2u8]);
    };

    {
      buf.extend([1200u16]);
      buf.extend([0u8]);
    };

    {
      buf.extend([20u16]);
      buf.extend([1u8]);
    };

    let expected_sids = [0, 8, 9, 10, 1200, 20, 21];
    test_range_mapping(&buf, num_glyphs, &expected_sids)
  }

  #[test]
  fn custom_mapping_format2() -> Result<(), crate::test_support::Failure> {
    let mut buf = console_core_font_fixtures::bebuffer::BeBuffer::default();

    buf.extend([0u8; 4]);

    buf.extend([2u8]);

    {
      buf.extend([8u16]);
      buf.extend([2u16]);
    };

    {
      buf.extend([1200u16]);
      buf.extend([0u16]);
    };

    {
      buf.extend([20u16]);
      buf.extend([800u16]);
    };

    let mut expected_sids = vec![0, 8, 9, 10, 1200];

    for i in 0..=800 {
      expected_sids.push(::core::primitive::u32::wrapping_add(i, 20));
    }

    let num_glyphs = {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u32>(expected_sids.len());
      migrated_value
    };
    test_range_mapping(&buf, num_glyphs, &expected_sids)
  }

  fn test_range_mapping(
    data: &[u8],
    num_glyphs: u32,
    expected_sids: &[u32],
  ) -> Result<(), crate::test_support::Failure> {
    let Ok(table_data) = FontData::new(data);
    let charset = Charset::new(table_data, 4, num_glyphs)?;
    let expected_pairs = test_expected_pairs(expected_sids, &charset)?;

    assert!(
      {
        let Ok(parsed) = charset.iter();
        parsed
      }
      .eq(expected_pairs.iter().copied())
    );
    let expected_count = ::console_core_number_conversion::checked_index(num_glyphs)?;
    assert_eq!(
      {
        let Ok(parsed) = charset.iter();
        parsed
      }
      .count(),
      expected_count
    );

    for id in num_glyphs..u32::from(u16::MAX) {
      let Ok(glyph) = GlyphId::new(id);
      assert!(matches!(charset.string_id(glyph), Err(_missing_glyph)));
    }

    for (glyph, sid) in expected_pairs {
      assert_eq!(charset.glyph_id(sid), Ok(glyph));
    }

    Ok(())
  }

  fn test_expected_pairs(
    expected_sids: &[u32],
    charset: &Charset<'_>,
  ) -> Result<Vec<(GlyphId, Sid)>, crate::test_support::Failure> {
    let mut expected_pairs = Vec::with_capacity(expected_sids.len());

    for (index, &expected_sid) in expected_sids.iter().enumerate() {
      let id = u32::try_from(index)?;
      let Ok(glyph) = GlyphId::new(id);
      let actual = charset.string_id(glyph)?;
      let Ok(raw_sid) = actual.to_u16();
      assert_eq!(u32::from(raw_sid), expected_sid);
      let encoded_sid = u16::try_from(expected_sid)?;
      expected_pairs.push((glyph, {
        let Ok(parsed) = Sid::new(encoded_sid);
        parsed
      }));
    }

    Ok(expected_pairs)
  }
}
