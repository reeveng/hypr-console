//! Which engine a question is asked of, and the address that asks it.
//!
//! The menu's search box narrows the list of applications. A line that narrows
//! it to nothing is a question, and this is where questions go.
//!
//! An address is opened and everything else is searched for. Told apart by
//! shape, because there is nothing to ask: a line with a space in it is not an
//! address, and one ending in a dot and letters is nothing else.

use console_core_atomic_writes::Effect;
use console_core_never::Never;
pub use console_defaults::LocalDefaults;
use console_defaults::Store;

pub struct Known {
  pub called: &'static str,
  pub registration: Registration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
  BuiltIn,
  AddViaPolicy,
}

pub struct Engine {
  pub key: &'static str,
  pub says: &'static str,
  pub asks: &'static str,
  pub firefox: Known,
  pub librewolf: Known,
}

pub const EVERY: [Engine; 3] = [
  Engine {
    key: "duckduckgo",
    says: "DuckDuckGo",
    asks: "https://duckduckgo.com/?q={}",
    firefox: Known {
      called: "DuckDuckGo",
      registration: Registration::BuiltIn,
    },
    librewolf: Known {
      called: "DuckDuckGo No-AI",
      registration: Registration::BuiltIn,
    },
  },
  Engine {
    key: "startpage",
    says: "Startpage",
    asks: "https://www.startpage.com/sp/search?query={}",
    firefox: Known {
      called: "Startpage",
      registration: Registration::AddViaPolicy,
    },
    librewolf: Known {
      called: "Startpage",
      registration: Registration::BuiltIn,
    },
  },
  Engine {
    key: "wikipedia",
    says: "Wikipedia",
    asks: "https://en.wikipedia.org/w/index.php?search={}",
    firefox: Known {
      called: "Wikipedia (en)",
      registration: Registration::BuiltIn,
    },
    librewolf: Known {
      called: "Wikipedia (en)",
      registration: Registration::BuiltIn,
    },
  },
];

impl Engine {
  pub fn search_url(&self, question: &str) -> Result<String, Never> {
    Ok(self.asks.replace("{}", question))
  }
}

pub const UNLESS_TOLD: &str = "duckduckgo";

#[must_use = "this effect does nothing until it is run"]
pub fn current<SettingsStore: Store>() -> impl Effect<String, Never, SettingsStore> {
  console_defaults::current_value(console_defaults::Choice {
    setting: "search",
    unless_told: UNLESS_TOLD,
    known: one,
  })
}

pub fn one(key: &str) -> Result<Option<&'static Engine>, Never> {
  Ok(EVERY.iter().find(|engine| engine.key == key))
}

#[must_use = "this effect does nothing until it is run"]
pub fn choose<SettingsStore: Store>(key: &str) -> impl Effect<(), Never, SettingsStore> {
  console_defaults::set(console_defaults::Setting {
    key: "search",
    value: key,
  })
}

pub fn address(said: &str, engine: &Engine) -> Result<Option<String>, Never> {
  let said_2 = said.trim();

  match said_2.len() {
    0 => return Ok(None),
    1.. => {}
  }

  let typed = a_site(said_2)?;

  Ok(Some(match typed {
    Typed::ASite => with_a_scheme(said_2)?,
    Typed::AQuestion => {
      let question = encoded(said_2)?;

      engine.search_url(&question)?
    }
  }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Typed {
  ASite,
  AQuestion,
}

impl From<bool> for Typed {
  fn from(site: bool) -> Self {
    match site {
      true => Self::ASite,
      false => Self::AQuestion,
    }
  }
}

fn a_site(said: &str) -> Result<Typed, Never> {
  let mut words = said.split_whitespace();

  match (words.next(), words.next()) {
    (Some(_), None) => {}
    (Some(_), Some(_)) | (None, None) | (None, Some(_)) => return Ok(Typed::AQuestion),
  }

  let before = match said.split(['/', '?', '#']).next() {
    Some(before) => before,
    None => said,
  };

  let host = a_host(before)?;

  Ok(Typed::from(said.contains("://") || host == Typed::ASite))
}

fn a_host(said: &str) -> Result<Typed, Never> {
  let labels: Vec<&str> = said.split('.').collect();

  let last = match labels.last() {
    Some(last) => last,
    None => return Ok(Typed::AQuestion),
  };

  let named = labels.len() > 1
    && labels.iter().all(|label| !label.is_empty())
    && last.len() > 1
    && last.chars().all(char::is_alphabetic);

  Ok(Typed::from(named))
}

enum Scheme {
  Supplied,
  DefaultHttps,
}

impl From<bool> for Scheme {
  fn from(supplied: bool) -> Self {
    match supplied {
      true => Self::Supplied,
      false => Self::DefaultHttps,
    }
  }
}

fn with_a_scheme(said: &str) -> Result<String, Never> {
  Ok(match Scheme::from(said.contains("://")) {
    Scheme::Supplied => said.to_string(),
    Scheme::DefaultHttps => format!("https://{said}"),
  })
}

fn encoded(said: &str) -> Result<String, Never> {
  Ok(
    said
      .bytes()
      .map(|byte| match byte {
        b'-' | b'.' | b'0'..=b'9' | b'A'..=b'Z' | b'_' | b'a'..=b'z' | b'~' => {
          char::from(byte).to_string()
        }
        _ => format!("%{byte:02X}"),
      })
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  fn duck() -> Result<&'static Engine, Box<dyn Error>> {
    let Ok(one) = one(UNLESS_TOLD);
    let engine = one.ok_or("the one used when nothing has been chosen")?;

    Ok(engine)
  }

  #[test]
  fn a_question_is_searched_for() -> Result<(), Box<dyn Error>> {
    let duck = duck()?;

    assert_eq!(
      address("how tall is a giraffe", duck),
      Ok(Some(
        "https://duckduckgo.com/?q=how%20tall%20is%20a%20giraffe".to_string()
      ))
    );

    Ok(())
  }

  #[test]
  fn a_question_that_is_not_letters_is_still_a_question() -> Result<(), Box<dyn Error>> {
    let duck = duck()?;

    assert_eq!(
      address("100% & up", duck),
      Ok(Some(
        "https://duckduckgo.com/?q=100%25%20%26%20up".to_string()
      ))
    );

    let Ok(asked) = address("caffè", duck);
    let caffe = asked.ok_or("something")?;

    assert!(
      caffe.ends_with("caff%C3%A8"),
      "its bytes, not its letters: {caffe}"
    );

    Ok(())
  }

  #[test]
  fn the_engine_chosen_is_the_one_asked() -> Result<(), Box<dyn Error>> {
    for (key, starts) in [
      ("startpage", "https://www.startpage.com/"),
      ("wikipedia", "https://en.wikipedia.org/"),
    ] {
      let Ok(known) = one(key);
      let engine = known.ok_or(key)?;
      let Ok(resolved) = address("beans", engine);
      let asked = resolved.ok_or("something")?;

      assert!(asked.starts_with(starts), "{key} asked {asked}");
    }

    Ok(())
  }

  #[test]
  fn an_address_is_opened_rather_than_searched_for() -> Result<(), Box<dyn Error>> {
    let duck = duck()?;

    assert_eq!(
      address("codincod.com", duck),
      Ok(Some("https://codincod.com".to_string()))
    );
    assert_eq!(
      address("codincod.com/puzzles?page=2", duck),
      Ok(Some("https://codincod.com/puzzles?page=2".to_string()))
    );

    Ok(())
  }

  #[test]
  fn an_address_that_says_its_own_scheme_keeps_it() -> Result<(), Box<dyn Error>> {
    let duck = duck()?;

    assert_eq!(
      address("http://192.168.1.1", duck),
      Ok(Some("http://192.168.1.1".to_string()))
    );

    Ok(())
  }

  #[test]
  fn what_is_not_quite_an_address_is_a_question() -> Result<(), Box<dyn Error>> {
    let duck = duck()?;

    for said in [
      "3.14",
      "st. peter",
      "hello world",
      "wofi",
      "a.b",
      "one..com",
    ] {
      let Ok(answered) = address(said, duck);
      let asked = answered.ok_or("something")?;
      let Ok(question) = encoded(said);
      let Ok(expected) = duck.search_url(&question);

      assert_eq!(asked, expected, "{said:?} was opened as a site: {asked}");
    }

    Ok(())
  }

  #[test]
  fn nothing_typed_means_nothing() -> Result<(), Box<dyn Error>> {
    let duck = duck()?;

    assert_eq!(address("", duck), Ok(None));
    assert_eq!(address("   ", duck), Ok(None));

    Ok(())
  }

  #[test]
  fn the_one_used_when_nothing_has_been_chosen_is_one_of_them() {
    assert_eq!(one(UNLESS_TOLD).map(|found| found.is_some()), Ok(true));
    assert_eq!(one("askjeeves").map(|found| found.is_none()), Ok(true));
  }

  #[test]
  fn every_engine_has_somewhere_to_put_the_question() {
    for engine in &EVERY {
      let Ok(asked) = engine.search_url("beans");

      assert!(
        engine.asks.contains("{}"),
        "{} has nowhere to put it",
        engine.says
      );
      assert!(!asked.contains("{}"), "{} kept it", engine.says);
    }
  }

  #[test]
  fn an_engine_a_browser_already_has_is_not_handed_to_it() -> Result<(), Box<dyn Error>> {
    let Ok(found) = one("duckduckgo");
    let duckduckgo = found.ok_or("duckduckgo")?;

    assert_eq!(duckduckgo.librewolf.registration, Registration::BuiltIn);
    assert_eq!(duckduckgo.librewolf.called, "DuckDuckGo No-AI");

    let Ok(found_2) = one("startpage");
    let startpage = found_2.ok_or("startpage")?;

    assert_eq!(startpage.firefox.registration, Registration::AddViaPolicy);

    Ok(())
  }

  #[test]
  fn every_engine_is_named_once_and_in_order() {
    let keys: Vec<&str> = EVERY.iter().map(|engine| engine.key).collect();
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(keys, sorted, "the engines are out of order or named twice");
  }
}
