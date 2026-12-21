use console_core_font_reading::{
  TableProvider,
  ps::cff::charset::Charset,
  tables::{cff::Cff, post::Post},
};

use crate::hb::face::FontKind;

#[derive(Clone)]
pub enum GlyphNames<'a> {
  None,
  Cff(Cff<'a>, Charset<'a>),
  Post(Post<'a>),
}

impl<'a> GlyphNames<'a> {
  #[must_use]
  pub fn new(font: &FontKind<'a>) -> core::result::Result<Self, console_core_never::Never> {
    Ok(match font {
      FontKind::FontRef(font_2) => {
        let Ok(explicit_value) = Self::from_tables(&font_2.font);
        explicit_value
      }
      FontKind::FontInstance(instance, _) => {
        let Ok(explicit_value) = Self::from_tables(&instance.tables());
        explicit_value
      }
    })
  }

  #[must_use]
  pub(crate) fn from_tables(
    font: &impl TableProvider<'a>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(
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
        Some((cff, charset)) => Self::Cff(cff, charset),
        ::core::option::Option::None => match font.post() {
          Ok(post) => Self::Post(post),
          Err(_missing_post_table) => Self::None,
        },
      },
    )
  }

  #[must_use]
  pub fn get(
    &self,
    glyph_id: u32,
  ) -> core::result::Result<Option<&str>, console_core_never::Never> {
    let name = match match self {
      Self::Cff(cff, charset) => {
        let sid = match match charset.string_id(
          <::console_core_font_reading::types::GlyphId as ::core::convert::From<
            ::core::primitive::u32,
          >>::from(glyph_id),
        ) {
          ::core::result::Result::Ok(value) => ::core::option::Option::Some(value),
          ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };

        match core::str::from_utf8(match cff.string(sid) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }) {
          ::core::result::Result::Ok(value) => ::core::option::Option::Some(value),
          ::core::result::Result::Err(_invalid_utf8) => ::core::option::Option::None,
        }
      }
      Self::Post(post) => {
        let gid: u16 = match match glyph_id.try_into() {
          ::core::result::Result::Ok(value) => ::core::option::Option::Some(value),
          ::core::result::Result::Err(_outside_integer_range) => ::core::option::Option::None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        post.glyph_name(
          <::console_core_font_reading::types::GlyphId16 as ::core::convert::From<
            ::core::primitive::u16,
          >>::from(gid),
        )
      }
      Self::None => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok((!name.is_empty()).then_some(name))
  }
}
