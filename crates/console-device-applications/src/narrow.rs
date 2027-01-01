//! Which applications a typed word leaves standing.
//!
//! Plain containment rather than anything cleverer. A fuzzy match is worth
//! having where someone types fast and looks at the results; here the letters
//! arrive one thumb at a time off a keyboard that covers the bottom of the
//! screen, and a list that reorders itself around a letter you did not mean to
//! press is worse than one that simply gets shorter.
//!
//! What it does do is put the names that begin with the word first. Typing
//! "fi" and finding Files under Firefox because Firefox is opened more often
//! is the usage order being right about everything except the thing just
//! asked for.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::{Emptiness, reject::*};
use console_core_never::Never;
use console_core_number_conversion::index;

use std::collections::BTreeMap;

pub const PAGE_SIZE: u64 = 128;

pub struct Page<'a> {
  pub names: Vec<&'a str>,
  pub next: Option<u64>,
}

#[doc = "Fold names once when the ordered catalogue changes. A typed word can only"]
#[doc = "occur in entries containing every adjacent byte pair of the folded word."]
#[doc = "Use the rarest pair to find candidates, then verify the complete word."]
pub struct Catalogue {
  entries: Vec<(String, String)>,
  pairs: BTreeMap<[u8; 2], Vec<u64>>,
  letters: Vec<Letters>,
  triples: Vec<u64>,
  initials: u128,
}

#[doc = "One bit per hashed three-byte window. A missing bit rules out the"]
#[doc = "name. Collisions only admit extra candidates for the exact check."]
fn triple_mask(text: &str) -> Result<u64, Never> {
  Ok(
    text
      .as_bytes()
      .array_windows::<3>()
      .fold(0, |mask, &[a, b, c]| {
        let key = u32::from_be_bytes([0, a, b, c]);
        let bit = key.wrapping_mul(0x9e37_79b9).wrapping_shr(26);
        mask | 1_u64.wrapping_shl(bit)
      }),
  )
}

#[doc = "One pair of ASCII masks per block. A one-byte query can skip whole"]
#[doc = "blocks without storing another list of positions for every letter."]
#[derive(Default)]
struct Letters {
  initial: u128,
  anywhere: u128,
}

fn blocks(
  entries: &[(String, String)],
) -> Result<std::slice::Chunks<'_, (String, String)>, Never> {
  Ok(entries.chunks(128))
}

impl Letters {
  fn of(group: &[(String, String)]) -> Result<Self, Never> {
    let mut seen = Self::default();

    for (_, folded) in group {
      for (offset, byte) in folded.bytes().enumerate() {
        match (offset, 1_u128.checked_shl(u32::from(byte))) {
          (0, Some(mask)) => seen.initial |= mask,
          (_, Some(mask)) => seen.anywhere |= mask,
          (_, None) => {}
        }
      }
    }

    seen.anywhere |= seen.initial;
    Ok(seen)
  }

  fn query(wanted: &str) -> Result<u128, Never> {
    Ok(match wanted.as_bytes() {
      [letter] => 1_u128.wrapping_shl(u32::from(*letter)),
      _ => 0,
    })
  }
}

impl Catalogue {
  pub fn ordered(names: Vec<String>) -> Result<Self, Never> {
    let mut pairs = BTreeMap::<[u8; 2], Vec<u64>>::new();
    let mut entries = Vec::with_capacity(names.len());
    let mut triples = Vec::with_capacity(names.len());

    for (position, name) in (0_u64..).zip(names) {
      let folded = name.to_lowercase();
      let Ok(mask) = triple_mask(&folded);
      triples.push(mask);

      for pair in folded.as_bytes().array_windows::<2>() {
        let positions = pairs.entry(*pair).or_default();
        positions.extend((positions.last() != Some(&position)).then_some(position));
      }

      entries.push((name, folded));
    }

    let Ok(groups) = blocks(&entries);
    let letters: Vec<_> = groups
      .map(|group| {
        let Ok(seen) = Letters::of(group);
        seen
      })
      .collect();
    let initials = letters.iter().fold(0, |mask, group| mask | group.initial);

    Ok(Self {
      entries,
      pairs,
      letters,
      triples,
      initials,
    })
  }

  pub fn emptiness(&self) -> Result<Emptiness, Never> {
    Emptiness::of_slice(&self.entries)
  }

  fn candidates(&self, wanted: &str) -> Result<&[u64], Never> {
    let rarest = wanted
      .as_bytes()
      .array_windows::<2>()
      .map(|pair| match self.pairs.get(pair) {
        Some(found) => found.as_slice(),
        None => &[],
      })
      .min_by_key(|list| list.len());

    Ok(match rarest {
      Some(best) => best,
      None => &[],
    })
  }

  #[doc = "Keep one extra match for the navigation decision. An unfiltered"]
  #[doc = "catalogue can seek straight to the requested page, even near its end."]
  pub fn page(&self, word: &str, first: u64) -> Result<Page<'_>, Never> {
    let Ok(start) = index(first);
    let Ok(limit) = index(PAGE_SIZE);
    let next = first.within_limits_add(PAGE_SIZE);
    let Ok(end) = index(next);

    match word.trim() {
      "" => {
        let names = self
          .entries
          .iter()
          .skip(start)
          .take(limit)
          .map(|(name, _)| name.as_str())
          .collect();
        Ok(Page {
          names,
          next: self.entries.get(end).map(|_| next),
        })
      }
      _ => {
        let Ok(found) = self.matching(word);
        let mut matches = found.skip(start);
        let names = matches.by_ref().take(limit).collect();
        Ok(Page {
          names,
          next: matches.next().map(|_| next),
        })
      }
    }
  }

  #[doc = "An absent ASCII initial rules out the entire prefix pass. Other"]
  #[doc = "initials still get the normal full Unicode comparison."]
  fn prefixes<Names: Iterator>(
    &self,
    wanted: &str,
    names: Names,
  ) -> Result<Option<Names>, Never> {
    let bit = wanted
      .as_bytes()
      .first()
      .and_then(|byte| 1_u128.checked_shl(u32::from(*byte)));

    Ok(match bit {
      Some(mask) => (self.initials & mask != 0).then_some(names),
      None => Some(names),
    })
  }

  fn paired<'a>(
    &'a self,
    wanted: &str,
  ) -> Result<impl Iterator<Item = &'a (String, String)> + Clone + use<'a>, Never> {
    let Ok(positions) = self.candidates(wanted);
    let Ok(mask) = triple_mask(wanted);

    Ok(positions.iter().flat_map(move |at| {
      let Ok(position) = index(*at);

      match mask {
        0 => self.entries.get(position),
        _ => self
          .triples
          .get(position)
          .reject(|bits| **bits & mask != mask)
          .and_then(|_| self.entries.get(position)),
      }
    }))
  }

  #[doc = "Results borrow labels in usage order within each rank. Callers can"]
  #[doc = "consume just a viewport without materializing the rest of the matches."]
  pub fn matching(&self, word: &str) -> Result<impl Iterator<Item = &str> + '_, Never> {
    let wanted = word.trim().to_lowercase();
    let Ok(candidates) = self.paired(&wanted);
    let Ok(bit) = Letters::query(&wanted);
    let Ok(chunks) = blocks(&self.entries);
    let groups = self.letters.iter().zip(chunks).take(match bit {
      0 => 0,
      _ => self.letters.len(),
    });
    let all = self.entries.iter().take(match wanted.len() {
      0 => self.entries.len(),
      _ => 0,
    });
    let initials = groups
      .clone()
      .reject(move |(seen, _)| seen.initial & bit == 0)
      .flat_map(|(_, names)| names);
    let others = groups
      .reject(move |(seen, _)| seen.anywhere & bit == 0)
      .flat_map(|(_, names)| names);
    let prefix = wanted.clone();
    let Ok(prefixes) = self.prefixes(&wanted, candidates.clone().chain(initials));
    let starts = prefixes
      .into_iter()
      .flatten()
      .reject(move |(_, text)| !text.starts_with(&prefix));
    let holds = candidates
      .chain(others)
      .reject(move |(_, text)| !matches!(text.find(&wanted), Some(1..)));

    Ok(
      all
        .chain(starts)
        .chain(holds)
        .map(|(name, _)| name.as_str()),
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn matching(names: &[String], word: &str) -> Result<Vec<String>, Never> {
    let Ok(catalogue) = Catalogue::ordered(names.to_vec());
    let Ok(rows) = catalogue.matching(word);
    Ok(rows.map(String::from).collect())
  }

  fn names(said: &[&str]) -> Result<Vec<String>, Never> {
    Ok(said.iter().map(|word| (*word).to_string()).collect())
  }

  const EVERY: [&str; 4] = ["Firefox", "Files", "Settings", "Profile Manager"];

  #[test]
  fn candidate_masks_preserve_exact_results_and_ranking() {
    use console_core_search::{Query, Rank, Term};

    let names: Vec<_> = (0..640)
      .flat_map(|id| {
        [
          format!("Été {id}"),
          format!("{id} Player"),
          format!("99 {id} 99"),
        ]
      })
      .collect();
    let Ok(catalogue) = Catalogue::ordered(names.clone());
    let terms: Vec<_> = names
      .iter()
      .map(|name| {
        let Ok(term) = Term::new(name);
        (name.as_str(), term)
      })
      .collect();

    for query in [
      "99",
      "999",
      "99 99",
      "ayer",
      "é",
      "été",
      "té 1",
      "player",
      "not present",
    ] {
      let Ok(search) = Query::new(query);
      let mut leading = Vec::new();
      let mut other = Vec::new();

      for (name, term) in &terms {
        let Ok(rank) = search.rank(term);

        match rank {
          Some(Rank::Exact | Rank::Prefix) => leading.push(*name),
          Some(Rank::Contains) => other.push(*name),
          None => {}
        }
      }

      leading.extend(other);
      let Ok(found) = catalogue.matching(query);
      assert!(found.eq(leading), "{query}");
    }
  }

  #[test]
  fn single_letters_keep_rank_across_blocks_and_look_inside_unicode_names() {
    let Ok(mut entries) = names(&["Été", "t", ""]);
    entries.extend((0..256).map(|_| "File".to_owned()));
    entries.push("Terminal".to_owned());
    assert_eq!(matching(&entries, " T "), names(&["t", "Terminal", "Été"]));
    assert_eq!(matching(&entries, "z"), Ok(Vec::new()));
  }

  #[test]
  fn pages_cross_the_prefix_boundary_once_and_stop_on_an_exact_multiple() {
    let names = (0..PAGE_SIZE)
      .flat_map(|id| [format!("Other File {id}"), format!("Files {id}")])
      .collect();
    let Ok(catalogue) = Catalogue::ordered(names);

    for query in ["", " fi "] {
      let Ok(first) = catalogue.page(query, 0);
      let Ok(second) = catalogue.page(query, PAGE_SIZE);
      let Ok(all) = catalogue.matching(query);
      assert_eq!(first.next, Some(PAGE_SIZE));
      assert_eq!(second.next, None);
      assert!(first.names.into_iter().chain(second.names).eq(all));
    }
  }

  #[test]
  fn repeated_pairs_and_unicode_preserve_the_original_order_and_spelling() {
    let Ok(every) = names(&["Café", "ÉÉÉ", "Été", "ÉÉÉ"]);
    assert_eq!(matching(&every, "é"), names(&["ÉÉÉ", "Été", "ÉÉÉ", "Café"]));
    assert_eq!(matching(&every, "éé"), names(&["ÉÉÉ", "ÉÉÉ"]));
  }

  #[test]
  fn nothing_typed_leaves_the_list_as_it_was() {
    let Ok(every) = names(&EVERY);

    assert_eq!(matching(&every, ""), Ok(every.clone()));
    assert_eq!(matching(&every, "   "), Ok(every.clone()));
  }

  #[test]
  fn a_name_answers_to_a_word_anywhere_in_it() {
    let Ok(every) = names(&EVERY);

    assert_eq!(
      matching(&every, "file"),
      names(&["Files", "Profile Manager"])
    );
  }

  #[test]
  fn what_begins_with_the_word_comes_before_what_merely_holds_it() {
    let Ok(every) = names(&EVERY);

    assert_eq!(
      matching(&every, "fi"),
      names(&["Firefox", "Files", "Profile Manager"])
    );
  }

  #[test]
  fn the_case_it_was_typed_in_does_not_matter() {
    let Ok(every) = names(&EVERY);

    assert_eq!(matching(&every, "SETT"), names(&["Settings"]));
    assert_eq!(matching(&every, "sEtT"), names(&["Settings"]));
  }

  #[test]
  fn a_word_nothing_answers_to_leaves_nothing() {
    let Ok(every) = names(&EVERY);

    assert_eq!(matching(&every, "kangaroo"), Ok(Vec::new()));
  }
}
