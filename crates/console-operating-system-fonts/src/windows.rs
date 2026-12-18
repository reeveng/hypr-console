use console_core_never::Never;
use console_core_writing_scripts::Script;

pub const fn common() -> Result<&'static [&'static str], Never> {
  Ok(&[
    "Segoe UI",
    "Segoe UI Emoji",
    "Segoe UI Symbol",
    "Segoe UI Historic",
  ])
}

pub const fn forbidden() -> Result<&'static [&'static str], Never> {
  Ok(&[])
}

fn han_unification(locale: &str) -> Result<&'static [&'static str], Never> {
  Ok(match locale {
    "ja" => &["Yu Gothic"],

    "ko" => &["Malgun Gothic"],

    "zh-HK" => &["MingLiU_HKSCS"],

    "zh-TW" => &["Microsoft JhengHei UI"],

    _ => &["Microsoft YaHei UI"],
  })
}

pub fn for_script(script: Script, locale: &str) -> Result<&'static [&'static str], Never> {
  Ok(match script {
    Script::Adlam => &["Ebrima"],
    Script::Bengali => &["Nirmala UI"],
    Script::Canadian_Aboriginal => &["Gadugi"],
    Script::Chakma => &["Nirmala UI"],
    Script::Cherokee => &["Gadugi"],
    Script::Devanagari => &["Nirmala UI"],
    Script::Ethiopic => &["Ebrima"],
    Script::Gujarati => &["Nirmala UI"],
    Script::Gurmukhi => &["Nirmala UI"],
    Script::Han => return han_unification(locale),
    Script::Hangul => return han_unification("ko"),
    Script::Hiragana | Script::Katakana => return han_unification("ja"),
    Script::Javanese => &["Javanese Text"],
    Script::Kannada => &["Nirmala UI"],
    Script::Khmer => &["Leelawadee UI"],
    Script::Lao => &["Leelawadee UI"],
    Script::Malayalam => &["Nirmala UI"],
    Script::Mongolian => &["Mongolian Baiti"],
    Script::Myanmar => &["Myanmar Text"],
    Script::Oriya => &["Nirmala UI"],
    Script::Sinhala => &["Nirmala UI"],
    Script::Tamil => &["Nirmala UI"],
    Script::Telugu => &["Nirmala UI"],
    Script::Thaana => &["MV Boli"],
    Script::Thai => &["Leelawadee UI"],
    Script::Tibetan => &["Microsoft Himalaya"],
    Script::Tifinagh => &["Ebrima"],
    Script::Vai => &["Ebrima"],
    Script::Yi => &["Microsoft Yi Baiti"],
    _ => &[],
  })
}
