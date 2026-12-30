//! The font families available by default on each desktop.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(all(unix, not(target_os = "android")))]
use console_core_never::Never;
#[cfg(all(unix, not(target_os = "android")))]
use console_core_writing_scripts::Script;

#[cfg(feature = "directories")]
extern crate std;
#[cfg(feature = "directories")]
pub mod directories;

cfg_select! {
  target_os = "macos" => {
    #[path = "macos.rs"]
    mod platform;
  }
  windows => {
    #[path = "windows.rs"]
    mod platform;
  }
  all(unix, not(target_os = "android")) => {
    #[path = "unix.rs"]
    mod platform;
  }
  _ => {
    #[path = "other.rs"]
    mod platform;
  }
}

#[cfg(all(unix, not(target_os = "android")))]
fn mapped_fallback(
  script: Script,
  locale: &str,
  unified: &[Script],
  han: fn(&str) -> Result<&'static [&'static str], Never>,
  fonts: &[(Script, &'static [&'static str])],
) -> Result<&'static [&'static str], Never> {
  match unified
    .iter()
    .find(|candidate| **candidate == script)
    .map(|_| locale)
  {
    Some(language) => return han(language),
    None => {}
  }

  let overrides = [
    (Script::Hangul, "ko"),
    (Script::Hiragana, "ja"),
    (Script::Katakana, "ja"),
  ];

  match overrides.iter().find(|(named, _language)| *named == script) {
    Some((_named, language)) => han(language),
    None => Ok(
      fonts
        .iter()
        .find(|(named, _fonts)| *named == script)
        .map_or::<&'static [&'static str], _>(&[], |(_named, families)| *families),
    ),
  }
}

pub use platform::{common, for_script, forbidden};
