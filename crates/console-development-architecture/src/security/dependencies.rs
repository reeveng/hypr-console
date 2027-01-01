//! Cargo gives possible paths. A retained compiler link confirms only the
//! endpoint, since the saved map prunes intermediate and host-only links.

use super::{Built, Evidence, Never, Rule, Signal, facts};
use console_development_architecture::facts::LIBRARY;
use console_core_iteration::{Emptiness, reject::*};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

type Key<'a> = (&'a str, &'a str);
pub(super) type Graph<'a> = BTreeMap<Key<'a>, BTreeSet<&'a str>>;
pub(super) type Verified<'a> = BTreeMap<Key<'a>, &'a Evidence<'a>>;

pub(super) fn graph<'a>(
  packages: &'a [cargo_metadata::Package],
  targets: &'a BTreeSet<Built>,
) -> Result<Graph<'a>, Never> {
  let directories: BTreeMap<_, _> = packages
    .iter()
    .flat_map(|package| {
      package
        .manifest_path
        .parent()
        .map(|directory| (directory, package.name.as_str()))
    })
    .collect();
  let mut normal = BTreeMap::new();

  for package in packages {
    let Ok(dependencies) = facts::normal_dependencies(package);
    let names: BTreeSet<_> = dependencies
      .flat_map(|dependency| {
        let path = dependency.path.as_deref()?;
        directories
          .get(path)
          .copied()
          .reject(|name| *name != dependency.name.as_str())
      })
      .collect();
    let _ = normal.insert(package.name.as_str(), names);
  }

  let libraries: BTreeSet<_> = targets
    .iter()
    .reject(|built| built.target != LIBRARY)
    .map(|built| built.package.as_str())
    .collect();
  let mut graph = Graph::new();

  for built in targets {
    let package = built.package.as_str();
    let mut edges = match normal.get(package) {
      Some(edges) => edges.clone(),
      None => BTreeSet::new(),
    };

    edges.extend(
      libraries
        .get(package)
        .copied()
        .reject(|_| built.target == LIBRARY),
    );
    let _ = graph.insert((package, built.target.as_str()), edges);
  }

  Ok(graph)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Link {
  Recorded,
  Possible,
}

struct Witness<'a> {
  link: Link,
  path: Vec<&'a str>,
}

#[derive(Default)]
pub(super) struct Dependencies<'a> {
  witnesses: BTreeMap<Signal, Witness<'a>>,
  missing: BTreeSet<&'a str>,
}

impl<'a> Dependencies<'a> {
  pub(super) fn collect(
    graph: &Graph<'a>,
    verified: &Verified<'a>,
    key: Key<'a>,
    target: &Evidence<'_>,
  ) -> Result<Self, Never> {
    let mut found = Self::default();
    let Ok(paths) = facts::dependency_paths(graph, key);

    for (name, path) in paths {
      match verified.get(&(name, LIBRARY)) {
        Some(library) => {
          let Ok(()) = found.record(target, library, &path);
        }
        None => {
          let _ = found.missing.insert(name);
        }
      }
    }

    Ok(found)
  }

  fn record(
    &mut self,
    target: &Evidence<'_>,
    library: &Evidence<'_>,
    path: &[&'a str],
  ) -> Result<(), Never> {
    let crate_name = match library.builds.first() {
      Some(name) => name,
      None => return Ok(()),
    };

    for &signal in library.examples.keys() {
      let link = target
        .links
        .get(crate_name)
        .map_or(Link::Possible, |_| Link::Recorded);
      let slot = self.witnesses.entry(signal);
      let _ = slot
        .and_modify(|old| {
          let rank =
            (&link, path.len(), path).cmp(&(&old.link, old.path.len(), old.path.as_slice()));

          match rank {
            Ordering::Less => {
              *old = Witness {
                link,
                path: path.to_vec(),
              }
            }
            Ordering::Equal | Ordering::Greater => {}
          }
        })
        .or_insert_with(|| Witness {
          link,
          path: path.to_vec(),
        });
    }

    Ok(())
  }

  pub(super) fn summary(&self) -> Result<String, Never> {
    let mut labels = Vec::new();

    for key in self.witnesses.keys() {
      let Ok(label) = key.label();
      labels.push(label.to_owned());
    }

    match Emptiness::from(self.missing.is_empty()) {
      Emptiness::Empty => {}
      Emptiness::NonEmpty => {
        labels.push(format!("**Unknown** for {} libraries", self.missing.len()))
      }
    }

    Ok(labels.join(", "))
  }

  pub(super) fn review(
    &self,
    local: &Evidence<'_>,
    rule: &Rule,
  ) -> Result<Option<String>, Never> {
    let [a, b] = rule.requires;
    let needed = match (local.examples.get(&a), local.examples.get(&b)) {
      (Some(_), None) => b,
      (None, Some(_)) => a,
      (None, None) | (Some(_), Some(_)) => return Ok(None),
    };
    let Ok(label) = needed.label();
    Ok(self.witnesses.get(&needed).map(|witness| {
      let link = match witness.link {
        Link::Recorded => "linked",
        Link::Possible => "Cargo only",
      };
      format!(
        "{} ({label}, {link}) via {}",
        rule.review,
        witness.path.join(" → ")
      )
    }))
  }
}
