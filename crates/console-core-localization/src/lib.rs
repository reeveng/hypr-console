//! Everything a person reads on this screen, in the language they read.
//!
//! Two problems, one shape. The first is that the words were written in the
//! same voice as the comments around them -- *Stop before the battery does*,
//! *Nothing here answers to that* -- which is a good voice for someone reading
//! the source and the wrong one for someone holding the machine. The second is
//! that they were written in English, inline, in twenty-five crates, so there
//! was nowhere to put a second language even if someone wrote one.
//!
//! ## How to put words on the screen
//!
//! A crate that has anything to say keeps a `words` module with one enum in it:
//! every sentence that crate can put on the screen, named for what it means
//! rather than for what it says. `text` turns one into words.
//!
//! ```ignore
//! use console_core_localization::{LocalLocale, Localized, text};
//!
//! pub enum Word { NightColors, WarnWhenLow }
//!
//! impl Localized for Word {
//!     fn english(&self) -> String {
//!         match self {
//!             Word::NightColors => "Night colors".to_string(),
//!             Word::WarnWhenLow => "Warn me when the battery gets low".to_string(),
//!         }
//!     }
//! }
//! ```
//!
//! One enum per crate rather than one for the desktop, because a single list of
//! every sentence on the machine is a file no one can read and every crate has
//! to depend on. The crate that draws a thing is the crate that owns its words.
//!
//! ## What makes a second language possible
//!
//! `Language` and the `match` in `text`. Adding a language adds a variant there,
//! and then that `match` does not compile until `Localized` has a method for it --
//! and `Localized` does not compile until every enum in every crate has answered.
//! There is no way to add a language and quietly leave half the desktop in
//! English, and no way to add a sentence and quietly leave it untranslated.
//!
//! That is the whole mechanism. No catalogue to keep in step, no key that can
//! be misspelt into an empty string, no build step: the compiler is the thing
//! that says what is missing, which is the only checker anyone here has to
//! remember to run.
//!
//! ## Asked again every time
//!
//! What language someone reads was once read once and kept for the life of the
//! process, which is what a memo is and is the reason it went: the first
//! caller's answer becomes every later caller's, and a check meaning to press
//! the other language has nowhere to stand. Three environment reads cost less
//! than a row costs to draw, so the question is asked again at every `text`.
//!
//! ## The house style
//! Written for someone who has never read a manual and is not going to. It is
//! a handheld console: the person holding it may be five, or eighty, or reading
//! their third language.  **A row that does something says what it does.**
//! *Clear all*, *Forget*, *Convert* -- the verb, and what it happens to if the
//! row does not already sit under it.  **A row that shows a setting names the
//! setting, and its state stands beside it.** *Wi-Fi* with *Off* to the right,
//! never *Turn Wi-Fi on*: the label is what a person looks for and it has to
//! stay the same when they change the thing, or the row they just pressed is
//! not the row they are looking at. Everything worth copying is written that
//! way, and so is every switch here.  **Short.** A row is one line on a small
//! screen held at arm's length. If it does not fit, the sentence is wrong, not
//! the screen. A word for going ahead is one or two, and no longer.  **One act,
//! one word.** The menu row, the question it raises and the answer under it say
//! the same verb. *Delete* under *Throw this away?* was three surfaces and two
//! vocabularies for one press.  **Nothing stands for the thing already on the
//! screen.** A card titled with a device does not offer *Pair with Blue Keys*,
//! and a question that names what it is about does not answer *Put them back*.
//! **Ordinary words.** Nothing a person would not say out loud. No *dismiss*,
//! no *configuration*, no *authenticate*, no *unsupported*.  **Never clever.**
//! *It has gone* and *Nothing here answers to that* are writing. *Deleted* and
//! *Nothing matched that* are answers.  **Say what to do about it.** A message
//! that reports a problem and stops is a dead end. *There is no yt-dlp on this
//! machine* tells someone a word they have never seen; *This needs a program
//! the machine does not have yet* tells them what happened.  **No jargon and no
//! names of programs**, unless the person chose that program themselves.
//! `console-warm`, `nmcli`, `powerprofilesctl` and `polkit` are this desktop's
//! business, not theirs.  The part of that a machine can check is a test in
//! each crate that has words: `every_word_fits_a_row_and_names_no_program`,
//! `a_switch_names_the_thing_and_its_two_states_are_told_apart`, and
//! `the_word_for_going_ahead_is_short_and_stands_for_nothing`.

use console_core_arithmetic::WithinLimitsDivide;
use console_core_iteration::reject::*;
use console_core_time::Duration;

pub use console_core_effect::portable::Effect;
use console_core_never::Never;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Language {
  English,
}

pub trait Localized {
  fn english(&self) -> String;
}

pub trait LocaleEnvironment {
  fn setting(&mut self, name: &str) -> Result<Option<String>, Never>;
}

pub struct LocalLocale;

impl LocalLocale {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl LocaleEnvironment for LocalLocale {
  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    allow(
      explicit026_env_read_once,
      reason = "the locale provider owns locale environment settings"
    )
  )]
  fn setting(&mut self, name: &str) -> Result<Option<String>, Never> {
    Ok(match std::env::var(name) {
      Ok(value) => Some(value),
      Err(std::env::VarError::NotPresent | std::env::VarError::NotUnicode(_)) => None,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn text<Dependency: LocaleEnvironment>(
  what: &impl Localized,
) -> impl Effect<String, Never, Dependency> {
  move |environment: &mut Dependency| {
    let Ok(language) = language().run(environment);

    Ok(match language {
      Language::English => what.english(),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn language<Dependency: LocaleEnvironment>() -> impl Effect<Language, Never, Dependency> {
  |environment: &mut Dependency| {
    let Ok(asked) = locale_from_environment(environment);

    read(&asked)
  }
}

fn locale_from_environment(environment: &mut impl LocaleEnvironment) -> Result<String, Never> {
  for name in ["LC_ALL", "LC_MESSAGES", "LANG"] {
    let Ok(setting) = environment.setting(name);
    let said = match setting {
      Some(said) => said,
      None => continue,
    };

    match said.trim() {
      "" => continue,
      _nonempty => return Ok(said),
    }
  }

  Ok(String::new())
}

#[must_use = "this effect does nothing until it is run"]
pub fn locale<Dependency: LocaleEnvironment>() -> impl Effect<String, Never, Dependency> {
  |environment: &mut Dependency| {
    let mut candidates = Vec::with_capacity(4);

    for name in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
      let Ok(value) = environment.setting(name);
      candidates.extend(value);
    }

    locale_from_candidates(candidates.iter().map(String::as_str))
  }
}

fn locale_from_candidates<'a>(
  candidates: impl IntoIterator<Item = &'a str>,
) -> Result<String, Never> {
  for candidate in candidates {
    'preferred_locales: for preferred in candidate.split(':').reject(|part| part.is_empty()) {
      let Ok(locale) = locale_from_candidates_for_preferred(preferred);

      match locale.as_str() {
        "" => continue 'preferred_locales,
        _nonempty => return Ok(locale),
      }
    }
  }

  Ok(String::from("en-US"))
}

fn locale_from_candidates_for_preferred(preferred: &str) -> Result<String, Never> {
  Ok(
    preferred
      .chars()
      .take_while(|character| !matches!(character, '.' | '@'))
      .map(|character| match character {
        '_' => '-',
        other => other,
      })
      .collect::<String>(),
  )
}

pub fn read(_locale: &str) -> Result<Language, Never> {
  Ok(Language::English)
}

pub fn positional(elapsed: Duration) -> Result<String, Never> {
  let whole = elapsed.as_secs();
  let (hours, minutes, seconds) = (
    whole.within_limits_divide(3600),
    whole.within_limits_divide(60).wrapping_rem(60),
    whole.wrapping_rem(60),
  );

  Ok(match hours {
    0 => format!("{minutes}:{seconds:02}"),
    _ => format!("{hours}:{minutes:02}:{seconds:02}"),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  enum Word {
    Hello,
  }

  impl Localized for Word {
    fn english(&self) -> String {
      "Hello".to_string()
    }
  }

  #[test]
  fn words_come_out_in_the_language_of_the_machine() {
    assert_eq!(
      LocalLocale::run(text(&Word::Hello)),
      Ok("Hello".to_string())
    );
  }

  #[test]
  fn a_language_no_one_has_written_reads_as_english() {
    for locale in ["", "C", "C.UTF-8", "nl_BE.UTF-8", "ja_JP", "rubbish"] {
      assert_eq!(read(locale), Ok(Language::English), "{locale}");
    }
  }

  #[test]
  fn a_length_is_said_with_hours_only_where_there_are_hours() {
    for (seconds, said) in [
      (0, "0:00"),
      (9, "0:09"),
      (249, "4:09"),
      (3600, "1:00:00"),
      (3849, "1:04:09"),
    ] {
      assert_eq!(
        positional(Duration::from_secs(seconds)),
        Ok(said.to_string()),
        "{seconds}"
      );
    }
  }

  #[test]
  fn a_part_of_a_second_is_not_a_second() {
    assert_eq!(
      positional(Duration::from_millis(59_999)),
      Ok("0:59".to_string())
    );
  }

  #[test]
  fn the_country_and_the_encoding_are_not_part_of_the_answer() {
    assert_eq!(read("en_GB.UTF-8"), read("en_US"));
    assert_eq!(read("en"), read("en_IE.UTF-8@euro"));
  }

  #[test]
  fn font_locale_preserves_preference_order_and_normalizes_posix_names() {
    for (candidates, expected) in [
      (["ja_JP:zh_CN", "fr_FR", "de_DE", "en_US"], "ja-JP"),
      (["", "zh_TW.UTF-8@variant", "ja_JP", "en_US"], "zh-TW"),
      (["", "", "nl_BE.UTF-8", "en_US"], "nl-BE"),
      (["", "", "", "en-US"], "en-US"),
      (["", "", "", ""], "en-US"),
      (["C.UTF-8", "", "", ""], "C"),
    ] {
      assert_eq!(locale_from_candidates(candidates), Ok(expected.to_string()));
    }
  }
}
