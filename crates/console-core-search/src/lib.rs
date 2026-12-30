#![doc = include_str!("../README.md")]
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use console_core_never::Never;

pub trait Search {
  type Output;
  type Error;

  fn search(&self, text: &str) -> Result<Self::Output, Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
  Exact,
  Prefix,
  Contains,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WordRank {
  Whole,
  Start,
  Word,
  Anywhere,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Term(String);

impl Term {
  pub fn new(text: &str) -> Result<Self, Never> {
    Ok(Self(text.to_lowercase()))
  }
}

#[derive(Clone)]
pub struct Query(Term);

impl Query {
  pub fn new(text: &str) -> Result<Self, Never> {
    Term::new(text).map(Self)
  }

  pub fn rank(&self, term: &Term) -> Result<Option<Rank>, Never> {
    let Term(needle) = &self.0;
    Ok(match term.0.strip_prefix(needle) {
      Some("") => Some(Rank::Exact),
      Some(_) => Some(Rank::Prefix),
      None => term.0.find(needle).map(|_| Rank::Contains),
    })
  }

  pub fn matches(&self, term: &Term) -> Result<Match, Never> {
    let Term(needle) = &self.0;
    Ok(Match::from(term.0.contains(needle)))
  }

  pub fn matches_text(&self, text: &str) -> Result<Match, Never> {
    let Ok(term) = Term::new(text);
    self.matches(&term)
  }

  pub fn matches_any(&self, terms: &[Term]) -> Result<Match, Never> {
    for term in terms {
      let Ok(matched) = self.matches(term);

      match matched {
        Match::Found => return Ok(Match::Found),
        Match::Absent => {}
      }
    }

    Ok(Match::Absent)
  }

  pub fn word_rank(&self, term: &Term) -> Result<Option<WordRank>, Never> {
    let Term(needle) = &self.0;

    match needle.as_str() {
      "" => return Ok(None),
      _ => {}
    }

    match term.0.strip_prefix(needle) {
      Some("") => Ok(Some(WordRank::Whole)),
      Some(_) => Ok(Some(WordRank::Start)),
      None => term.inside(needle),
    }
  }

  pub fn first_field<'a, Field>(
    &self,
    fields: impl IntoIterator<Item = (Field, &'a [&'a str])>,
  ) -> Result<Option<(Field, WordRank)>, Never> {
    for (field, names) in fields {
      let Ok(best) = self.best_word(names);

      match best {
        Some(rank) => return Ok(Some((field, rank))),
        None => {}
      }
    }

    Ok(None)
  }

  fn best_word(&self, names: &[&str]) -> Result<Option<WordRank>, Never> {
    let mut best = None;

    for name in names {
      let Ok(term) = Term::new(name);
      let Ok(rank) = self.word_rank(&term);

      match rank {
        Some(WordRank::Whole) => return Ok(rank),
        Some(found) => best = Some(best.map_or(found, |current| found.min(current))),
        None => {}
      }
    }

    Ok(best)
  }

  pub fn best(&self, terms: &[Term]) -> Result<Option<Rank>, Never> {
    let mut best = None;

    for term in terms {
      let Ok(rank) = self.rank(term);

      match rank {
        Some(Rank::Exact) => return Ok(rank),
        Some(Rank::Prefix) => best = rank,
        Some(Rank::Contains) => best = best.or(rank),
        None => {}
      }
    }

    Ok(best)
  }
}

impl Term {
  fn inside(&self, needle: &str) -> Result<Option<WordRank>, Never> {
    let mut found = None;

    for (at, _) in self.0.match_indices(needle) {
      let preceding = self
        .0
        .get(..at)
        .and_then(|prefix| prefix.chars().next_back());

      match preceding.map(char::is_alphanumeric) {
        Some(false) => return Ok(Some(WordRank::Word)),
        Some(true) | None => found = Some(WordRank::Anywhere),
      }
    }

    Ok(found)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
  Found,
  Absent,
}

impl From<bool> for Match {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Found,
      false => Self::Absent,
    }
  }
}

pub struct Catalogue<T> {
  items: Vec<(T, Vec<Term>)>,
}

impl<T> Default for Catalogue<T> {
  fn default() -> Self {
    Self { items: Vec::new() }
  }
}

impl<T> Catalogue<T> {
  pub fn add(&mut self, item: T, names: impl IntoIterator<Item = Term>) -> Result<(), Never> {
    self.items.push((item, names.into_iter().collect()));
    Ok(())
  }

  pub fn matching(&self, query: &Query) -> Result<Vec<&T>, Never> {
    let found = self.items.iter().flat_map(|(item, names)| {
      let Ok(matched) = query.matches_any(names);
      (matched == Match::Found).then_some(item)
    });
    Ok(found.collect())
  }
}

impl<T: Clone> Search for Catalogue<T> {
  type Output = Vec<T>;
  type Error = Never;

  fn search(&self, text: &str) -> Result<Vec<T>, Never> {
    let Ok(query) = Query::new(text);
    let mut found = Vec::new();

    for (item, names) in &self.items {
      let Ok(rank) = query.best(names);

      match rank {
        Some(relevance) => found.push((relevance, item)),
        None => {}
      }
    }

    found.sort_by_key(|(rank, _)| *rank);
    Ok(found.into_iter().map(|(_, item)| item.clone()).collect())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::vec;

  #[test]
  fn each_item_appears_once_at_its_best_rank_and_ties_keep_input_order() {
    let mut catalogue = Catalogue::default();

    for (name, aliases) in [
      ("first", ["a cat", "category"]),
      ("second", ["CATALOGUE", "cats"]),
      ("third", ["catfish", "Cat"]),
      ("fourth", ["wildcat", "dog"]),
    ] {
      let terms = aliases.map(|alias| {
        let Ok(term) = Term::new(alias);
        term
      });
      let Ok(()) = catalogue.add(name, terms);
    }

    let Ok(found) = catalogue.search("CAT");
    assert_eq!(found, vec!["third", "first", "second", "fourth"]);
    let Ok(all) = catalogue.search("");
    assert_eq!(all, vec!["first", "second", "third", "fourth"]);
  }

  #[test]
  fn the_first_matching_field_wins_and_its_best_alias_sets_the_rank() {
    let Ok(query) = Query::new("été");
    let fields = [
      ("title", ["répété", "répété — Été"].as_slice()),
      ("artist", ["ÉTÉ"].as_slice()),
    ];
    assert_eq!(
      query.first_field(fields),
      Ok(Some(("title", WordRank::Word)))
    );
    let Ok(empty) = Query::new("");
    assert_eq!(empty.first_field(fields), Ok(None));
  }

  #[test]
  fn filtering_borrows_each_item_once_in_input_order() {
    struct Item(u32);

    let mut catalogue = Catalogue::default();
    let Ok(part) = Term::new("The Cat");
    let Ok(exact) = Term::new("cat");
    let Ok(()) = catalogue.add(Item(1), [part.clone(), part]);
    let Ok(()) = catalogue.add(Item(2), [exact]);
    let Ok(query) = Query::new("CAT");
    let Ok(hits) = catalogue.matching(&query);
    assert!(matches!(hits.as_slice(), [Item(1), Item(2)]));
  }

  #[test]
  fn punctuation_is_literal_and_case_is_lowered_on_both_sides() {
    let Ok(term) = Term::new("Étude -10: *.txt");
    let Ok(query) = Query::new("ÉTUDE -10:");
    assert_eq!(query.rank(&term), Ok(Some(Rank::Prefix)));
    let Ok(extension) = Query::new("*.txt");
    assert_eq!(extension.rank(&term), Ok(Some(Rank::Contains)));
    let Ok(wildcard) = Query::new("Étude*");
    assert_eq!(wildcard.rank(&term), Ok(None));
  }
}
