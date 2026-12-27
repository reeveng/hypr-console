//! Run `cargo x solutions list`, `search WORD` or `show TOPIC`.
//! The displayed Markdown is also rustdoc input. Test the examples with
//! `cargo test -p console-development-tasks --doc`.

const USAGE: &str = "usage: cargo x solutions list | search WORD | show TOPIC";

struct Topic {
  name: &'static str,
  body: &'static str,
}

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

pub fn lookup(words: &[String]) -> Result<String, String> {
  let query = match words {
    [command] if command == "list" => String::new(),
    [command, name] if command == "show" => {
      return TOPICS
        .iter()
        .find(|topic| topic.name == name)
        .map(|topic| topic.body.to_owned())
        .ok_or_else(|| format!("unknown topic {name}. Run cargo x solutions list"));
    }
    [command, word] if command == "search" && !word.trim().is_empty() => {
      word.trim().to_lowercase()
    }
    _ => return Err(USAGE.to_owned()),
  };
  let mut matches = Vec::new();
  for topic in TOPICS {
    if topic.name.contains(&query) || topic.body.to_lowercase().contains(&query) {
      let title = topic
        .body
        .lines()
        .next()
        .ok_or_else(|| topic.name.to_owned())?;
      matches.push(format!(
        "{}  {}",
        topic.name,
        title.trim_start_matches("# ")
      ));
    }
  }
  match matches.as_slice() {
    [] => Err(format!("no solutions matching {query}")),
    _ => Ok(matches.join("\n")),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_listed_topic_has_a_runnable_example() -> Result<(), String> {
    let list = lookup(&["list".into()])?;
    assert_eq!(list.lines().count(), TOPICS.len());
    for topic in TOPICS {
      let shown = lookup(&["show".into(), topic.name.into()])?;
      assert_eq!(shown, topic.body);
      assert!(shown.contains("```rust"));
    }
    assert!(lookup(&["search".into(), "ReTrY".into()])?.contains("virtual-time"));
    assert!(lookup(&["show".into(), "../".into()]).is_err());
    assert!(lookup(&["search".into()]).is_err());
    Ok(())
  }
}
