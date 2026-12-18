use console_core_never::Never;
use console_core_writing_scripts::Script;

pub const fn common() -> Result<&'static [&'static str], Never> {
  Ok(&[
    ".SF NS",
    "Menlo",
    "Apple Color Emoji",
    "Geneva",
    "Arial Unicode MS",
  ])
}

pub const fn forbidden() -> Result<&'static [&'static str], Never> {
  Ok(&[".LastResort"])
}

fn han_unification(locale: &str) -> Result<&'static [&'static str], Never> {
  Ok(match locale {
    "ja" => &["Hiragino Sans"],

    "ko" => &["Apple SD Gothic Neo"],

    "zh-HK" => &["PingFang HK"],

    "zh-TW" => &["PingFang TC"],

    _ => &["PingFang SC"],
  })
}

const SCRIPT_FONTS: &[(Script, &[&str])] = &[
  (Script::Adlam, &["Noto Sans Adlam"]),
  (Script::Arabic, &["Geeza Pro"]),
  (Script::Armenian, &["Noto Sans Armenian"]),
  (Script::Bengali, &["Bangla Sangam MN"]),
  (Script::Buhid, &["Noto Sans Buhid"]),
  (Script::Canadian_Aboriginal, &["Euphemia UCAS"]),
  (Script::Chakma, &["Noto Sans Chakma"]),
  (Script::Devanagari, &["Devanagari Sangam MN"]),
  (Script::Ethiopic, &["Kefa"]),
  (Script::Gothic, &["Noto Sans Gothic"]),
  (Script::Grantha, &["Grantha Sangam MN"]),
  (Script::Gujarati, &["Gujarati Sangam MN"]),
  (Script::Gurmukhi, &["Gurmukhi Sangam MN"]),
  (Script::Hanunoo, &["Noto Sans Hanunoo"]),
  (Script::Hebrew, &["Arial"]),
  (Script::Javanese, &["Noto Sans Javanese"]),
  (Script::Kannada, &["Noto Sans Kannada"]),
  (Script::Khmer, &["Khmer Sangam MN"]),
  (Script::Lao, &["Lao Sangam MN"]),
  (Script::Malayalam, &["Malayalam Sangam MN"]),
  (Script::Mongolian, &["Noto Sans Mongolian"]),
  (Script::Myanmar, &["Noto Sans Myanmar"]),
  (Script::Oriya, &["Noto Sans Oriya"]),
  (Script::Sinhala, &["Sinhala Sangam MN"]),
  (Script::Syriac, &["Noto Sans Syriac"]),
  (Script::Tagalog, &["Noto Sans Tagalog"]),
  (Script::Tagbanwa, &["Noto Sans Tagbanwa"]),
  (Script::Tai_Le, &["Noto Sans Tai Le"]),
  (Script::Tai_Tham, &["Noto Sans Tai Tham"]),
  (Script::Tai_Viet, &["Noto Sans Tai Viet"]),
  (Script::Tamil, &["InaiMathi"]),
  (Script::Telugu, &["Telugu Sangam MN"]),
  (Script::Thaana, &["Noto Sans Thaana"]),
  (Script::Thai, &["Ayuthaya"]),
  (Script::Tibetan, &["Kailasa"]),
  (Script::Tifinagh, &["Noto Sans Tifinagh"]),
  (Script::Vai, &["Noto Sans Vai"]),
  (Script::Yi, &["Noto Sans Yi", "PingFang SC"]),
];

pub fn for_script(script: Script, locale: &str) -> Result<&'static [&'static str], Never> {
  super::mapped_fallback(
    script,
    locale,
    &[Script::Han],
    han_unification,
    SCRIPT_FONTS,
  )
}
