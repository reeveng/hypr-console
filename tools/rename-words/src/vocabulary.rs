//! What `vocabulary.conf` says, read as a mapping from a retired word to the
//! words it may become.
//!
//! The file is prose that argues as much as it is a table, so only a line of
//! the shape `Old = New` is read, and of its right side only what could be an
//! identifier: a note after `--`, a clause after `, where`, a backticked aside
//! are for the reader. `A, B` and `A or B` are options. A `[what X was]`
//! section is the choice already made per crate or module, which is the one
//! thing the table says about a place rather than a word -- and a choice that
//! is the word itself keeps it at that place, for a crate that reads a format
//! whose own vocabulary spells it, the way X11 names a key `Home`. The words under
//! `[what a person reads]` are Apple's for a screen; as a name they are only
//! ever offered, never assumed.

use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub struct Vocabulary {
    pub words: BTreeMap<String, Vec<String>>,
    pub sites: BTreeMap<String, Vec<Site>>,
    pub walking: BTreeSet<String>,
}

pub struct Site {
    pub place: String,
    pub name: String,
}

pub fn is_identifier(word: &str) -> bool {
    let mut chars = word.chars();

    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => chars.all(|c| c.is_ascii_alphanumeric() || c == '_'),
        _ => false,
    }
}

pub fn qualified(word: &str) -> Option<(&str, &str)> {
    let (owner, member) = word.split_once("::")?;

    match is_identifier(owner) && is_identifier(member) {
        true => Some((owner, member)),
        false => None,
    }
}

pub fn snake(word: &str) -> String {
    let mut out = String::new();
    let mut previous_lower = false;

    for c in word.chars() {
        if c.is_ascii_uppercase() && previous_lower {
            out.push('_');
        }
        previous_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        out.push(c.to_ascii_lowercase());
    }

    out
}

fn spoken(words: &str) -> String {
    words
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();

            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect()
}

fn options_of(right: &str) -> Vec<String> {
    let cut = [" -- ", ";", ", where", ", for", ", the", ", whichever"]
        .iter()
        .flat_map(|mark| right.find(mark))
        .min()
        .unwrap_or(right.len());
    let mut kept = String::new();
    let mut quoted = false;

    for c in right[..cut].chars() {
        match c {
            '`' => quoted = !quoted,
            _ if !quoted => kept.push(c),
            _ => {},
        }
    }

    kept.split(',')
        .flat_map(|piece| piece.split(" or "))
        .flat_map(|piece| piece.split('|'))
        .map(str::trim)
        .reject(|piece| !is_identifier(piece) && qualified(piece).is_none())
        .map(str::to_string)
        .collect()
}

fn per_site(section: &str) -> Option<Vec<String>> {
    let inside = section.strip_prefix("[what ")?.strip_suffix(']')?;
    let named = inside.strip_suffix(" was").or_else(|| inside.strip_suffix(" were"))?;

    Some(named.split(", ").flat_map(|piece| piece.split(" and ")).map(str::to_string).collect())
}

pub fn read(root: &Path) -> std::io::Result<Vocabulary> {
    Ok(parse(&std::fs::read_to_string(root.join("vocabulary.conf"))?))
}

fn parse(text: &str) -> Vocabulary {
    let mut words: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut sites: BTreeMap<String, Vec<Site>> = BTreeMap::new();
    let mut section = String::new();
    let mut walking_section = false;
    let mut walking: BTreeSet<String> = BTreeSet::new();

    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = line.split(" (").next().unwrap_or(line).to_string();
            walking_section = line.contains("(walking)");
            continue;
        }
        let Some((left, right)) = line.split_once(" = ") else { continue };
        let (left, right) = (left.trim(), right.trim());

        if let Some(named) = per_site(&section) {
            if qualified(left).is_none() {
                let (places, inside) = match left.split_once(" (") {
                    Some((places, rest)) => (places, rest.strip_suffix(')')),
                    None => (left, None),
                };
                let word = match inside {
                    Some(inside) if named.iter().any(|n| n == inside) => inside.to_string(),
                    _ => named.first().cloned().unwrap_or_default(),
                };
                let module = inside.reject(|inside| named.iter().any(|n| n == inside));

                for place in places.split(',').map(str::trim) {
                    let place = match module {
                        Some(module) => format!("{place}/{module}"),
                        None => place.to_string(),
                    };

                    sites.entry(word.clone()).or_default().push(Site { place, name: right.to_string() });
                }
                words.entry(word).or_default();
                continue;
            }
        }
        if left.is_empty() || !(is_identifier(left) || qualified(left).is_some()) {
            continue;
        }
        let options = match section.as_str() {
            "[what a person reads]" => {
                let name = spoken(right);

                match is_identifier(&name) {
                    true => vec![name],
                    false => Vec::new(),
                }
            },
            _ => options_of(right),
        };

        if left.eq_ignore_ascii_case(right) || options == [left] {
            continue;
        }
        let left = match options.iter().any(|o| o.starts_with(|c: char| c.is_ascii_lowercase())) && qualified(left).is_none() {
            true => snake(left),
            false => left.to_string(),
        };
        if walking_section {
            walking.insert(left.clone());
        }
        let entry = words.entry(left.clone()).or_default();

        for option in options {
            if option != left && !entry.contains(&option) {
                entry.push(option);
            }
        }
    }

    Vocabulary { words, sites, walking }
}

impl Vocabulary {
    pub fn site_choice(&self, word: &str, relative: &str) -> Option<&str> {
        let mut best: Option<(u8, &str)> = None;

        for site in self.sites.get(word)? {
            let (krate, module) = match site.place.split_once('/') {
                Some((krate, module)) => (krate, Some(module)),
                None => (site.place.as_str(), None),
            };

            if !relative.starts_with(&format!("crates/{krate}/")) {
                continue;
            }
            if let Some(module) = module {
                if !relative.contains(&format!("/{module}.rs")) && !relative.contains(&format!("/{module}/")) {
                    continue;
                }
            }
            let rank = match module {
                Some(_) => 2,
                None => 1,
            };

            if best.is_none_or(|(held, _)| rank > held) {
                best = Some((rank, site.name.as_str()));
            }
        }

        best.map(|(_, name)| name)
    }

    pub fn kept_at(&self, word: &str, relative: &str) -> bool {
        self.site_choice(word, relative) == Some(word)
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn a_word_under_a_walking_heading_is_planned_and_marked_walking() {
        let vocabulary = parse("[failure] (effect: Cause)\nFault = Error\n[the words inside a name] (walking)\nsaid = contents, output\n");

        assert_eq!(vocabulary.words.get("said"), Some(&vec!["contents".to_string(), "output".to_string()]));
        assert!(vocabulary.walking.contains("said"));
        assert!(!vocabulary.walking.contains("Fault"));
    }

    #[test]
    fn a_place_whose_choice_is_the_word_itself_keeps_it_there_and_nowhere_else() {
        let vocabulary = parse("[what a person reads] (Apple)\nHome = Home Screen\n[what Home was]\nconsole-input-keymaps (Home) = Home\n");

        assert!(vocabulary.kept_at("Home", "crates/console-input-keymaps/src/keysym.rs"));
        assert!(!vocabulary.kept_at("Home", "crates/console-home-screen/src/lib.rs"));
        assert_eq!(vocabulary.words.get("Home"), Some(&vec!["HomeScreen".to_string()]));
    }
}
