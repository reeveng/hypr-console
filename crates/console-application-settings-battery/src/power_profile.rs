//! The power profiles shared by Battery settings and the keyboard shortcut.

use console_core_iteration::reject::*;
use console_core_localization::{LocalLocale, text};
use console_core_never::Never;
use console_core_schema::{Codec, Unknown};
use console_core_words::Words;

use console_application_settings_controls::words::Word;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
#[schema(written)]
pub enum Profile {
  #[words(written = "power-saver")]
  Saving,
  #[words(written = "balanced")]
  Balanced,
  #[words(written = "performance")]
  Fast,
}

impl Profile {
  pub(crate) fn known(name: &str) -> Result<Option<Self>, Never> {
    Ok(match Self::SCHEMA.decode(name) {
      Ok(mode) => Some(mode),
      Err(Unknown::Encoding | Unknown::Value) => None,
    })
  }

  pub fn label(self) -> Result<String, Never> {
    LocalLocale::run(text(&match self {
      Self::Saving => Word::LowPower,
      Self::Balanced => Word::Automatic,
      Self::Fast => Word::HighPower,
    }))
  }

  pub fn next(list: &str) -> Result<Option<Self>, Never> {
    let mut available = Self::VARIANTS.iter().copied().reject(|profile| {
      let Ok(name) = profile.written();

      !list.lines().any(|line| {
        let Ok(parsed) = profile_name(line);

        parsed == Some(name)
      })
    });
    let first = available.next();
    let current = list.lines().find_map(|line| {
      let heading = line.trim_start().strip_prefix('*')?;
      let Ok(parsed) = profile_name(heading);

      parsed
    });
    let next = first
      .into_iter()
      .chain(available)
      .skip_while(|profile| {
        let Ok(name) = profile.written();

        Some(name) != current
      })
      .nth(1);

    Ok(next.or(first))
  }
}

fn profile_name(line: &str) -> Result<Option<&str>, Never> {
  Ok(line.trim().trim_start_matches('*').trim().strip_suffix(':'))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_shortcut_cycles_only_available_profiles() {
    assert_eq!(
      Profile::next("  performance:\n* balanced:\n  power-saver:\n"),
      Ok(Some(Profile::Fast))
    );
    assert_eq!(
      Profile::next("* performance:\n  balanced:\n  power-saver:\n"),
      Ok(Some(Profile::Saving))
    );
    assert_eq!(
      Profile::next("* balanced:\n  power-saver:\n"),
      Ok(Some(Profile::Saving))
    );
  }
}
