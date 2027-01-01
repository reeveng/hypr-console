//! Which engine a question is asked of, and the address that asks it.
//!
//! The menu's search box narrows the list of applications. A line that narrows
//! it to nothing is a question, and this is where questions go.
//!
//! Decide locally before sending a question to the search provider. A web
//! address may include a port, a local host, or spaces in its path. Reject
//! malformed web addresses instead of searching for their contents.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV6};

use console_operating_system_atomic_writes::Effect;
use console_core_never::Never;
use console_core_schema::{Catalog, Identity, Schema, Text};
pub use console_device_preferences::LocalDefaults;
use console_device_preferences::{Preference, Store};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Known {
  pub called: &'static str,
  pub registration: Registration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
  BuiltIn,
  AddViaPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Engine {
  pub key: &'static str,
  pub says: &'static str,
  pub asks: &'static str,
  pub firefox: Known,
  pub librewolf: Known,
}

const DEFAULT: Engine = Engine {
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
};

pub const EVERY: [Engine; 3] = [
  DEFAULT,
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

pub const UNLESS_TOLD: &str = DEFAULT.key;

pub const SEARCH: Preference<Catalog<Engine>> = Preference {
  key: "search",
  fallback: &DEFAULT,
  schema: Catalog {
    entries: &EVERY,
    key: |engine| engine.key,
    label: |engine| engine.says,
  },
};

#[must_use = "read the registered search engine"]
pub fn current<SettingsStore: Store>() -> impl Effect<String, Never, SettingsStore> {
  SEARCH.current().map(|engine| engine.key.to_owned())
}

pub fn one(key: &str) -> Result<Option<&'static Engine>, Never> {
  SEARCH.schema.entry(key)
}

#[must_use = "persist a registered search engine"]
pub fn choose<SettingsStore: Store>(key: &str) -> impl Effect<(), Never, SettingsStore> {
  SEARCH.choose_encoded(key)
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scheme {
  Web,
  File,
  Reserved,
  Other,
}

struct InvalidScheme;

const SCHEME: Text<InvalidScheme> = Text(|name| {
  let mut letters = name.bytes();

  match letters.next() {
    Some(b'a'..=b'z' | b'A'..=b'Z') => {}
    None | Some(_) => return Err(InvalidScheme),
  }

  for byte in letters {
    match byte {
      b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'+' | b'-' | b'.' => {}
      _ => return Err(InvalidScheme),
    }
  }

  Ok(())
});

impl Scheme {
  #[doc = "Classify the part before the colon. Only the scheme is case-insensitive."]
  fn parse(name: &str) -> Result<Option<Self>, Never> {
    let checked = match SCHEME.validate_str(name) {
      Ok(valid) => valid,
      Err(InvalidScheme) => return Ok(None),
    };

    let class = match checked.len() {
      1..=10 => match checked.to_ascii_lowercase().as_str() {
        "http" | "https" => Self::Web,
        "file" => Self::File,
        "mailto" | "data" | "javascript" | "about" | "blob" | "tel" => Self::Reserved,
        _ => Self::Other,
      },
      _ => Self::Other,
    };
    Ok(Some(class))
  }

  #[doc = "Return the original suffix when the prefix names the expected scheme."]
  pub fn suffix(self, address: &str) -> Result<Option<&str>, Never> {
    let (name, rest) = match address.split_once(':') {
      Some(parts) => parts,
      None => return Ok(None),
    };
    let Ok(class) = Self::parse(name);
    Identity::SCHEMA.when_equivalent(&class, &Some(self), || rest)
  }
}

fn destination(input: &str) -> Result<Typed, Never> {
  let supplied = input.split_once("://").and_then(|(name, rest)| {
    let Ok(scheme) = Scheme::parse(name);
    scheme.map(|kind| (kind, rest))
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

fn explicit_site((scheme, rest): (Scheme, &str)) -> Result<Typed, Never> {
  let Ok(site) = authority(rest);
  Ok(match scheme {
    Scheme::File | Scheme::Reserved | Scheme::Other => Typed::Address,
    Scheme::Web => match (site, site.find(char::is_whitespace)) {
      ("", _) | (_, Some(_)) => Typed::Invalid,
      (_, None) => Typed::Address,
    },
  })
}

fn implicit_site(site: &str) -> Result<Typed, Never> {
  let scheme = site.split_once(':').and_then(|(name, _)| {
    let Ok(kind) = Scheme::parse(name);
    kind
  });

  match scheme {
    Some(Scheme::Web | Scheme::File | Scheme::Reserved) => return Ok(Typed::Invalid),
    Some(Scheme::Other) | None => {}
  }

  match site.rsplit_once('@') {
    Some((_, name)) => match site.find(char::is_whitespace) {
      Some(_) => Ok(Typed::Invalid),
      None => host_and_port(name),
    },
    None => host_and_port(site),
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

struct InvalidHost;

const SHORT_NAME: Text<InvalidHost> = Text(|name| {
  name.find(char::is_alphabetic).ok_or(InvalidHost)?;

  for letter in name.chars() {
    match letter {
      '-' => continue,
      _ => letter.is_alphanumeric().then_some(()).ok_or(InvalidHost)?,
    }
  }

  Ok(())
});

fn site_with_port((name, port): (&str, &str)) -> Result<Typed, Never> {
  let Ok(host) = a_host(name);

  match port.as_bytes().first() {
    Some(b'0'..=b'9') => match host {
      Typed::ASite => numbered_port(port),
      Typed::Address | Typed::Invalid | Typed::AQuestion => match SHORT_NAME.validate_str(name) {
        Ok(_) => numbered_port(port),
        Err(InvalidHost) => Ok(Typed::AQuestion),
      },
    },
    Some(_) | None => Ok(match host {
      Typed::ASite => Typed::Invalid,
      Typed::Address | Typed::Invalid | Typed::AQuestion => Typed::AQuestion,
    }),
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

const DOMAIN: Text<InvalidHost> = Text(|host| {
  let (_, last) = host.rsplit_once('.').ok_or(InvalidHost)?;

  match last.as_bytes() {
    [] | [_] => return Err(InvalidHost),
    _ => {}
  }

  for letter in last.chars() {
    letter.is_alphabetic().then_some(()).ok_or(InvalidHost)?;
  }

  for label in host.split('.') {
    match (label, label.find(char::is_whitespace)) {
      ("", _) | (_, Some(_)) => return Err(InvalidHost),
      (_, None) => {}
    }
  }

  Ok(())
});

fn domain(host: &str) -> Result<Typed, Never> {
  Ok(match DOMAIN.validate_str(host) {
    Ok(_) => Typed::ASite,
    Err(InvalidHost) => match host
      .eq_ignore_ascii_case("localhost")
      .then_some(Typed::ASite)
    {
      Some(local) => local,
      None => Typed::AQuestion,
    },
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

  #[test]
  fn every_registered_engine_round_trips() {
    for engine in &EVERY {
      assert_eq!(
        console_core_schema::laws::round_trip(&SEARCH.schema, &engine),
        Ok(())
      );
    }
  }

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
  fn schemes_are_case_insensitive_and_unknown_protocols_keep_their_spelling() {
    for (input, expected) in [
      ("hTtPS", Some(Scheme::Web)),
      ("FiLe", Some(Scheme::File)),
      ("JaVaScRiPt", Some(Scheme::Reserved)),
      ("git+ssh", Some(Scheme::Other)),
      ("x.-9", Some(Scheme::Other)),
      ("", None),
      ("9ftp", None),
      ("not a scheme", None),
      ("file/path", None),
    ] {
      assert_eq!(Scheme::parse(input), Ok(expected));
    }

    let custom = "Git+SSH://machine/Path";
    assert_eq!(address(custom, &DEFAULT), Ok(Some(custom.to_owned())));
    assert_eq!(address("HtTpS://two words/key", &DEFAULT), Ok(None));
    assert_eq!(address("FiLe:/private/file", &DEFAULT), Ok(None));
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
    assert!(matches!(one(UNLESS_TOLD), Ok(Some(_))));
    assert_eq!(one("askjeeves"), Ok(None));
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
