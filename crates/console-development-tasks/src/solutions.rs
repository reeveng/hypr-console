//! Run `cargo x solutions list`, `search WORD` or `show TOPIC`.
//! The displayed Markdown is also rustdoc input. Test the examples with
//! `cargo test -p console-development-tasks --doc`.

const USAGE: &str = "usage: cargo x solutions list | search WORD | show TOPIC";

struct Topic {
  name: &'static str,
  body: &'static str,
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "A single list attaches each guide to its doctests and to the command index so the examples stay in sync."
  )
)]
macro_rules! guides {
  ($($module:ident => $name:literal),+ $(,)?) => {
    $(
      #[doc = include_str!(concat!("solutions/", $name, ".md"))]
      pub mod $module {}
    )+
    const TOPICS: &[Topic] = &[
      $(Topic { name: $name, body: include_str!(concat!("solutions/", $name, ".md")) }),+
    ];
  }
}

guides! {
  background_work => "background-work",
  cancellation => "cancellation",
  failed_observations => "failed-observations",
  message_storage => "message-storage",
  resource_lifetime => "resource-lifetime",
  tracing => "tracing",
  virtual_time => "virtual-time",
}

#[derive(Debug)]
pub enum LookupError {
  Usage,
  Unknown(String),
  MissingTitle(&'static str),
  NoMatches(String),
}

impl std::fmt::Display for LookupError {
  fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Usage => out.write_str(USAGE),
      Self::Unknown(name) => write!(out, "unknown topic {name}. Run cargo x solutions list"),
      Self::MissingTitle(name) => out.write_str(name),
      Self::NoMatches(query) => write!(out, "no solutions matching {query}"),
    }
  }
}

fn describe(topic: &Topic) -> Result<String, LookupError> {
  let title = topic
    .body
    .lines()
    .next()
    .ok_or(LookupError::MissingTitle(topic.name))?;
  Ok(format!(
    "{}  {}",
    topic.name,
    title.trim_start_matches("# ")
  ))
}

fn search(query: &str) -> Result<String, LookupError> {
  use console_core_iteration::Reject;
  let found = TOPICS
    .iter()
    .reject(|topic| {
      let fields = [topic.name, topic.body];
      !fields
        .iter()
        .any(|field| field.to_lowercase().contains(query))
    })
    .map(describe)
    .collect::<Result<Vec<_>, _>>()?;

  match found.as_slice() {
    [] => Err(LookupError::NoMatches(query.to_owned())),
    [_, ..] => Ok(found.join("\n")),
  }
}

fn show(name: &str) -> Result<String, LookupError> {
  TOPICS
    .iter()
    .find(|topic| topic.name == name)
    .map(|topic| topic.body.to_owned())
    .ok_or_else(|| LookupError::Unknown(name.to_owned()))
}

pub fn lookup(words: &[String]) -> Result<String, LookupError> {
  let mut args = words.iter().map(String::as_str);

  match (args.next(), args.next(), args.next()) {
    (Some("list"), None, None) => search(""),
    (Some("show"), Some(name), None) => show(name),
    (Some("search"), Some(word), None) => search_term(word),
    _ => Err(LookupError::Usage),
  }
}

fn search_term(word: &str) -> Result<String, LookupError> {
  match word.trim() {
    "" => Err(LookupError::Usage),
    term => search(&term.to_lowercase()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_listed_topic_has_a_runnable_example() -> Result<(), LookupError> {
    let list = lookup(&[String::from("list")])?;

    for topic in TOPICS {
      assert!(list.contains(topic.name));
      let shown = lookup(&[String::from("show"), String::from(topic.name)])?;
      assert_eq!(shown, topic.body);
      assert!(shown.contains("```rust"));
    }

    let results = lookup(&[String::from("search"), String::from("ReTrY")])?;
    assert!(results.contains("virtual-time"));
    Ok(())
  }

  #[test]
  fn invalid_requests_keep_their_failure_kind() {
    let show = String::from("show");
    let search = String::from("search");
    assert!(matches!(
      lookup(&[show, String::from("../")]),
      Err(LookupError::Unknown(_))
    ));
    assert!(matches!(
      lookup(&[search.clone(), String::from(" ")]),
      Err(LookupError::Usage)
    ));
    assert!(matches!(lookup(&[search]), Err(LookupError::Usage)));
  }
}
