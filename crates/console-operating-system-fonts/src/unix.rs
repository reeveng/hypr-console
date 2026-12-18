use console_core_never::Never;
use console_core_writing_scripts::Script;

pub const fn common() -> Result<&'static [&'static str], Never> {
  Ok(&[
    "Noto Sans",
    "DejaVu Sans",
    "FreeSans",
    "Noto Sans Mono",
    "DejaVu Sans Mono",
    "FreeMono",
    "Noto Sans Symbols",
    "Noto Sans Symbols2",
    "Noto Color Emoji",
  ])
}

pub const fn forbidden() -> Result<&'static [&'static str], Never> {
  Ok(&[])
}

fn han_unification(locale: &str) -> Result<&'static [&'static str], Never> {
  Ok(match locale {
    "ja" => &["Noto Sans CJK JP"],
    "ko" => &["Noto Sans CJK KR"],
    "zh-HK" => &["Noto Sans CJK HK"],
    "zh-TW" => &["Noto Sans CJK TC"],
    _ => &["Noto Sans CJK SC"],
  })
}

const SCRIPT_FONTS: &[(Script, &[&str])] = &[
  (
    Script::Adlam,
    &["Noto Sans Adlam", "Noto Sans Adlam Unjoined"],
  ),
  (Script::Arabic, &["Noto Sans Arabic"]),
  (Script::Armenian, &["Noto Sans Armenian"]),
  (Script::Bengali, &["Noto Sans Bengali"]),
  (Script::Braille, &["FreeMono"]),
  (Script::Buhid, &["Noto Sans Buhid"]),
  (Script::Chakma, &["Noto Sans Chakma"]),
  (Script::Cherokee, &["Noto Sans Cherokee"]),
  (Script::Deseret, &["Noto Sans Deseret"]),
  (Script::Devanagari, &["Noto Sans Devanagari"]),
  (Script::Ethiopic, &["Noto Sans Ethiopic"]),
  (Script::Georgian, &["Noto Sans Georgian"]),
  (Script::Gothic, &["Noto Sans Gothic"]),
  (Script::Grantha, &["Noto Sans Grantha"]),
  (Script::Gujarati, &["Noto Sans Gujarati"]),
  (Script::Gurmukhi, &["Noto Sans Gurmukhi"]),
  (Script::Hanunoo, &["Noto Sans Hanunoo"]),
  (Script::Hebrew, &["Noto Sans Hebrew"]),
  (Script::Javanese, &["Noto Sans Javanese"]),
  (Script::Kannada, &["Noto Sans Kannada"]),
  (Script::Khmer, &["Noto Sans Khmer"]),
  (Script::Lao, &["Noto Sans Lao"]),
  (Script::Malayalam, &["Noto Sans Malayalam"]),
  (Script::Mongolian, &["Noto Sans Mongolian"]),
  (Script::Myanmar, &["Noto Sans Myanmar"]),
  (Script::Oriya, &["Noto Sans Oriya"]),
  (Script::Runic, &["Noto Sans Runic"]),
  (Script::Sinhala, &["Noto Sans Sinhala"]),
  (Script::Syriac, &["Noto Sans Syriac"]),
  (Script::Tagalog, &["Noto Sans Tagalog"]),
  (Script::Tagbanwa, &["Noto Sans Tagbanwa"]),
  (Script::Tai_Le, &["Noto Sans Tai Le"]),
  (Script::Tai_Tham, &["Noto Sans Tai Tham"]),
  (Script::Tai_Viet, &["Noto Sans Tai Viet"]),
  (Script::Tamil, &["Noto Sans Tamil"]),
  (Script::Telugu, &["Noto Sans Telugu"]),
  (Script::Thaana, &["Noto Sans Thaana"]),
  (Script::Thai, &["Noto Sans Thai"]),
  (Script::Tibetan, &["Noto Serif Tibetan"]),
  (Script::Tifinagh, &["Noto Sans Tifinagh"]),
  (Script::Vai, &["Noto Sans Vai"]),
  (Script::Yi, &["Noto Sans Yi", "Noto Sans CJK SC"]),
];

pub fn for_script(script: Script, locale: &str) -> Result<&'static [&'static str], Never> {
  super::mapped_fallback(
    script,
    locale,
    &[Script::Han, Script::Bopomofo],
    han_unification,
    SCRIPT_FONTS,
  )
}
