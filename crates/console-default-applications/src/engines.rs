//! Which engine a question is asked of, and the address that asks it.
//!
//! The menu's search box narrows the list of applications. A line that narrows
//! it to nothing is a question, and this is where questions go.
//!
//! Decide locally before sending a question to the search provider. A web
//! address may include a port, a local host, or spaces in its path. Reject
//! malformed web addresses instead of searching for their contents.

use console_core_iteration::reject::*;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV6};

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
  let input = said.trim();
  let Ok(typed) = destination(input);
  Ok(match typed {
    Typed::Invalid => None,
    Typed::Address => Some(input.replace(' ', "%20")),
    Typed::ASite => Some(format!("https://{}", input.replace(' ', "%20"))),
    Typed::AQuestion => {
      let Ok(question) = encoded(input);
      let Ok(url) = engine.search_url(&question);
      Some(url)
    }
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Typed {
  Address,
  ASite,
  AQuestion,
  Invalid,
}

impl From<bool> for Typed {
  fn from(site: bool) -> Self {
    match site {
      true => Self::ASite,
      false => Self::AQuestion,
    }
  }
}

fn destination(input: &str) -> Result<Typed, Never> {
  let supplied = input
    .split_once("://")
    .reject(|(scheme, _)| !scheme.starts_with(|letter: char| letter.is_ascii_alphabetic()))
    .reject(|(scheme, _)| {
      !scheme
        .chars()
        .all(|letter| matches!(letter, 'a'..='z' | 'A'..='Z' | '0'..='9' | '+' | '-' | '.'))
    });

  match (input, supplied) {
    ("", _) => Ok(Typed::Invalid),
    (_, Some(parts)) => explicit_site(parts),
    (_, None) => {
      let Ok(site) = authority(input);
      implicit_site(site)
    }
  }
}

fn authority(rest: &str) -> Result<&str, Never> {
  Ok(match rest.split_once(['/', '?', '#']) {
    Some((site, _)) => site,
    None => rest,
  })
}

fn explicit_site((scheme, rest): (&str, &str)) -> Result<Typed, Never> {
  let Ok(site) = authority(rest);
  let web = ["https", "http"]
    .into_iter()
    .any(|candidate| scheme.eq_ignore_ascii_case(candidate));
  let malformed = site
    .as_bytes()
    .first()
    .is_none_or(|_| site.contains(char::is_whitespace));
  Ok(match (web, malformed) {
    (true, true) => Typed::Invalid,
    _ => Typed::Address,
  })
}

fn implicit_site(site: &str) -> Result<Typed, Never> {
  const RESERVED: &[&str] = &[
    "http",
    "https",
    "file",
    "mailto",
    "data",
    "javascript",
    "about",
    "blob",
    "tel",
  ];
  let scheme = site.split_once(':').map(|(name, _)| name);
  let protected =
    scheme.reject(|name| !RESERVED.iter().any(|key| key.eq_ignore_ascii_case(name)));

  match (
    protected,
    site.rsplit_once('@'),
    site.contains(char::is_whitespace),
  ) {
    (Some(_), _, _) | (None, Some(_), true) => Ok(Typed::Invalid),
    (None, Some((_, name)), false) => host_and_port(name),
    (None, None, _) => host_and_port(site),
  }
}

fn host_and_port(host: &str) -> Result<Typed, Never> {
  match host.strip_prefix('[') {
    Some(rest) => ipv6((host, rest)),
    None => match host.split_once(':') {
      Some(parts) => site_with_port(parts),
      None => a_host(host),
    },
  }
}

fn ipv6((host, rest): (&str, &str)) -> Result<Typed, Never> {
  let parsed = match rest.strip_suffix(']') {
    Some(literal) => literal.parse::<Ipv6Addr>().map(|_| ()),
    None => host.parse::<SocketAddrV6>().map(|_| ()),
  };
  Ok(match parsed {
    Ok(()) => Typed::ASite,
    Err(_bad_literal_or_port) => Typed::Invalid,
  })
}

fn site_with_port((name, port): (&str, &str)) -> Result<Typed, Never> {
  let Ok(host) = a_host(name);
  let short_name = name.contains(char::is_alphabetic)
    && name
      .chars()
      .all(|letter| letter.is_alphanumeric() || letter == '-');
  let numeric = port.starts_with(|digit: char| digit.is_ascii_digit());

  match (host, short_name, numeric) {
    (Typed::ASite, _, false) => Ok(Typed::Invalid),
    (Typed::ASite, _, true) | (_, true, true) => numbered_port(port),
    _ => Ok(Typed::AQuestion),
  }
}

fn numbered_port(port: &str) -> Result<Typed, Never> {
  Ok(match port.parse::<u16>() {
    Ok(_) => Typed::ASite,
    Err(_port_out_of_range) => Typed::Invalid,
  })
}

fn a_host(said: &str) -> Result<Typed, Never> {
  let host = match said.strip_suffix('.') {
    Some(absolute) => absolute,
    None => said,
  };

  match host.parse::<Ipv4Addr>() {
    Ok(_) => Ok(Typed::ASite),
    Err(_not_ipv4) => domain(host),
  }
}

fn domain(host: &str) -> Result<Typed, Never> {
  let named = host
    .rsplit_once('.')
    .reject(|(_, last)| last.len() <= 1)
    .reject(|(_, last)| !last.chars().all(char::is_alphabetic))
    .is_some_and(|_| {
      host.split('.').all(|label| {
        label
          .as_bytes()
          .first()
          .is_some_and(|_| !label.contains(char::is_whitespace))
      })
    });
  Ok(
    match host
      .eq_ignore_ascii_case("localhost")
      .then_some(Typed::ASite)
    {
      Some(local) => local,
      None => Typed::from(named),
    },
  )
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
  fn local_addresses_ports_and_paths_do_not_go_to_search() -> Result<(), Box<dyn Error>> {
    let engine = duck()?;

    for site in [
      "localhost",
      "localhost:3000/admin?token=private",
      "127.0.0.1:8080/path",
      "192.168.1.1",
      "intranet:8000/documents",
      "[::1]",
      "[2001:db8::1]:8080/a",
      "example.org:443/a?next=https://example.net",
      "example.org/path?next=https://example.net",
    ] {
      assert_eq!(address(site, engine), Ok(Some(format!("https://{site}"))));
    }

    assert_eq!(
      address("http://localhost:3000/my file?key=a b", engine),
      Ok(Some("http://localhost:3000/my%20file?key=a%20b".to_owned()))
    );

    for malformed in [
      "https://",
      "https:/private",
      "https://two words/key",
      "localhost:99999/token",
      "intranet:99999/admin",
      "mailto:person@example.org?subject=private",
      "file:/private/file",
    ] {
      assert_eq!(address(malformed, engine), Ok(None));
    }

    Ok(())
  }

  #[test]
  fn what_is_not_quite_an_address_is_a_question() -> Result<(), Box<dyn Error>> {
    let duck = duck()?;

    for said in [
      "3.14",
      "10:30",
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
