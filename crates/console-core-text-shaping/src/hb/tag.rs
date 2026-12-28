use crate::explicit_answers::{Emptiness, Flag, GlyphMatch, LowerBound, TagMatch};
use alloc::vec::Vec;
use console_core_computer_concepts::Equality;
use console_core_never::Never;

use super::common::TagExt;
use super::{Language, Script, Tag, script, tag_table};

type ThreeTags = Vec<Tag>;

fn language_parts(language: &[u8]) -> Result<(&[u8], Option<&[u8]>), Never> {
  match language {
    [b'x', b'-', ..] => return Ok((&[], Some(language))),
    _ => {}
  }

  let mut prefix = None;

  for (offset, window) in language.windows(3).enumerate() {
    match window {
      [b'-', b'x', b'-'] => {
        let (before, suffix) = match language.split_at_checked(offset) {
          Some(parts) => parts,
          None => break,
        };
        let base = match prefix {
          Some(found) => found,
          None => before,
        };

        return Ok((base, suffix.strip_prefix(b"-")));
      }
      [b'-', _, b'-'] => prefix = language.get(..offset),
      _ => {}
    }
  }

  Ok((
    match prefix {
      Some(found) => found,
      None => language,
    },
    None,
  ))
}

#[doc = " Converts an `Script` and an `Language` to script and language tags."]
#[must_use]
pub fn tags_from_script_and_language(
  script: Option<Script>,
  language: Option<&Language>,
) -> Result<(ThreeTags, ThreeTags), Never> {
  let mut needs_script = true;
  let mut scripts = Vec::new();
  let mut languages = Vec::new();

  match language {
    Some(language_2) => {
      let Ok(language_3) = language_2.as_bytes();

      let Ok((prefix, private_use_subtag)) = language_parts(language_3);

      needs_script = !matches!(
        {
          let Ok(explicit_value) = parse_private_use_subtag(
            private_use_subtag,
            b"-hbsc",
            u8::to_ascii_lowercase,
            &mut scripts,
          );
          explicit_value
        },
        GlyphMatch::Matched
      );

      let Ok(()) = prepare_needs_language(&mut languages, prefix, private_use_subtag);
    }
    None => {}
  }

  match Flag::from(needs_script) {
    Flag::Set => {
      let Ok(()) = all_tags_from_script(script, &mut scripts);
    }
    Flag::Clear => {}
  }

  Ok((scripts, languages))
}

fn prepare_needs_language(
  languages: &mut Vec<Tag>,
  prefix: &[u8],
  private_use_subtag: Option<&[u8]>,
) -> Result<(), Never> {
  let needs_language = !matches!(
    {
      let Ok(explicit_value) = parse_private_use_subtag(
        private_use_subtag,
        b"-hbot",
        u8::to_ascii_uppercase,
        &mut *languages,
      );
      explicit_value
    },
    GlyphMatch::Matched
  );

  match Flag::from(needs_language) {
    Flag::Set => {
      let Ok(()) = append_language(prefix, languages);
    }
    Flag::Clear => {}
  }

  Ok(())
}

fn parse_private_use_subtag(
  private_use_subtag: Option<&[u8]>,
  prefix: &[u8],
  normalize: fn(&u8) -> u8,
  tags: &mut ThreeTags,
) -> Result<GlyphMatch, Never> {
  let private_use_subtag_3 = match private_use_subtag {
    Some(private_use_subtag_2) => private_use_subtag_2,
    None => {
      return Ok(GlyphMatch::from(false));
    }
  };

  let private_use_subtag_4 = match private_use_subtag_3.iter().enumerate().find_map(|(i, _)| {
    {
      let checked_value = private_use_subtag_3.get(i..)?;
      checked_value
    }
    .strip_prefix(prefix)
  }) {
    Some(remainder) => remainder,
    None => return Ok(GlyphMatch::Mismatched),
  };

  let mut tag = Vec::<u8>::new();

  for c in private_use_subtag_4.iter().take(4) {
    match Flag::from(c.is_ascii_alphanumeric()) {
      Flag::Set => {
        tag.push((normalize)(c));
      }
      Flag::Clear => break,
    }
  }

  parse_tag(tags, &tag)
}

fn parse_tag(tags: &mut ThreeTags, tag: &Vec<u8>) -> Result<GlyphMatch, Never> {
  match Emptiness::from(tag.is_empty()) {
    Emptiness::Empty => {
      return Ok(GlyphMatch::from(false));
    }
    Emptiness::NonEmpty => {}
  }

  let mut tag_2 = Tag::from_bytes_lossy(tag.as_slice());

  match Equality::from(tag_2.as_u32() & 0xDFDF_DFDF == Tag::default_script().as_u32()) {
    Equality::Equal => {
      tag_2 = {
        let Ok(value) = Tag::from_u32(tag_2.as_u32() ^ !0xDFDF_DFDF);
        value
      };
    }
    Equality::Unequal => {}
  }

  tags.push(tag_2);

  Ok(GlyphMatch::from(true))
}

#[must_use]
fn lang_cmp(s1: &[u8], s2: &[u8]) -> Result<core::cmp::Ordering, Never> {
  let Ok(first) = console_core_number_conversion::fixed_index(
    match s1.iter().position(|&c| matches!(c, b'-' | b'\0')) {
      Some(found_value) => found_value,
      None => s1.len(),
    },
  );
  let Ok(second) = console_core_number_conversion::fixed_index(
    match s2.iter().position(|&c| matches!(c, b'-' | b'\0')) {
      Some(found_value) => found_value,
      None => s2.len(),
    },
  );
  let Ok(limit) = console_core_number_conversion::index(first.max(second));
  Ok(s1.iter().take(limit).cmp(s2.iter().take(limit)))
}

#[must_use]
pub(super) fn subtag_matches(
  language: impl AsRef<[u8]>,
  subtag: impl AsRef<[u8]>,
) -> Result<TagMatch, Never> {
  let language_2 = language.as_ref();
  let subtag_2 = subtag.as_ref();

  match subtag_2 {
    [] => return Ok(TagMatch::Mismatched),
    [_, ..] => {}
  }

  for rest in language_2.iter().enumerate().flat_map(|(i, _)| {
    {
      let checked_value = language_2.get(i..)?;
      checked_value
    }
    .strip_prefix(subtag_2)
  }) {
    match rest.first() {
      Some(c) => match Flag::from(c.is_ascii_alphanumeric()) {
        Flag::Clear => {
          return Ok(TagMatch::from(true));
        }
        Flag::Set => {}
      },
      None => {
        return Ok(TagMatch::from(true));
      }
    }
  }

  Ok(TagMatch::from(false))
}

#[must_use]
pub(super) fn lang_matches(
  language: impl AsRef<[u8]>,
  spec: impl AsRef<[u8]>,
) -> Result<TagMatch, Never> {
  let language_2 = language.as_ref();
  let spec_2 = spec.as_ref();

  match crate::explicit_answers::PatternMatch::from(language_2.starts_with(spec_2)) {
    crate::explicit_answers::PatternMatch::Matched => {
      let Ok(fixed_index) = console_core_number_conversion::fixed_index(language_2.len());
      return Ok(
        match TagMatch::from(
          fixed_index == {
            let Ok(length) = console_core_number_conversion::fixed_index(spec_2.len());
            length
          },
        ) {
          TagMatch::Matched => TagMatch::Matched,
          TagMatch::Mismatched => TagMatch::from(
            language_2.get({
              let Ok(position) = console_core_number_conversion::index(spec_2.len());
              position
            }) == Some(&b'-'),
          ),
        },
      );
    }
    crate::explicit_answers::PatternMatch::Mismatched => {}
  }

  Ok(TagMatch::from(false))
}

fn tags_from_language(language: &Language, tags: &mut ThreeTags) -> Result<(), Never> {
  let Ok(language_2) = language.as_bytes();

  let complex = match core::str::from_utf8(language_2) {
    Ok(language_str) => {
      let Ok(found) = tag_table::tags_from_complex_language(language_str.as_bytes(), tags);
      found
    }
    Err(_invalid_language) => TagMatch::Mismatched,
  };

  match complex {
    TagMatch::Matched => return Ok(()),
    TagMatch::Mismatched => {}
  }

  let sublang = match language_2 {
    [_, _, _, _, _, _, ..] => {
      let mut parts = language_2.splitn(2, |byte| *byte == b'-');

      match (parts.next(), parts.next()) {
        (Some(_primary), Some(rest @ [first, _, _] | rest @ [first, _, _, b'-', ..])) => {
          match Flag::from(first.is_ascii_alphabetic()) {
            Flag::Set => rest,
            Flag::Clear => language_2,
          }
        }
        _ => language_2,
      }
    }
    _ => language_2,
  };

  use tag_table::OPEN_TYPE_LANGUAGES;

  let candidates = match OPEN_TYPE_LANGUAGES.get(
    OPEN_TYPE_LANGUAGES.partition_point(|entry| {
      let Ok(order) = lang_cmp(&entry.language, sublang);
      order.is_lt()
    })..,
  ) {
    Some(present) => present,
    None => &[],
  };

  for entry in candidates {
    let Ok(order) = lang_cmp(&entry.language, sublang);

    match order {
      core::cmp::Ordering::Equal => {}
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => break,
    }

    let is_null_flag =
      match Flag::from(entry.tag.is_null() == crate::explicit_answers::NullTag::Null) {
        Flag::Set => Flag::Set,
        Flag::Clear => Flag::from(tags.len() >= 3),
      };

    match is_null_flag {
      Flag::Set => return Ok(()),
      Flag::Clear => tags.push(entry.tag),
    }
  }

  match Emptiness::from(tags.is_empty()) {
    Emptiness::NonEmpty => return Ok(()),
    Emptiness::Empty => {}
  }

  let Ok(fixed_index) = console_core_number_conversion::fixed_index(language_2.len());

  match Equality::from(fixed_index == 3) {
    Equality::Equal => {
      tags.push(Tag::from_bytes_lossy(language_2).to_uppercase());
    }
    Equality::Unequal => {}
  }

  Ok(())
}

fn all_tags_from_script(script: Option<Script>, tags: &mut ThreeTags) -> Result<(), Never> {
  let selected = match script {
    Some(value) => value,
    None => return Ok(()),
  };
  let Ok(modern) = new_tag_from_script(selected);

  all_tags_from_script_with_modern(tags, selected, modern)
}

fn all_tags_from_script_with_modern(
  tags: &mut ThreeTags,
  selected: Script,
  modern: Option<Tag>,
) -> Result<(), Never> {
  match modern {
    Some(tag) => {
      let Ok(()) = all_tags_from_script_for_tag(tags, tag);
    }
    None => {}
  }

  match LowerBound::from(tags.len() < 3) {
    LowerBound::Below => {
      let Ok(legacy) = old_tag_from_script(selected);
      tags.push(legacy);
    }
    LowerBound::NotBelow => {}
  }

  Ok(())
}

fn all_tags_from_script_for_tag(tags: &mut ThreeTags, tag: Tag) -> Result<(), Never> {
  let Ok(myanmar) = Tag::new(b"mym2");

  match Equality::from(tag == myanmar) {
    Equality::Equal => {}
    Equality::Unequal => {
      let Ok([first, second, third, _]) = tag.to_be_bytes();
      let Ok(version_three) = Tag::new(&[first, second, third, b'3']);
      tags.push(version_three);
    }
  }

  match LowerBound::from(tags.len() < 3) {
    LowerBound::Below => tags.push(tag),
    LowerBound::NotBelow => {}
  }

  Ok(())
}

#[must_use]
fn new_tag_from_script(script: Script) -> Result<Option<Tag>, Never> {
  Ok(match script {
    script::BENGALI => Some({
      let Ok(value) = Tag::new(b"bng2");
      value
    }),
    script::DEVANAGARI => Some({
      let Ok(value) = Tag::new(b"dev2");
      value
    }),
    script::GUJARATI => Some({
      let Ok(value) = Tag::new(b"gjr2");
      value
    }),
    script::GURMUKHI => Some({
      let Ok(value) = Tag::new(b"gur2");
      value
    }),
    script::KANNADA => Some({
      let Ok(value) = Tag::new(b"knd2");
      value
    }),
    script::MALAYALAM => Some({
      let Ok(value) = Tag::new(b"mlm2");
      value
    }),
    script::ORIYA => Some({
      let Ok(value) = Tag::new(b"ory2");
      value
    }),
    script::TAMIL => Some({
      let Ok(value) = Tag::new(b"tml2");
      value
    }),
    script::TELUGU => Some({
      let Ok(value) = Tag::new(b"tel2");
      value
    }),
    script::MYANMAR => Some({
      let Ok(value) = Tag::new(b"mym2");
      value
    }),
    _ => None,
  })
}

#[must_use]
fn old_tag_from_script(script: Script) -> Result<Tag, Never> {
  Ok(match script {
    script::MATH => {
      let Ok(value) = Tag::new(b"math");
      value
    }

    script::HIRAGANA => {
      let Ok(value) = Tag::new(b"kana");
      value
    }

    script::LAO => {
      let Ok(value) = Tag::new(b"lao ");
      value
    }
    script::YI => {
      let Ok(value) = Tag::new(b"yi  ");
      value
    }

    script::NKO => {
      let Ok(value) = Tag::new(b"nko ");
      value
    }

    script::VAI => {
      let Ok(value) = Tag::new(b"vai ");
      value
    }

    _ => {
      let Ok(value) = Tag::from_u32(
        ({
          let Ok(explicit_value) = script.tag();
          explicit_value
        })
        .as_u32()
          | 0x2000_0000,
      );
      value
    }
  })
}

#[rustfmt::skip]
fn append_language(
  prefix: &[u8],
  languages: &mut ThreeTags,
) -> Result<(), Never> {
  let Ok(language) = Language::new(prefix);

  match language {
    Some(value) => tags_from_language(&value, languages),
    None => Ok(()),
  }
}

#[cfg(test)]
mod tests {
  #![allow(
    non_snake_case,
    reason = "the internal shaping engine retains HarfBuzz identifiers so the algorithms and Unicode tables can be compared"
  )]

  use super::*;
  use alloc::vec::Vec;

  #[must_use]
  fn new_tag_to_script(tag: Tag) -> Result<Option<Script>, Never> {
    let Ok(be_bytes) = tag.to_be_bytes();

    Ok(match &be_bytes {
      b"bng2" => Some(script::BENGALI),
      b"dev2" => Some(script::DEVANAGARI),
      b"gjr2" => Some(script::GUJARATI),
      b"gur2" => Some(script::GURMUKHI),
      b"knd2" => Some(script::KANNADA),
      b"mlm2" => Some(script::MALAYALAM),
      b"ory2" => Some(script::ORIYA),
      b"tml2" => Some(script::TAMIL),
      b"tel2" => Some(script::TELUGU),
      b"mym2" => Some(script::MYANMAR),
      _ => Some(script::UNKNOWN),
    })
  }

  #[must_use]
  fn old_tag_to_script(tag: Tag) -> Result<Option<Script>, Never> {
    match Equality::from(tag == Tag::default_script()) {
      Equality::Equal => return Ok(None),
      Equality::Unequal => {}
    }

    let Ok(mut bytes) = tag.to_be_bytes();

    match Equality::from(
      ({
        let [_, _, element, ..] = bytes;
        element
      }) == b' ',
    ) {
      Equality::Equal => {
        *{
          let [_, _, _explicit_part, ..] = &mut (bytes);
          _explicit_part
        } = {
          let [_, element, ..] = bytes;
          element
        };
      }
      Equality::Unequal => {}
    }

    match Equality::from(
      ({
        let [_, _, _, element, ..] = bytes;
        element
      }) == b' ',
    ) {
      Equality::Equal => {
        *{
          let [_, _, _, _explicit_part, ..] = &mut (bytes);
          _explicit_part
        } = {
          let [_, _, element, ..] = bytes;
          element
        };
      }
      Equality::Unequal => {}
    }

    *{
      let [_explicit_part, ..] = &mut (bytes);
      _explicit_part
    } = (*{
      let [element, ..] = &(bytes);
      element
    })
    .to_ascii_uppercase();

    Ok(Some(Script({
      let Ok(value) = Tag::new(&bytes);
      value
    })))
  }

  #[must_use]
  fn tag_to_script(tag: Tag) -> Result<Option<Script>, Never> {
    let Ok(bytes) = tag.to_be_bytes();

    let alternatives = match crate::explicit_answers::Alternatives::from(
      ({
        let [_, _, _, element, ..] = bytes;
        element
      }) == b'2',
    ) {
      crate::explicit_answers::Alternatives::Any => crate::explicit_answers::Alternatives::Any,
      crate::explicit_answers::Alternatives::None => crate::explicit_answers::Alternatives::from(
        ({
          let [_, _, _, element, ..] = bytes;
          element
        }) == b'3',
      ),
    };

    match alternatives {
      crate::explicit_answers::Alternatives::Any => {
        let mut tag2 = bytes;
        *{
          let [_, _, _, _explicit_part, ..] = &mut (tag2);
          _explicit_part
        } = b'2';
        return new_tag_to_script({
          let Ok(value) = Tag::new(&tag2);
          value
        });
      }
      crate::explicit_answers::Alternatives::None => {}
    }

    old_tag_to_script(tag)
  }

  fn test_simple_tags(tag: &str, script: Script) -> Result<(), Never> {
    let tag_2 = Tag::from_bytes_lossy(tag.as_bytes());

    let Ok((scripts, _)) = tags_from_script_and_language(Some(script), None);

    match Emptiness::from(scripts.is_empty()) {
      Emptiness::NonEmpty => {
        assert_eq!(Some(&tag_2), scripts.first());
      }
      Emptiness::Empty => {
        assert_eq!(tag_2, Tag::default_script());
      }
    }

    assert_eq!(
      ({
        let Ok(explicit_value) = tag_to_script(tag_2);
        explicit_value
      }),
      Some(script)
    );
    Ok(())
  }

  #[test]
  fn tag_to_uppercase() {
    let Ok(tag) = Tag::new(b"abcd");
    assert_eq!(
      tag.to_uppercase(),
      ({
        let Ok(value) = Tag::new(b"ABCD");
        value
      })
    );
    assert_eq!(
      ({
        let Ok(value) = Tag::new(b"abc ");
        value
      })
      .to_uppercase(),
      ({
        let Ok(value) = Tag::new(b"ABC ");
        value
      })
    );
    assert_eq!(
      ({
        let Ok(value) = Tag::new(b"ABCD");
        value
      })
      .to_uppercase(),
      ({
        let Ok(value) = Tag::new(b"ABCD");
        value
      })
    );
  }

  #[test]
  fn tag_to_lowercase() {
    let Ok(tag) = Tag::new(b"abcd");
    assert_eq!(
      tag.to_lowercase(),
      ({
        let Ok(value) = Tag::new(b"abcd");
        value
      })
    );
    assert_eq!(
      ({
        let Ok(value) = Tag::new(b"abc ");
        value
      })
      .to_lowercase(),
      ({
        let Ok(value) = Tag::new(b"abc ");
        value
      })
    );
    assert_eq!(
      ({
        let Ok(value) = Tag::new(b"ABCD");
        value
      })
      .to_lowercase(),
      ({
        let Ok(value) = Tag::new(b"abcd");
        value
      })
    );
  }

  #[test]
  fn script_degenerate() {
    let Ok(tag) = Tag::new(b"DFLT");
    assert_eq!(tag, Tag::default_script());

    let Ok(()) = test_simple_tags("kana", script::KATAKANA);

    let Ok((scripts, _)) = tags_from_script_and_language(Some(script::HIRAGANA), None);
    assert_eq!(
      scripts.as_slice(),
      &[({
        let Ok(value) = Tag::new(b"kana");
        value
      })]
    );

    assert_eq!(
      ({
        let Ok(explicit_value) = tag_to_script({
          let Ok(value) = Tag::new(b"be  ");
          value
        });
        explicit_value
      }),
      ({
        let Ok(explicit_value) = Script::from_iso15924_tag({
          let Ok(value) = Tag::new(b"Beee");
          value
        });
        explicit_value
      })
    );
  }

  #[test]
  fn script_simple() -> Result<(), &'static str> {
    let Ok(tag) = Tag::new(b"wWyZ");
    let Ok(script) = Script::from_iso15924_tag(tag);
    let Ok(()) = test_simple_tags(
      "wwyz",
      match script {
        Some(read_value) => read_value,
        None => {
          return Err(::core::concat!(
            ::core::file!(),
            ":",
            ::core::line!(),
            ": expected Some, found None"
          ));
        }
      },
    );

    let Ok(()) = test_simple_tags("zyyy", script::COMMON);
    let Ok(()) = test_simple_tags("zinh", script::INHERITED);
    let Ok(()) = test_simple_tags("zzzz", script::UNKNOWN);

    let Ok(()) = test_simple_tags("arab", script::ARABIC);
    let Ok(()) = test_simple_tags("copt", script::COPTIC);
    let Ok(()) = test_simple_tags("kana", script::KATAKANA);
    let Ok(()) = test_simple_tags("latn", script::LATIN);

    let Ok(()) = test_simple_tags("lao ", script::LAO);
    let Ok(()) = test_simple_tags("yi  ", script::YI);

    let Ok(()) = test_simple_tags("nko ", script::NKO);

    let Ok(()) = test_simple_tags("vai ", script::VAI);

    let Ok(()) = test_simple_tags("mtei", script::MEETEI_MAYEK);

    let Ok(()) = test_simple_tags("mand", script::MANDAIC);
    Ok(())
  }

  #[cfg_attr(
    dylint_lib = "explicit080_macro_budget",
    expect(
      explicit080_macro_budget,
      reason = "The 17 language cases share the script parsing and equality checks"
    )
  )]
  macro_rules! test_script_from_language {
    ($name:ident, $tag:expr, $lang:expr, $script:expr) => {
      #[test]
      fn $name() {
        let tag = Tag::from_bytes_lossy($tag.as_bytes());
        let Ok((scripts, _)) = tags_from_script_and_language(
          $script,
          {
            let Ok(language) = Language::new($lang);
            language
          }
          .as_ref(),
        );
        if !scripts.is_empty() {
          assert_eq!(scripts.as_slice(), &[tag]);
        }
      }
    };
  }

  test_script_from_language!(script_from_language_01, "", "", None);
  test_script_from_language!(script_from_language_02, "", "en", None);
  test_script_from_language!(script_from_language_03, "copt", "en", Some(script::COPTIC));
  test_script_from_language!(script_from_language_04, "", "x-hbsc", None);
  test_script_from_language!(
    script_from_language_05,
    "copt",
    "x-hbsc",
    Some(script::COPTIC)
  );
  test_script_from_language!(script_from_language_06, "abc ", "x-hbscabc", None);
  test_script_from_language!(script_from_language_07, "deva", "x-hbscdeva", None);
  test_script_from_language!(script_from_language_08, "dev2", "x-hbscdev2", None);
  test_script_from_language!(script_from_language_09, "dev3", "x-hbscdev3", None);
  test_script_from_language!(script_from_language_10, "copt", "x-hbotpap0-hbsccopt", None);
  test_script_from_language!(script_from_language_11, "", "en-x-hbsc", None);
  test_script_from_language!(
    script_from_language_12,
    "copt",
    "en-x-hbsc",
    Some(script::COPTIC)
  );
  test_script_from_language!(script_from_language_13, "abc ", "en-x-hbscabc", None);
  test_script_from_language!(script_from_language_14, "deva", "en-x-hbscdeva", None);
  test_script_from_language!(script_from_language_15, "dev2", "en-x-hbscdev2", None);
  test_script_from_language!(script_from_language_16, "dev3", "en-x-hbscdev3", None);
  test_script_from_language!(
    script_from_language_17,
    "copt",
    "en-x-hbotpap0-hbsccopt",
    None
  );

  #[test]
  fn script_indic() {
    fn check([tag1, tag2, tag3]: [&str; 3], script: Script) -> Result<(), Never> {
      let first_tag = Tag::from_bytes_lossy(tag1.as_bytes());
      let second_tag = Tag::from_bytes_lossy(tag2.as_bytes());
      let third_tag = Tag::from_bytes_lossy(tag3.as_bytes());

      let Ok((scripts, _)) = tags_from_script_and_language(Some(script), None);
      assert_eq!(scripts.as_slice(), &[first_tag, second_tag, third_tag]);
      assert_eq!(
        ({
          let Ok(explicit_value) = tag_to_script(first_tag);
          explicit_value
        }),
        Some(script)
      );
      assert_eq!(
        ({
          let Ok(explicit_value) = tag_to_script(second_tag);
          explicit_value
        }),
        Some(script)
      );
      assert_eq!(
        ({
          let Ok(explicit_value) = tag_to_script(third_tag);
          explicit_value
        }),
        Some(script)
      );
      Ok(())
    }

    let Ok(()) = check(["bng3", "bng2", "beng"], script::BENGALI);
    let Ok(()) = check(["dev3", "dev2", "deva"], script::DEVANAGARI);
    let Ok(()) = check(["gjr3", "gjr2", "gujr"], script::GUJARATI);
    let Ok(()) = check(["gur3", "gur2", "guru"], script::GURMUKHI);
    let Ok(()) = check(["knd3", "knd2", "knda"], script::KANNADA);
    let Ok(()) = check(["mlm3", "mlm2", "mlym"], script::MALAYALAM);
    let Ok(()) = check(["ory3", "ory2", "orya"], script::ORIYA);
    let Ok(()) = check(["tml3", "tml2", "taml"], script::TAMIL);
    let Ok(()) = check(["tel3", "tel2", "telu"], script::TELUGU);
  }

  #[cfg_attr(
    dylint_lib = "explicit080_macro_budget",
    expect(
      explicit080_macro_budget,
      reason = "Over 120 language cases share the same tag conversion and assertion"
    )
  )]
  macro_rules! test_tag_from_language {
    ($name:ident, $tag:expr, $lang:expr) => {
      #[test]
      fn $name() {
        let tag = Tag::from_bytes_lossy($tag.as_bytes());
        let Ok((_, languages)) = tags_from_script_and_language(
          None,
          {
            let Ok(language) = Language::new(&$lang.to_lowercase());
            language
          }
          .as_ref(),
        );
        match languages.first() {
          Some(first) => assert_eq!(*first, tag),
          None => {}
        }
      }
    };
  }

  test_tag_from_language!(tag_from_language_dflt, "dflt", "");
  test_tag_from_language!(tag_from_language_ALT, "ALT", "alt");
  test_tag_from_language!(tag_from_language_ARA, "ARA", "ar");
  test_tag_from_language!(tag_from_language_AZE, "AZE", "az");
  test_tag_from_language!(tag_from_language_az_ir, "AZE", "az-ir");
  test_tag_from_language!(tag_from_language_az_az, "AZE", "az-az");
  test_tag_from_language!(tag_from_language_ENG, "ENG", "en");
  test_tag_from_language!(tag_from_language_en_US, "ENG", "en_US");
  test_tag_from_language!(tag_from_language_CJA, "CJA", "cja");
  test_tag_from_language!(tag_from_language_CJM, "CJM", "cjm");
  test_tag_from_language!(tag_from_language_ENV, "EVN", "eve");
  test_tag_from_language!(tag_from_language_HAL, "HAL", "cfm");
  test_tag_from_language!(tag_from_language_flm, "HAL", "flm");
  test_tag_from_language!(tag_from_language_hy, "HYE0", "hy");
  test_tag_from_language!(tag_from_language_hyw, "HYE", "hyw");
  test_tag_from_language!(tag_from_language_bgr, "QIN", "bgr");
  test_tag_from_language!(tag_from_language_cbl, "QIN", "cbl");
  test_tag_from_language!(tag_from_language_cka, "QIN", "cka");
  test_tag_from_language!(tag_from_language_cmr, "QIN", "cmr");
  test_tag_from_language!(tag_from_language_cnb, "QIN", "cnb");
  test_tag_from_language!(tag_from_language_cnh, "QIN", "cnh");
  test_tag_from_language!(tag_from_language_cnk, "QIN", "cnk");
  test_tag_from_language!(tag_from_language_cnw, "QIN", "cnw");
  test_tag_from_language!(tag_from_language_csh, "QIN", "csh");
  test_tag_from_language!(tag_from_language_csy, "QIN", "csy");
  test_tag_from_language!(tag_from_language_ctd, "QIN", "ctd");
  test_tag_from_language!(tag_from_language_czt, "QIN", "czt");
  test_tag_from_language!(tag_from_language_dao, "QIN", "dao");
  test_tag_from_language!(tag_from_language_htl, "QIN", "hlt");
  test_tag_from_language!(tag_from_language_mrh, "QIN", "mrh");
  test_tag_from_language!(tag_from_language_pck, "QIN", "pck");
  test_tag_from_language!(tag_from_language_sez, "QIN", "sez");
  test_tag_from_language!(tag_from_language_tcp, "QIN", "tcp");
  test_tag_from_language!(tag_from_language_tcz, "QIN", "tcz");
  test_tag_from_language!(tag_from_language_yos, "QIN", "yos");
  test_tag_from_language!(tag_from_language_zom, "QIN", "zom");
  test_tag_from_language!(tag_from_language_FAR, "FAR", "fa");
  test_tag_from_language!(tag_from_language_fa_IR, "FAR", "fa_IR");
  test_tag_from_language!(tag_from_language_man, "MNK", "man");
  test_tag_from_language!(tag_from_language_SWA, "SWA", "aii");
  test_tag_from_language!(tag_from_language_SYR, "SYR", "syr");
  test_tag_from_language!(tag_from_language_amw, "SYR", "amw");
  test_tag_from_language!(tag_from_language_cld, "SYR", "cld");
  test_tag_from_language!(tag_from_language_syc, "SYR", "syc");
  test_tag_from_language!(tag_from_language_TUA, "TUA", "tru");
  test_tag_from_language!(tag_from_language_zh, "ZHS", "zh");
  test_tag_from_language!(tag_from_language_zh_cn, "ZHS", "zh-cn");
  test_tag_from_language!(tag_from_language_zh_sg, "ZHS", "zh-sg");
  test_tag_from_language!(tag_from_language_zh_mo, "ZHTM", "zh-mo");
  test_tag_from_language!(tag_from_language_zh_hant_mo, "ZHTM", "zh-hant-mo");
  test_tag_from_language!(tag_from_language_zh_hans_mo, "ZHS", "zh-hans-mo");
  test_tag_from_language!(tag_from_language_ZHH, "ZHH", "zh-HK");
  test_tag_from_language!(tag_from_language_zh_HanT_hK, "ZHH", "zH-HanT-hK");
  test_tag_from_language!(tag_from_language_zh_HanS_hK, "ZHS", "zH-HanS-hK");
  test_tag_from_language!(tag_from_language_zh_tw, "ZHT", "zh-tw");
  test_tag_from_language!(tag_from_language_ZHS, "ZHS", "zh-Hans");
  test_tag_from_language!(tag_from_language_ZHT, "ZHT", "zh-Hant");
  test_tag_from_language!(tag_from_language_zh_xx, "ZHS", "zh-xx");
  test_tag_from_language!(tag_from_language_zh_Hans_TW, "ZHS", "zh-Hans-TW");
  test_tag_from_language!(tag_from_language_yue, "ZHH", "yue");
  test_tag_from_language!(tag_from_language_yue_Hant, "ZHH", "yue-Hant");
  test_tag_from_language!(tag_from_language_yue_Hans, "ZHS", "yue-Hans");
  test_tag_from_language!(tag_from_language_ABC, "ABC", "abc");
  test_tag_from_language!(tag_from_language_ABCD, "ABCD", "x-hbotabcd");
  test_tag_from_language!(
    tag_from_language_asdf_asdf_wer_x_hbotabc_zxc,
    "ABC",
    "asdf-asdf-wer-x-hbotabc-zxc"
  );
  test_tag_from_language!(
    tag_from_language_asdf_asdf_wer_x_hbotabc,
    "ABC",
    "asdf-asdf-wer-x-hbotabc"
  );
  test_tag_from_language!(
    tag_from_language_asdf_asdf_wer_x_hbotabcd,
    "ABCD",
    "asdf-asdf-wer-x-hbotabcd"
  );
  test_tag_from_language!(
    tag_from_language_asdf_asdf_wer_x_hbot_zxc,
    "dflt",
    "asdf-asdf-wer-x-hbot-zxc"
  );
  test_tag_from_language!(tag_from_language_xy, "dflt", "xy");
  test_tag_from_language!(tag_from_language_xyz, "XYZ", "xyz");
  test_tag_from_language!(tag_from_language_xyz_qw, "XYZ", "xyz-qw");

  test_tag_from_language!(tag_from_language__fonipa, "IPPH", "-fonipa");

  test_tag_from_language!(tag_from_language_en_fonipax, "ENG", "en-fonipax");
  test_tag_from_language!(tag_from_language_en_x_fonipa, "ENG", "en-x-fonipa");
  test_tag_from_language!(tag_from_language_en_a_fonipa, "ENG", "en-a-fonipa");
  test_tag_from_language!(
    tag_from_language_en_a_qwe_b_fonipa,
    "ENG",
    "en-a-qwe-b-fonipa"
  );

  test_tag_from_language!(tag_from_language_en_fonipa, "IPPH", "en-fonipa");
  test_tag_from_language!(
    tag_from_language_en_fonipax_fonipa,
    "IPPH",
    "en-fonipax-fonipa"
  );
  test_tag_from_language!(
    tag_from_language_rm_ch_fonipa_sursilv_x_foobar,
    "IPPH",
    "rm-CH-fonipa-sursilv-x-foobar"
  );
  test_tag_from_language!(tag_from_language_IPPH, "IPPH", "und-fonipa");
  test_tag_from_language!(tag_from_language_zh_fonipa, "IPPH", "zh-fonipa");

  test_tag_from_language!(tag_from_language_en_fonnapa, "APPH", "en-fonnapa");
  test_tag_from_language!(tag_from_language_chr_fonnapa, "APPH", "chr-fonnapa");
  test_tag_from_language!(tag_from_language_APPH, "APPH", "und-fonnapa");

  test_tag_from_language!(tag_from_language_ka_geok, "KGE", "ka-Geok");
  test_tag_from_language!(tag_from_language_KGE, "KGE", "und-Geok");

  test_tag_from_language!(tag_from_language_IRT, "IRT", "ga-Latg");

  test_tag_from_language!(tag_from_language_MOL, "MOL", "ro-MD");

  test_tag_from_language!(tag_from_language_PGR, "PGR", "el-polyton");
  test_tag_from_language!(tag_from_language_el_CY_polyton, "PGR", "el-CY-polyton");

  test_tag_from_language!(tag_from_language_aii_Syre, "SYRE", "aii-Syre");
  test_tag_from_language!(tag_from_language_de_Syre, "SYRE", "de-Syre");
  test_tag_from_language!(tag_from_language_syr_Syre, "SYRE", "syr-Syre");
  test_tag_from_language!(tag_from_language_und_Syre, "SYRE", "und-Syre");

  test_tag_from_language!(tag_from_language_aii_Syrj, "SYRJ", "aii-Syrj");
  test_tag_from_language!(tag_from_language_de_Syrj, "SYRJ", "de-Syrj");
  test_tag_from_language!(tag_from_language_syr_Syrj, "SYRJ", "syr-Syrj");
  test_tag_from_language!(tag_from_language_SYRJ, "SYRJ", "und-Syrj");

  test_tag_from_language!(tag_from_language_aii_Syrn, "SYRN", "aii-Syrn");
  test_tag_from_language!(tag_from_language_de_Syrn, "SYRN", "de-Syrn");
  test_tag_from_language!(tag_from_language_syr_Syrn, "SYRN", "syr-Syrn");
  test_tag_from_language!(tag_from_language_SYRN, "SYRN", "und-Syrn");

  test_tag_from_language!(
    tag_from_language_fa_x_hbotabc_zxc,
    "ABC",
    "fa-x-hbotabc-zxc"
  );
  test_tag_from_language!(
    tag_from_language_fa_ir_x_hbotabc_zxc,
    "ABC",
    "fa-ir-x-hbotabc-zxc"
  );
  test_tag_from_language!(
    tag_from_language_zh_x_hbotabc_zxc,
    "ABC",
    "zh-x-hbotabc-zxc"
  );
  test_tag_from_language!(
    tag_from_language_zh_cn_x_hbotabc_zxc,
    "ABC",
    "zh-cn-x-hbotabc-zxc"
  );
  test_tag_from_language!(
    tag_from_language_zh_xy_x_hbotabc_zxc,
    "ABC",
    "zh-xy-x-hbotabc-zxc"
  );
  test_tag_from_language!(
    tag_from_language_xyz_xy_x_hbotabc_zxc,
    "ABC",
    "xyz-xy-x-hbotabc-zxc"
  );

  test_tag_from_language!(tag_from_language_ar_aao, "ARA", "ar-aao");
  test_tag_from_language!(tag_from_language_art_lojban, "JBO", "art-lojban");
  test_tag_from_language!(tag_from_language_kok_gom, "KOK", "kok-gom");
  test_tag_from_language!(tag_from_language_i_lux, "LTZ", "i-lux");
  test_tag_from_language!(tag_from_language_drh, "MNG", "drh");
  test_tag_from_language!(tag_from_language_ar_ary1, "MOR", "ar-ary");
  test_tag_from_language!(tag_from_language_ar_ary_DZ, "MOR", "ar-ary-DZ");
  test_tag_from_language!(tag_from_language_no_bok, "NOR", "no-bok");
  test_tag_from_language!(tag_from_language_no_nyn, "NYN", "no-nyn");
  test_tag_from_language!(tag_from_language_i_hak, "ZHS", "i-hak");
  test_tag_from_language!(tag_from_language_zh_guoyu, "ZHS", "zh-guoyu");
  test_tag_from_language!(tag_from_language_zh_min, "ZHS", "zh-min");
  test_tag_from_language!(tag_from_language_zh_min_nan, "ZHS", "zh-min-nan");
  test_tag_from_language!(tag_from_language_zh_xiang, "ZHS", "zh-xiang");

  test_tag_from_language!(tag_from_language_als, "SQI", "als");
  test_tag_from_language!(tag_from_language_far, "dflt", "far");

  test_tag_from_language!(tag_from_language_ar_001, "ARA", "ar-001");

  test_tag_from_language!(tag_from_language_invalid, "TRK", "tr@foo=bar");

  #[cfg_attr(
    dylint_lib = "explicit080_macro_budget",
    expect(
      explicit080_macro_budget,
      reason = "Eleven script and language cases share the same output arrays and tag assertions"
    )
  )]
  macro_rules! test_tags {
    ($name:ident, $script:expr, $lang:expr, $scripts:expr, $langs:expr) => {
      #[test]
      fn $name() {
        let Ok((scripts, languages)) = tags_from_script_and_language(
          $script,
          {
            let Ok(language) = Language::new($lang);
            language
          }
          .as_ref(),
        );

        let exp_scripts: Vec<Tag> = $scripts.iter().map(|v| Tag::from_bytes_lossy(*v)).collect();
        let exp_langs: Vec<Tag> = $langs.iter().map(|v| Tag::from_bytes_lossy(*v)).collect();

        assert_eq!(exp_scripts, scripts.as_slice());
        assert_eq!(exp_langs, languages.as_slice());
      }
    };
  }

  test_tags!(tag_full_en, None, "en", &[], &[b"ENG"]);
  test_tags!(
    tag_full_en_x_hbscdflt,
    None,
    "en-x-hbscdflt",
    &[b"DFLT"],
    &[b"ENG"]
  );
  test_tags!(
    tag_full_en_latin,
    Some(script::LATIN),
    "en",
    &[b"latn"],
    &[b"ENG"]
  );
  test_tags!(tag_full_und_fonnapa, None, "und-fonnapa", &[], &[b"APPH"]);
  test_tags!(tag_full_en_fonnapa, None, "en-fonnapa", &[], &[b"APPH"]);
  test_tags!(
    tag_full_x_hbot1234_hbsc5678,
    None,
    "x-hbot1234-hbsc5678",
    &[b"5678"],
    &[b"1234"]
  );
  test_tags!(
    tag_full_x_hbsc5678_hbot1234,
    None,
    "x-hbsc5678-hbot1234",
    &[b"5678"],
    &[b"1234"]
  );
  test_tags!(
    tag_full_ml,
    Some(script::MALAYALAM),
    "ml",
    &[b"mlm3", b"mlm2", b"mlym"],
    &[b"MAL", b"MLR"]
  );
  test_tags!(tag_full_zzj, None, "zzj", &[], &[b"ZHA"]);
  test_tags!(tag_full_xyz, None, "xyz", &[], &[b"XYZ"]);
  test_tags!(tag_full_xy, None, "xy", &[], &[]);
}
