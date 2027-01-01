//! A named TOML table as an alternate encoding of a map schema.
//! The inner schema owns validation, canonical spellings and equivalence.
//! Other tables remain opaque, including during partial updates.

#![forbid(unsafe_code)]

use console_core_never::Never;
use console_core_schema::{Codec, Equivalence, Schema, Text};
use std::collections::BTreeMap;
use toml::Spanned;
use toml::de::{DeTable, DeValue};

pub struct Toml<S> {
  pub table: &'static str,
  pub schema: S,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
  Document(String),
  Schema(E),
}

#[doc = "A single string can stand for a singleton list. An empty list remains distinct from an empty string."]
pub trait Field: Clone {
  fn parse(value: &DeValue<'_>) -> Option<Self>;

  fn render(&self) -> Result<String, Never>;
}

impl Field for String {
  fn parse(value: &DeValue<'_>) -> Option<Self> {
    value.as_str().map(str::to_owned)
  }

  fn render(&self) -> Result<String, Never> {
    quoted(self)
  }
}

impl Field for Vec<String> {
  fn parse(value: &DeValue<'_>) -> Option<Self> {
    match value.as_str() {
      Some(one) => Some(vec![one.to_owned()]),
      None => {
        let items = value.as_array()?;
        items
          .iter()
          .map(|item| String::parse(item.get_ref()))
          .collect()
      }
    }
  }

  fn render(&self) -> Result<String, Never> {
    match self.as_slice() {
      [one] => quoted(one),
      many => {
        let Ok(values) = many
          .iter()
          .map(|word| quoted(word))
          .collect::<Result<Vec<_>, Never>>();
        Ok(format!("[{}]", values.join(", ")))
      }
    }
  }
}

impl<S, V> Schema for Toml<S>
where
  S: Schema<Encoded = BTreeMap<String, V>>,
  V: Field + Clone,
{
  type Value = S::Value;
  type Encoded = str;
  type Description = S::Description;
  type Requirements = S::Requirements;
  type Error = Error<S::Error>;

  fn describe(&self) -> Result<Self::Description, Never> {
    self.schema.describe()
  }

  fn check(&self, value: &Self::Value) -> Result<(), Self::Error> {
    self.schema.check(value).map_err(Error::Schema)
  }

  fn equivalence_of_valid(&self, left: &S::Value, right: &S::Value) -> Result<Equivalence, Never>
  where
    S::Value: PartialEq,
  {
    self.schema.equivalence_of_valid(left, right)
  }

  fn read(&self, text: &str, context: &mut S::Requirements) -> Result<S::Value, Self::Error> {
    let root = DeTable::parse(text).map_err(|fault| Error::Document(fault.to_string()))?;
    let mut fields = BTreeMap::new();

    let table = self.fields(&root)?;

    for (key, value) in table.into_iter().flatten() {
      let name = key.get_ref().as_ref();
      let field = V::parse(value.get_ref())
        .ok_or_else(|| Error::Document(format!("invalid value for {}.{name}", self.table)))?;
      fields.insert(name.to_owned(), field);
    }

    self.schema.read(&fields, context).map_err(Error::Schema)
  }

  fn write(
    &self,
    value: &S::Value,
    context: &mut S::Requirements,
  ) -> Result<String, Self::Error> {
    let fields = self.schema.write(value, context).map_err(Error::Schema)?;
    let Ok(name) = toml_key(self.table);
    let mut text = format!("[{name}]\n");

    for (field, entry) in fields {
      let Ok(key) = toml_key(&field);
      let Ok(encoded) = entry.render();
      text.push_str(&format!("{key} = {encoded}\n"));
    }

    Ok(text)
  }
}

impl<S, V> Toml<S>
where
  S: Codec<Encoded = BTreeMap<String, V>>,
  V: Field + Clone,
{
  #[doc = "Replace only represented values and recheck the complete destination table."]
  pub fn merge(
    &self,
    local: &str,
    changes: &S::Value,
  ) -> Result<(String, S::Value), Error<S::Error>> {
    let fields = self.schema.encode(changes).map_err(Error::Schema)?;
    let root = DeTable::parse(local).map_err(|fault| Error::Document(fault.to_string()))?;
    let existing = self.fields(&root)?;
    let (mut text, added) = replace(local, existing, fields)?;

    match added.as_slice() {
      [] => {}
      _ => {
        let Ok(name) = toml_key(self.table);
        let Ok(()) = insert(&mut text, &name, root.get_ref().get(self.table), &added);
      }
    }

    let decoded = self.decode(&text)?;
    Ok((text, decoded))
  }
}

impl<S: Schema> Toml<S> {
  fn fields<'a, 'i>(
    &self,
    root: &'a Spanned<DeTable<'i>>,
  ) -> Result<Option<&'a DeTable<'i>>, Error<S::Error>> {
    match root.get_ref().get(self.table) {
      Some(section) => section
        .get_ref()
        .as_table()
        .map(Some)
        .ok_or_else(|| Error::Document(format!("expected a table for {}", self.table))),
      None => Ok(None),
    }
  }
}

fn replace<V: Field, E>(
  local: &str,
  existing: Option<&DeTable<'_>>,
  fields: BTreeMap<String, V>,
) -> Result<(String, Vec<String>), Error<E>> {
  let mut edits = Vec::new();
  let mut added = Vec::new();

  for (field, entry) in fields {
    let Ok(value) = entry.render();

    match existing.and_then(|table| table.get(field.as_str())) {
      Some(old) => {
        V::parse(old.get_ref())
          .ok_or_else(|| Error::Document(format!("invalid local field {field}")))?;
        edits.push((old, value));
      }
      None => {
        let Ok(key) = toml_key(&field);
        added.push(format!("{key} = {value}"));
      }
    }
  }

  let mut text = String::with_capacity(local.len());
  edits.sort_unstable_by_key(|(entry, _)| entry.span().start);
  let mut cursor = 0;

  for (entry, value) in edits {
    let bytes = local
      .get(cursor..entry.span().start)
      .ok_or_else(|| Error::Document("overlapping fields".to_owned()))?;
    text.push_str(bytes);
    text.push_str(&value);
    cursor = entry.span().end;
  }

  let rest = local
    .get(cursor..)
    .ok_or_else(|| Error::Document("invalid table span".to_owned()))?;
  text.push_str(rest);
  Ok((text, added))
}

fn insert(
  text: &mut String,
  name: &str,
  section: Option<&Spanned<DeValue<'_>>>,
  added: &[String],
) -> Result<(), Never> {
  let header = match section {
    Some(header) => header,
    None => {
      text.push_str(&format!("\n[{name}]\n{}\n", added.join("\n")));
      return Ok(());
    }
  };

  match text.as_bytes().get(header.span().start) {
    Some(b'[') => {
      let end = text
        .get(header.span().end..)
        .and_then(|rest| rest.find('\n'))
        .and_then(|offset| header.span().end.checked_add(offset))
        .map_or(text.len(), |at| at);
      text.insert_str(end, &format!("\n{}", added.join("\n")));
    }
    Some(b'{') => {
      let inside = header
        .span()
        .start
        .checked_add(1)
        .map_or(header.span().end, |at| at);
      let suffix = match header.get_ref().as_table().map(|table| table.len()) {
        Some(0) | None => "",
        Some(1..) => ", ",
      };
      text.insert_str(inside, &format!("{}{suffix}", added.join(", ")));
    }
    Some(_) | None => text.insert_str(
      0,
      &format!("{name}.{}\n", added.join(&format!("\n{name}."))),
    ),
  }

  Ok(())
}

fn quote_char(character: char, quoted: &mut String) -> Result<(), Never> {
  match character {
    '"' => quoted.push_str("\\\""),
    '\\' => quoted.push_str("\\\\"),
    '\u{0000}'..='\u{001f}' | '\u{007f}' => {
      quoted.push_str(&format!("\\u{:04X}", u32::from(character)));
    }
    letter => quoted.push(letter),
  }

  Ok(())
}

struct NeedsQuotes;

const BARE_KEY: Text<NeedsQuotes> = Text(|key| match key.len() {
  0 => Err(NeedsQuotes),
  1.. => key.bytes().try_for_each(|byte| match byte {
    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' => Ok(()),
    _ => Err(NeedsQuotes),
  }),
});

fn toml_key(key: &str) -> Result<String, Never> {
  match BARE_KEY.validate_str(key) {
    Ok(unquoted) => Ok(unquoted.to_owned()),
    Err(NeedsQuotes) => quoted(key),
  }
}

fn quoted(key: &str) -> Result<String, Never> {
  let mut quoted = String::from("\"");

  for character in key.chars() {
    let Ok(()) = quote_char(character, &mut quoted);
  }

  quoted.push('"');

  Ok(quoted)
}

#[cfg(test)]
mod tests;
