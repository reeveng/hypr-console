//! The font families available by default on each desktop.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(all(unix, not(target_os = "android")))]
use console_core_never::Never;
#[cfg(all(unix, not(target_os = "android")))]
use console_core_writing_scripts::Script;

#[cfg(not(any(all(unix, not(target_os = "android")), target_os = "windows")))]
#[path = "other.rs"]
mod platform;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;

#[cfg(all(unix, not(any(target_os = "android", target_os = "macos"))))]
#[path = "unix.rs"]
mod platform;

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

#[cfg(all(unix, not(target_os = "android")))]
fn mapped_fallback(
  script: Script,
  locale: &str,
  unified: &[Script],
  han: fn(&str) -> Result<&'static [&'static str], Never>,
  fonts: &[(Script, &'static [&'static str])],
) -> Result<&'static [&'static str], Never> {
  match (Membership::from(unified.contains(&script)), script) {
    (Membership::Included, _) => han(locale),
    (Membership::Excluded, Script::Hangul) => han("ko"),
    (Membership::Excluded, Script::Hiragana | Script::Katakana) => han("ja"),
    (Membership::Excluded, _) => Ok(
      match fonts.iter().find(|(named, _fonts)| *named == script) {
        Some((_named, families)) => families,
        None => &[],
      },
    ),
  }
}

pub use platform::{common, for_script, forbidden};

#[cfg(all(unix, not(target_os = "android")))]
enum Membership {
  Included,
  Excluded,
}

#[cfg(all(unix, not(target_os = "android")))]
impl ::core::convert::From<bool> for Membership {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}
