//! An OPDS feed, which is how both libraries answer a search.
//!
//! Gutenberg and Standard Ebooks each had a curl line and a walk over the
//! feed's tags of their own, and the two differed in one tag: Gutenberg says
//! who wrote a book in the entry's `content`, Standard Ebooks in the author's
//! `name`. The feed is read here and the difference is a `Byline`. What an
//! entry becomes -- which of them is a book, and at what address -- is still
//! each library's own.

use console_core_markup_tokens::Token;

use console_device_external_programs::Program;
use console_core_never::Never;

use crate::looking::{Found, MANY};

pub const PATIENCE: &str = "20";

const THUMBNAIL: &str = "http://opds-spec.org/image/thumbnail";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feed(pub &'static str);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Byline {
  Content,
  Name,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
  pub identifier: String,
  pub title: String,
  pub by: String,
  pub picture: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
  Identifier,
  Title,
  Author,
  Elsewhere,
}

pub fn search(Feed(at): Feed, asked: &str) -> Result<Vec<String>, Never> {
  let Ok(curl) = Program::Curl.name();

  Ok(vec![
    curl.to_string(),
    "--silent".to_string(),
    "--show-error".to_string(),
    "--fail".to_string(),
    "--location".to_string(),
    "--max-time".to_string(),
    PATIENCE.to_string(),
    "--get".to_string(),
    "--data-urlencode".to_string(),
    format!("query={}", asked.trim()),
    "--".to_string(),
    at.to_string(),
  ])
}

fn tag(name: &str, byline: Byline) -> Result<Field, Never> {
  Ok(match (name, byline) {
    ("id", _) => Field::Identifier,
    ("title", _) => Field::Title,
    ("content", Byline::Content) | ("name", Byline::Name) => Field::Author,
    (_, Byline::Content | Byline::Name) => Field::Elsewhere,
  })
}

pub fn found_in(
  text: &str,
  byline: Byline,
  book: fn(Entry) -> Result<Option<Found>, Never>,
) -> Result<Vec<Found>, Never> {
  let Ok(tokens) = console_core_markup_tokens::tokenize(text);
  let Ok(many) = console_core_number_conversion::index(MANY);
  let mut found: Vec<Found> = Vec::new();
  let mut reader = Reader {
    byline,
    entry: None,
    field: Field::Elsewhere,
  };

  for token in tokens {
    let Ok(completed) = reader.consume(token);

    match completed {
      Some(entry) => {
        let Ok(one) = book(entry);
        found.extend(one);
      }
      None => {}
    }
  }

  found.truncate(many);
  Ok(found)
}

struct Reader {
  byline: Byline,
  entry: Option<Entry>,
  field: Field,
}

impl Reader {
  fn consume(&mut self, token: Token) -> Result<Option<Entry>, Never> {
    match token {
      Token::StartTag { name, attributes } => {
        let Ok(()) = self.start(&name, &attributes);
      }
      Token::EndTag { name } => {
        self.field = Field::Elsewhere;

        match name.as_str() {
          "entry" => return Ok(self.entry.take()),
          _ => {}
        }
      }
      Token::Text(words) => {
        let Ok(()) = self.append(words.trim());
      }
    }

    Ok(None)
  }

  fn append(&mut self, text: &str) -> Result<(), Never> {
    match (&mut self.entry, self.field) {
      (Some(open), Field::Identifier) => open.identifier.push_str(text),
      (Some(open), Field::Title) => open.title.push_str(text),
      (Some(open), Field::Author) => open.by.push_str(text),
      (Some(_), Field::Elsewhere) | (None, _) => {}
    }

    Ok(())
  }

  fn start(&mut self, name: &str, attributes: &[(String, String)]) -> Result<(), Never> {
    self.field = match name {
      "entry" => {
        self.entry = Some(Entry::default());
        Field::Elsewhere
      }
      "link" => {
        let Ok(()) = picture_link(self.entry.as_mut(), attributes);
        Field::Elsewhere
      }
      other => {
        let Ok(field) = tag(other, self.byline);
        field
      }
    };
    Ok(())
  }
}

fn picture_link(entry: Option<&mut Entry>, attributes: &[(String, String)]) -> Result<(), Never> {
  let Ok(rel) = console_core_markup_tokens::attribute(attributes, "rel");
  let Ok(href) = console_core_markup_tokens::attribute(attributes, "href");

  match (entry, rel, href) {
    (Some(open), Some(THUMBNAIL), Some(url)) => open.picture = url.to_string(),
    (Some(_) | None, _, _) => {}
  }

  Ok(())
}
