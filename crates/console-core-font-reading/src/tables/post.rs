//! the [post (PostScript)](https://docs.microsoft.com/en-us/typography/opentype/spec/post#header) table

include!("../../../../generated/console-core-font-reading/generated_post.rs");

impl<'a> Post<'a> {
  pub fn num_names(&self) -> Result<u64, console_core_never::Never> {
    let Ok(read_version) = self.version();

    Ok(match read_version {
      Version16Dot16::VERSION_1_0 => {
        let Ok(value_11) =
          console_core_number_conversion::fitted::<_, u64>(DEFAULT_GLYPH_NAMES.len());

        value_11
      }
      Version16Dot16::VERSION_2_0 => {
        let Ok(num_glyphs) = self.num_glyphs();
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, u64>(match num_glyphs {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => 0,
          });
        migrated_value
      }
      _ => 0,
    })
  }

  pub fn glyph_name(
    &self,
    glyph_id: GlyphId16,
  ) -> Result<Option<&str>, console_core_never::Never> {
    let Ok(gid) = glyph_id.to_u16();
    let Ok(position) = console_core_number_conversion::index(gid);

    match self.version() {
      Ok(Version16Dot16::VERSION_1_0) => Ok(DEFAULT_GLYPH_NAMES.get(position).copied()),
      Ok(Version16Dot16::VERSION_2_0) => {
        let Ok(indices) = self.glyph_name_index();
        let name_index = match indices.and_then(|table| table.get(position)) {
          Some(index) => index,
          None => return Ok(None),
        };
        let Ok(index) = name_index.get();
        self.indexed_glyph_name(index)
      }
      Ok(_) => Ok(None),
    }
  }

  fn indexed_glyph_name(&self, index: u16) -> Result<Option<&str>, Never> {
    let Ok(position) = console_core_number_conversion::index(index);
    let Ok(standard_count) =
      console_core_number_conversion::fixed_index(DEFAULT_GLYPH_NAMES.len());
    let custom_index = match u64::from(index).checked_sub(standard_count) {
      Some(offset) => offset,
      None => return Ok(DEFAULT_GLYPH_NAMES.get(position).copied()),
    };
    let Ok(strings) = self.string_data();
    Ok(strings.and_then(|table| match table.get(custom_index) {
      Ok(name) => name.map(|entry| entry.0),
      Err(_unreadable_name) => None,
    }))
  }

  #[cfg(feature = "experimental_traverse")]
  #[must_use]
  fn traverse_string_data(
    &self,
  ) -> core::result::Result<FieldType<'a>, console_core_never::Never> {
    Ok(FieldType::I8(-42))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PString<'a>(&'a str);

impl<'a> PString<'a> {
  pub fn as_str(&self) -> Result<&'a str, console_core_never::Never> {
    Ok(self.0)
  }
}

impl core::ops::Deref for PString<'_> {
  type Target = str;

  fn deref(&self) -> &Self::Target {
    self.0
  }
}

impl PartialEq<&str> for PString<'_> {
  fn eq(&self, other: &&str) -> bool {
    self.0 == *other
  }
}

impl<'a> FontRead<'a> for PString<'a> {
  fn read(data: FontData<'a>) -> Result<Self, ReadError> {
    let len: u8 = data.read_at(0)?;
    let Ok(bytes) = data.as_bytes();
    let Ok(count) = console_core_number_conversion::index(u32::from(len));
    let pstring = bytes
      .get(1..)
      .and_then(|tail| tail.get(..count))
      .ok_or(ReadError::OutOfBounds)?;
    let invalid_ascii = || ReadError::MalformedData("Must be valid ascii");

    pstring.is_ascii().then_some(()).ok_or_else(invalid_ascii)?;

    core::str::from_utf8(pstring)
      .map(PString)
      .map_err(|_invalid| invalid_ascii())
  }
}

impl VarSize for PString<'_> {
  type Size = u8;
}

#[rustfmt::skip]
pub static DEFAULT_GLYPH_NAMES: [&str; 258] = [
    ".notdef", ".null", "nonmarkingreturn", "space", "exclam", "quotedbl", "numbersign", "dollar",
    "percent", "ampersand", "quotesingle", "parenleft", "parenright", "asterisk", "plus", "comma",
    "hyphen", "period", "slash", "zero", "one", "two", "three", "four", "five", "six", "seven",
    "eight", "nine", "colon", "semicolon", "less", "equal", "greater", "question", "at", "A", "B",
    "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S", "T", "U",
    "V", "W", "X", "Y", "Z", "bracketleft", "backslash", "bracketright", "asciicircum",
    "underscore", "grave", "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n",
    "o", "p", "q", "r", "s", "t", "u", "v", "w", "x", "y", "z", "braceleft", "bar", "braceright",
    "asciitilde", "Adieresis", "Aring", "Ccedilla", "Eacute", "Ntilde", "Odieresis", "Udieresis",
    "aacute", "agrave", "acircumflex", "adieresis", "atilde", "aring", "ccedilla", "eacute",
    "egrave", "ecircumflex", "edieresis", "iacute", "igrave", "icircumflex", "idieresis", "ntilde",
    "oacute", "ograve", "ocircumflex", "odieresis", "otilde", "uacute", "ugrave", "ucircumflex",
    "udieresis", "dagger", "degree", "cent", "sterling", "section", "bullet", "paragraph",
    "germandbls", "registered", "copyright", "trademark", "acute", "dieresis", "notequal", "AE",
    "Oslash", "infinity", "plusminus", "lessequal", "greaterequal", "yen", "mu", "partialdiff",
    "summation", "product", "pi", "integral", "ordfeminine", "ordmasculine", "Omega", "ae",
    "oslash", "questiondown", "exclamdown", "logicalnot", "radical", "florin", "approxequal",
    "Delta", "guillemotleft", "guillemotright", "ellipsis", "nonbreakingspace", "Agrave", "Atilde",
    "Otilde", "OE", "oe", "endash", "emdash", "quotedblleft", "quotedblright", "quoteleft",
    "quoteright", "divide", "lozenge", "ydieresis", "Ydieresis", "fraction", "currency",
    "guilsinglleft", "guilsinglright", "fi", "fl", "daggerdbl", "periodcentered", "quotesinglbase",
    "quotedblbase", "perthousand", "Acircumflex", "Ecircumflex", "Aacute", "Edieresis", "Egrave",
    "Iacute", "Icircumflex", "Idieresis", "Igrave", "Oacute", "Ocircumflex", "apple", "Ograve",
    "Uacute", "Ucircumflex", "Ugrave", "dotlessi", "circumflex", "tilde", "macron", "breve",
    "dotaccent", "ring", "cedilla", "hungarumlaut", "ogonek", "caron", "Lslash", "lslash",
    "Scaron", "scaron", "Zcaron", "zcaron", "brokenbar", "Eth", "eth", "Yacute", "yacute", "Thorn",
    "thorn", "minus", "multiply", "onesuperior", "twosuperior", "threesuperior", "onehalf",
    "onequarter", "threequarters", "franc", "Gbreve", "gbreve", "Idotaccent", "Scedilla",
    "scedilla", "Cacute", "cacute", "Ccaron", "ccaron", "dcroat",
];

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_font_fixtures::bebuffer::BeBuffer;

  #[test]
  fn a_glyph_name_requires_its_declared_ascii_bytes() -> Result<(), ReadError> {
    let Ok(empty) = FontData::new(&[0]);
    let Ok(short) = FontData::new(&[2, b'a']);
    let Ok(non_ascii) = FontData::new(&[1, 0xff]);
    let name = PString::read(empty)?;

    assert!(name.is_empty());
    assert!(matches!(PString::read(short), Err(ReadError::OutOfBounds)));
    assert!(matches!(
      PString::read(non_ascii),
      Err(ReadError::MalformedData(_))
    ));

    Ok(())
  }

  #[test]
  fn test_post() -> ::core::result::Result<(), crate::read::ReadError> {
    let table = Post::read(<crate::font_data::FontData<'_> as ::core::convert::From<
      &[::core::primitive::u8],
    >>::from(console_core_font_fixtures::post::SIMPLE))?;
    assert_eq!(table.version(), Ok(Version16Dot16::VERSION_2_0));
    assert_eq!(
      table.underline_position(),
      Ok({
        let Ok(explicit_value) = FWord::new(-75);
        explicit_value
      })
    );
    assert_eq!(
      table.glyph_name({
        let Ok(explicit_value) = GlyphId16::new(1);
        explicit_value
      }),
      Ok(Some(".notdef"))
    );
    assert_eq!(
      table.glyph_name({
        let Ok(explicit_value) = GlyphId16::new(2);
        explicit_value
      }),
      Ok(Some("space"))
    );
    assert_eq!(
      table.glyph_name({
        let Ok(explicit_value) = GlyphId16::new(7);
        explicit_value
      }),
      Ok(Some("hello"))
    );
    assert_eq!(
      table.glyph_name({
        let Ok(explicit_value) = GlyphId16::new(8);
        explicit_value
      }),
      Ok(Some("hi"))
    );
    assert_eq!(
      table.glyph_name({
        let Ok(explicit_value) = GlyphId16::new(9);
        explicit_value
      }),
      Ok(Some("hola"))
    );
    ::core::result::Result::Ok(())
  }

  fn make_basic_post(
    version: Version16Dot16,
    glyph_count: crate::Presence,
  ) -> ::core::result::Result<BeBuffer, ::console_core_never::Never> {
    let mut buf = console_core_font_fixtures::be_buffer! { (version), ({ let Ok(value) = Fixed::from_i32(5); value }), (..([{ let Ok(value) = FWord::new(6); value }, { let Ok(value) = FWord::new(7); value }])), (0u32), (..([7u32, 8, 9, 10])) };

    match glyph_count {
      crate::Presence::Present => {
        buf.extend([0u16]);
      }
      crate::Presence::Absent => {}
    }

    ::core::result::Result::Ok(buf)
  }

  #[test]
  fn parse_versioned_fields_v1() -> ::core::result::Result<(), crate::read::ReadError> {
    let ::core::result::Result::Ok(buf) =
      make_basic_post(Version16Dot16::VERSION_1_0, crate::Presence::Present);
    let postv1 = Post::read(<crate::font_data::FontData<'_> as ::core::convert::From<
      &[::core::primitive::u8],
    >>::from(&*buf))?;
    assert!(matches!(postv1.num_glyphs(), Ok(None)));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn parse_versioned_fields_v2() -> ::core::result::Result<(), crate::read::ReadError> {
    let ::core::result::Result::Ok(buf) =
      make_basic_post(Version16Dot16::VERSION_2_0, crate::Presence::Absent);
    let postv2 = Post::read(<crate::font_data::FontData<'_> as ::core::convert::From<
      &[::core::primitive::u8],
    >>::from(&*buf))?;

    assert!(matches!(postv2.num_glyphs(), Ok(None)));

    let ::core::result::Result::Ok(buf_2) =
      make_basic_post(Version16Dot16::VERSION_2_0, crate::Presence::Present);
    let postv2_2 = Post::read(<crate::font_data::FontData<'_> as ::core::convert::From<
      &[::core::primitive::u8],
    >>::from(&*buf_2))?;

    assert_eq!((postv2_2.num_glyphs()), Ok(Some(0)));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn parse_versioned_fields_v3() -> ::core::result::Result<(), crate::read::ReadError> {
    let ::core::result::Result::Ok(buf) =
      make_basic_post(Version16Dot16::VERSION_3_0, crate::Presence::Present);
    let postv3 = Post::read(<crate::font_data::FontData<'_> as ::core::convert::From<
      &[::core::primitive::u8],
    >>::from(&*buf))?;
    assert!(matches!(postv3.num_glyphs(), Ok(None)));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn num_names_defaults_to_zero_without_num_glyphs()
  -> ::core::result::Result<(), crate::read::ReadError> {
    let ::core::result::Result::Ok(buf) =
      make_basic_post(Version16Dot16::VERSION_2_0, crate::Presence::Absent);
    let post = Post::read(<crate::font_data::FontData<'_> as ::core::convert::From<
      &[::core::primitive::u8],
    >>::from(&*buf))?;

    assert_eq!(post.num_names(), Ok(0));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn glyph_name_missing_string_data_returns_none()
  -> ::core::result::Result<(), crate::read::ReadError> {
    let buf = console_core_font_fixtures::be_buffer! { (Version16Dot16::VERSION_2_0), ({ let Ok(value) = Fixed::from_i32(5); value }), (..([{ let Ok(value) = FWord::new(6); value }, { let Ok(value) = FWord::new(7); value }])), (0u32), (..([7u32, 8, 9, 10])), (1u16), (258u16) };
    let post = Post::read(<crate::font_data::FontData<'_> as ::core::convert::From<
      &[::core::primitive::u8],
    >>::from(&*buf))?;

    assert_eq!(
      post.glyph_name({
        let Ok(explicit_value) = GlyphId16::new(0);
        explicit_value
      }),
      Ok(None)
    );
    ::core::result::Result::Ok(())
  }
}
