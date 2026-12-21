//! Support for accessing glyph names.

use console_core_font_reading::{
  FontRef, TableProvider,
  ps::{
    cff::charset::{self, Charset},
    string::Sid,
  },
  tables::{cff::Cff, post::Post},
  types::GlyphId,
};
use console_core_never::Never;
use core::ops::Range;

#[doc = " \"Names must be no longer than 63 characters; some older implementations"]
#[doc = " can assume a length limit of 31 characters.\""]
#[doc = " See <https://learn.microsoft.com/en-us/typography/opentype/spec/post#version-20>"]
const MAX_GLYPH_NAME_LEN: u8 = 63;

#[doc = " Mapping from glyph identifiers to names."]
#[doc = ""]
#[doc = " This sources glyph names from the `post` and `CFF` tables in that order."]
#[doc = " If glyph names are not available in either, then they are synthesized"]
#[doc = " as `gidDDD` where `DDD` is the glyph identifier in decimal. Use the"]
#[doc = " [`source`](Self::source) to determine which source was chosen."]
#[derive(Clone)]
pub struct GlyphNames<'a> {
  inner: Inner<'a>,
}

#[derive(Clone)]
enum Inner<'a> {
  Post(Post<'a>, u32),
  Cff(Cff<'a>, Charset<'a>),
  Synthesized(u32),
}

impl<'a> GlyphNames<'a> {
  #[doc = " Creates a new object for accessing glyph names from the given font."]
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> core::result::Result<Self, Never> {
    let num_glyphs = match font.maxp().map(|maxp| {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
        let Ok(value) = maxp.num_glyphs();
        value
      });
      migrated_value
    }) {
      Ok(value) => value,
      Err(_missing_maxp_table) => Default::default(),
    };

    let names = match font.post() {
      Ok(post) => Some(post).filter(|table| table.num_names() != 0),
      Err(_missing_post_table) => None,
    };

    match names {
      Some(post) => {
        return Ok(Self {
          inner: Inner::Post(post, num_glyphs),
        });
      }
      None => {}
    }

    match match font.cff() {
      Ok(value) => Some(value),
      Err(_missing_cff_table) => None,
    }
    .and_then(|cff| {
      let charset = match cff.charset(0) {
        Ok(value) => value,
        Err(_missing_charset) => None,
      }?;
      Some((cff, charset))
    }) {
      Some((cff, charset)) => {
        return Ok(Self {
          inner: Inner::Cff(cff, charset),
        });
      }
      None => {}
    }

    Ok(Self {
      inner: Inner::Synthesized(num_glyphs),
    })
  }

  #[doc = " Returns the chosen source for glyph names."]
  #[must_use]
  pub fn source(&self) -> core::result::Result<GlyphNameSource, Never> {
    Ok(match &self.inner {
      Inner::Post(..) => GlyphNameSource::Post,
      Inner::Cff(..) => GlyphNameSource::Cff,
      Inner::Synthesized(..) => GlyphNameSource::Synthesized,
    })
  }

  #[doc = " Returns the number of glyphs in the font."]
  #[must_use]
  pub fn num_glyphs(&self) -> core::result::Result<u32, Never> {
    Ok(match &self.inner {
      Inner::Post(_, n) | Inner::Synthesized(n) => *n,
      Inner::Cff(_, charset) => charset.num_glyphs(),
    })
  }

  #[doc = " Returns the name for the given glyph identifier."]
  #[must_use]
  pub fn get(&self, glyph_id: GlyphId) -> core::result::Result<Option<GlyphName>, Never> {
    match crate::explicit_answers::Minimum::from(
      ({
        let Ok(value) = glyph_id.to_u32();
        value
      }) >= ({
        let Ok(explicit_value) = self.num_glyphs();
        explicit_value
      }),
    ) {
      crate::explicit_answers::Minimum::Reached => return Ok(None),
      crate::explicit_answers::Minimum::NotReached => {}
    }

    let name = match &self.inner {
      Inner::Post(post, _) => {
        let Ok(explicit_value) = GlyphName::from_post(post, glyph_id);
        explicit_value
      }
      Inner::Cff(cff, charset) => match charset.string_id(glyph_id) {
        ::core::result::Result::Ok(value_) => Some(value_),
        ::core::result::Result::Err(_unreadable_font_data) => None,
      }
      .and_then(|sid| {
        let Ok(explicit_value) = GlyphName::from_cff_sid(cff, sid);
        explicit_value
      }),
      Inner::Synthesized(_) => None,
    };

    match crate::explicit_answers::Flag::from(name.as_ref().is_none_or(|s| s.is_empty())) {
      crate::explicit_answers::Flag::Set => {
        return Ok(Some({
          let Ok(explicit_value) = GlyphName::synthesize(glyph_id);
          explicit_value
        }));
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    Ok(Some(match name {
      Some(found_value) => found_value,
      None => {
        let Ok(explicit_value) = GlyphName::synthesize(glyph_id);
        explicit_value
      }
    }))
  }

  #[doc = " Returns an iterator yielding the identifier and name for all glyphs in"]
  #[doc = " the font."]
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn iter(
    &self,
  ) -> core::result::Result<impl Iterator<Item = (GlyphId, GlyphName)> + 'a + Clone, Never> {
    Ok(match &self.inner {
      Inner::Post(post, n) => Iter::Post(0..*n, post.clone()),
      Inner::Cff(cff, charset) => Iter::Cff(cff.clone(), charset.iter()),
      Inner::Synthesized(n) => Iter::Synthesized(0..*n),
    })
  }
}

#[doc = " Specifies the chosen source for glyph names."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum GlyphNameSource {
  #[doc = " Glyph names are sourced from the `post` table."]
  Post,
  #[doc = " Glyph names are sourced from the `CFF` table."]
  Cff,
  #[doc = " Glyph names are synthesized in the format `gidDDD` where `DDD` is"]
  #[doc = " the glyph identifier in decimal."]
  Synthesized,
}

#[doc = " The name of a glyph."]
#[derive(Clone)]
pub struct GlyphName {
  name: [u8; match console_core_number_conversion::const_u8_index(MAX_GLYPH_NAME_LEN) {
    Ok(size) => size,
  }],
  len: u8,
  is_synthesized: bool,
}

impl GlyphName {
  #[doc = " Returns the underlying name as a string."]
  #[must_use]
  pub fn as_str(&self) -> core::result::Result<&str, Never> {
    let migrated_value = match console_core_number_conversion::wrapped::<_, u64>(self.len) {
      Ok(v) => v,
      Err(_out_of_range) => 0,
    };
    let Ok(indices_to) = console_core_number_conversion::indices_to(..migrated_value);
    let bytes = match self.name.get(indices_to) {
      Some(item) => item,
      None => return Ok(""),
    };

    Ok(match core::str::from_utf8(bytes) {
      Ok(s) => s,
      Err(_invalid_utf8) => "",
    })
  }

  #[doc = " Returns true if the glyph name was synthesized, i.e. not found in any"]
  #[doc = " source."]
  #[must_use]
  pub fn is_synthesized(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Synthesis, Never> {
    Ok(crate::explicit_answers::Synthesis::from(
      self.is_synthesized,
    ))
  }

  #[must_use]
  fn from_bytes(bytes: &[u8]) -> core::result::Result<Self, Never> {
    let mut name = Self::default();
    let Ok(()) = name.append(bytes);

    Ok(name)
  }

  #[must_use]
  fn from_post(post: &Post, glyph_id: GlyphId) -> core::result::Result<Option<Self>, Never> {
    Ok(
      match glyph_id.try_into() {
        Ok(value) => Some(value),
        Err(_out_of_range) => None,
      }
      .and_then(|id| post.glyph_name(id))
      .map(|s| s.as_bytes())
      .map(|explicit_argument_0| {
        let Ok(explicit_value) = Self::from_bytes(explicit_argument_0);
        explicit_value
      }),
    )
  }

  #[must_use]
  fn from_cff_sid(cff: &Cff, sid: Sid) -> core::result::Result<Option<Self>, Never> {
    Ok(
      cff
        .string(sid)
        .and_then(|s| match core::str::from_utf8(s) {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_invalid_utf8) => None,
        })
        .map(|s| s.as_bytes())
        .map(|explicit_argument_0| {
          let Ok(explicit_value) = Self::from_bytes(explicit_argument_0);
          explicit_value
        }),
    )
  }

  #[must_use]
  fn synthesize(glyph_id: GlyphId) -> core::result::Result<Self, Never> {
    use core::fmt::Write;
    let mut name = Self {
      is_synthesized: true,
      ..Self::default()
    };
    let _infallible_name_write = write!(GlyphNameWrite(&mut name), "gid{}", {
      let Ok(value) = glyph_id.to_u32();
      value
    });

    Ok(name)
  }

  #[doc = " Appends the given bytes to `self` while keeping the maximum length"]
  #[doc = " at 63 bytes."]
  #[doc = ""]
  #[doc = " This exists primarily to support the [`core::fmt::Write`] impl"]
  #[doc = " (which is used for generating synthesized glyph names) because"]
  #[doc = " we have no guarantee of how many times `write_str` might be called"]
  #[doc = " for a given format."]
  fn append(&mut self, bytes: &[u8]) -> core::result::Result<(), Never> {
    let Ok(start) = console_core_number_conversion::index(self.len);

    match self.name.get_mut(start..) {
      Some(space) => {
        for (slot, byte) in space.iter_mut().zip(bytes) {
          *slot = *byte;
          self.len = self.len.saturating_add(1);
        }
      }
      None => {}
    }

    Ok(())
  }
}

impl Default for GlyphName {
  fn default() -> Self {
    Self {
      name: [0; match console_core_number_conversion::const_u8_index(MAX_GLYPH_NAME_LEN) {
        Ok(size) => size,
      }],
      len: 0,
      is_synthesized: false,
    }
  }
}

impl core::fmt::Debug for GlyphName {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.debug_struct("GlyphName")
      .field(
        "name",
        &({
          let Ok(explicit_value) = self.as_str();
          explicit_value
        }),
      )
      .field("is_synthesized", &self.is_synthesized)
      .finish()
  }
}

impl core::fmt::Display for GlyphName {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    write!(
      f,
      "{}",
      ({
        let Ok(explicit_value) = self.as_str();
        explicit_value
      })
    )
  }
}

impl core::ops::Deref for GlyphName {
  type Target = str;

  fn deref(&self) -> &Self::Target {
    let Ok(explicit_value) = self.as_str();
    explicit_value
  }
}

impl PartialEq<&str> for GlyphName {
  fn eq(&self, other: &&str) -> bool {
    ({
      let Ok(explicit_value) = self.as_str();
      explicit_value
    }) == *other
  }
}

struct GlyphNameWrite<'a>(&'a mut GlyphName);

impl core::fmt::Write for GlyphNameWrite<'_> {
  fn write_str(&mut self, s: &str) -> core::fmt::Result {
    let Ok(()) = self.0.append(s.as_bytes());
    Ok(())
  }
}

#[derive(Clone)]
enum Iter<'a> {
  Post(Range<u32>, Post<'a>),
  Cff(Cff<'a>, charset::Iter<'a>),
  Synthesized(Range<u32>),
}

type NamedGlyph = Result<(GlyphId, GlyphName), GlyphId>;

impl Iter<'_> {
  fn next_name(&mut self) -> core::result::Result<Option<NamedGlyph>, Never> {
    Ok(match self {
      Self::Post(range, post) => {
        let gid = {
          let checked_value = match range.next() {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          };
          let Ok(value) = GlyphId::new(checked_value);
          value
        };
        Some(
          ({
            let Ok(explicit_value) = GlyphName::from_post(post, gid);
            explicit_value
          })
          .map(|name| (gid, name))
          .ok_or(gid),
        )
      }
      Self::Cff(cff, iter) => {
        let (gid, sid) = match iter.next() {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        Some(
          ({
            let Ok(explicit_value) = GlyphName::from_cff_sid(cff, sid);
            explicit_value
          })
          .map(|name| (gid, name))
          .ok_or(gid),
        )
      }
      Self::Synthesized(range) => {
        let gid = {
          let checked_value_2 = match range.next() {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          };
          let Ok(value) = GlyphId::new(checked_value_2);
          value
        };
        Some(Ok((
          (gid),
          ({
            let Ok(explicit_value) = GlyphName::synthesize(gid);
            explicit_value
          }),
        )))
      }
    })
  }
}

impl Iterator for Iter<'_> {
  type Item = (GlyphId, GlyphName);

  fn next(&mut self) -> Option<Self::Item> {
    let match_value = {
      ({
        let Ok(explicit_value) = self.next_name();
        explicit_value
      })?
    };

    match match_value {
      Ok((gid, name)) => match crate::explicit_answers::Emptiness::from(name.is_empty()) {
        crate::explicit_answers::Emptiness::Empty => {
          let Ok(synthesized) = GlyphName::synthesize(gid);
          Some((gid, synthesized))
        }
        crate::explicit_answers::Emptiness::NonEmpty => Some((gid, name)),
      },
      Err(gid) => {
        let Ok(synthesized) = GlyphName::synthesize(gid);
        Some((gid, synthesized))
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_font_reading::{FontData, FontRead};

  #[test]
  fn synthesized_glyph_names() -> Result<(), console_core_font_reading::ReadError> {
    let count = 58;
    let names = GlyphNames {
      inner: Inner::Synthesized(58),
    };
    let names_buf = (0..count).map(|i| format!("gid{i}")).collect::<Vec<_>>();
    let expected_names = names_buf.iter().map(|s| s.as_str()).collect::<Vec<_>>();

    for (_, name) in {
      let Ok(explicit_value) = names.iter();
      explicit_value
    } {
      let Ok(is_synthesized) = name.is_synthesized();

      assert!(matches!(
        is_synthesized,
        crate::explicit_answers::Synthesis::Synthesized
      ))
    }

    check_names(&names, &expected_names, GlyphNameSource::Synthesized)?;
    Ok(())
  }

  #[test]
  fn synthesize_for_empty_names() -> ::core::result::Result<(), &'static str> {
    let mut post_data = console_core_font_fixtures::post::SIMPLE.to_vec();

    post_data.truncate(post_data.len().saturating_sub(5));
    post_data.push(0);
    let post = Post::read({
      let Ok(value) = FontData::new(&post_data);
      value
    })
    .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let Ok(gid) = GlyphId::new(9);
    let map_err = gid
      .try_into()
      .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    assert!(
      match post.glyph_name(map_err) {
        Some(read_value) => read_value,
        None =>
          return ::core::result::Result::Err(::core::concat!(
            ::core::file!(),
            ":",
            ::core::line!(),
            ": expected Some, found None"
          )),
      }
      .is_empty()
    );
    let names = GlyphNames {
      inner: Inner::Post(post, 10),
    };
    assert_eq!(
      {
        let Ok(explicit_value) = names.get(gid);

        match explicit_value {
          Some(read_value) => read_value,
          None => {
            return ::core::result::Result::Err(::core::concat!(
              ::core::file!(),
              ":",
              ::core::line!(),
              ": expected Some, found None"
            ));
          }
        }
      },
      "gid9"
    );
    assert_eq!(
      match ({
        let Ok(explicit_value) = names.iter();
        explicit_value
      })
      .last()
      {
        Some(read_value) => read_value,
        None =>
          return ::core::result::Result::Err(::core::concat!(
            ::core::file!(),
            ":",
            ::core::line!(),
            ": expected Some, found None"
          )),
      }
      .1,
      "gid9"
    );
    ::core::result::Result::Ok(())
  }

  #[test]
  fn cff_glyph_names() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED)?;
    let Ok(names) = GlyphNames::new(&font);
    assert_eq!(
      ({
        let Ok(explicit_value) = names.source();
        explicit_value
      }),
      GlyphNameSource::Cff
    );
    let expected_names = [".notdef", "i", "j", "k", "l"];
    check_names(&names, &expected_names, GlyphNameSource::Cff)?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn post_glyph_names() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::HVAR_WITH_TRUNCATED_ADVANCE_INDEX_MAP)?;
    let Ok(names) = GlyphNames::new(&font);
    let expected_names = [
      ".notdef",
      "space",
      "A",
      "I",
      "T",
      "Aacute",
      "Agrave",
      "Iacute",
      "Igrave",
      "Amacron",
      "Imacron",
      "acutecomb",
      "gravecomb",
      "macroncomb",
      "A.001",
      "A.002",
      "A.003",
      "A.004",
      "A.005",
      "A.006",
      "A.007",
      "A.008",
      "A.009",
      "A.010",
    ];
    check_names(&names, &expected_names, GlyphNameSource::Post)?;
    ::core::result::Result::Ok(())
  }

  #[test]
  fn post_glyph_names_partial() -> ::core::result::Result<(), console_core_font_reading::ReadError>
  {
    let font = FontRef::new(console_core_font_fixtures::HVAR_WITH_TRUNCATED_ADVANCE_INDEX_MAP)?;
    let Ok(mut names) = GlyphNames::new(&font);

    let len = match &mut names.inner {
      Inner::Post(_, length) => length,
      Inner::Cff(..) | Inner::Synthesized(_) => {
        return Err(console_core_font_reading::ReadError::MalformedData(
          "expected a Post table",
        ));
      }
    };

    *len = u32::wrapping_add(*len, 4);
    let expected_names = [
      ".notdef",
      "space",
      "A",
      "I",
      "T",
      "Aacute",
      "Agrave",
      "Iacute",
      "Igrave",
      "Amacron",
      "Imacron",
      "acutecomb",
      "gravecomb",
      "macroncomb",
      "A.001",
      "A.002",
      "A.003",
      "A.004",
      "A.005",
      "A.006",
      "A.007",
      "A.008",
      "A.009",
      "A.010",
      "gid24",
      "gid25",
      "gid26",
      "gid27",
    ];
    check_names(&names, &expected_names, GlyphNameSource::Post)?;
    ::core::result::Result::Ok(())
  }

  fn check_names(
    names: &GlyphNames,
    expected_names: &[&str],
    expected_source: GlyphNameSource,
  ) -> core::result::Result<(), console_core_font_reading::ReadError> {
    assert_eq!(
      ({
        let Ok(explicit_value) = names.source();
        explicit_value
      }),
      expected_source
    );
    let iter_names = ({
      let Ok(explicit_value) = names.iter();
      explicit_value
    })
    .collect::<Vec<_>>();
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(iter_names.len());
    assert_eq!(
      fixed_index,
      match console_core_number_conversion::fixed_index(expected_names.len()) {
        Ok(length) => length,
      }
    );

    for (i, expected) in expected_names.iter().enumerate() {
      let Ok(gid) = GlyphId::new({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
        migrated_value
      });
      let name = ({
        let Ok(explicit_value) = names.get(gid);
        explicit_value
      })
      .ok_or(console_core_font_reading::ReadError::MalformedData(
        "missing fixture glyph",
      ))?;
      assert_eq!(name, expected);
      let Ok(position) = console_core_number_conversion::index(i);
      let item = iter_names
        .get(position)
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;

      assert_eq!(item.0, gid);
      assert_eq!(item.1, expected);
    }

    Ok(())
  }
}
