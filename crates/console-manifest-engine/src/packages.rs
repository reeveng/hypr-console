//! What pacman has, and on whose word it has it.
//!
//! A package is on this machine for one of two reasons: something asked for it,
//! or something else needed it. pacman writes that reason down, and it is the
//! reason rather than the presence that decides whether the package survives.
//! Anything held only as a dependency goes the moment the thing that pulled it
//! in is removed, and `pacman -Qdtq | pacman -Rns -` is a line people run on a
//! quiet afternoon.
//!
//! So a package named in the manifest and held as a dependency is not held. It
//! reads as installed, every check passes, and it leaves on someone else's
//! errand. Three packages were found this way in one evening -- pw-record's,
//! notify-send's and pactl's -- each of them working only because something
//! unrelated had dragged it in, and the manifest is meant to be the answer to
//! exactly that.
//!
//! `PackageState::Borrowed` is that state said out loud, and `console apply` settles it
//! by telling pacman the desktop asked for the package too, which is true.

use std::borrow::Cow;
use std::collections::HashSet;

use console_core_never::Never;
use console_core_words::Words;

use crate::{build::Programs, up_to_date::UpToDate};

const BUILD_TOOLCHAIN: &str = "rust";

pub fn for_install(named: &[String], programs: Programs) -> Result<Cow<'_, [String]>, Never> {
  Ok(match programs {
    Programs::Compile => Cow::Borrowed(named),
    Programs::Prebuilt => Cow::Owned(
      named
        .iter()
        .flat_map(|package| match package.as_str() {
          BUILD_TOOLCHAIN => None,
          _ => Some(package.clone()),
        })
        .collect(),
    ),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum PackageState {
  #[words(name = "ok")]
  Ok,
  #[words(name = "held as a dependency")]
  Borrowed,
  #[words(name = "missing")]
  NotFound,
}

impl PackageState {
  pub fn up_to_date(self) -> Result<UpToDate, Never> {
    Ok(match self {
      PackageState::Ok => UpToDate::Yes,
      PackageState::Borrowed | PackageState::NotFound => UpToDate::No,
    })
  }
}

pub struct AskedFor<'a>(pub &'a [String]);

pub struct Inventory<'a> {
  installed: HashSet<&'a str>,
  asked_for: HashSet<&'a str>,
}

impl<'a> Inventory<'a> {
  pub fn read(installed: &'a [String], asked_for: AskedFor<'a>) -> Result<Self, Never> {
    Ok(Self {
      installed: installed.iter().map(String::as_str).collect(),
      asked_for: asked_for.0.iter().map(String::as_str).collect(),
    })
  }

  pub fn state(&self, package: &str) -> Result<PackageState, Never> {
    Ok(
      match (self.asked_for.get(package), self.installed.get(package)) {
        (Some(_), _) => PackageState::Ok,
        (None, Some(_)) => PackageState::Borrowed,
        (None, None) => PackageState::NotFound,
      },
    )
  }

  pub fn borrowed<'n>(&self, named: &'n [String]) -> Result<Vec<&'n str>, Never> {
    Ok(
      named
        .iter()
        .flat_map(|package| match self.state(package) {
          Ok(PackageState::Borrowed) => Some(package.as_str()),
          Ok(PackageState::Ok | PackageState::NotFound) => None,
        })
        .collect(),
    )
  }

  pub fn missing<'n>(&self, named: &'n [String]) -> Result<Vec<&'n str>, Never> {
    Ok(
      named
        .iter()
        .flat_map(|package| match self.installed.get(package.as_str()) {
          None => Some(package.as_str()),
          Some(_) => None,
        })
        .collect(),
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn names(said: &[&str]) -> Result<Vec<String>, Never> {
    Ok(said.iter().map(|name| name.to_string()).collect())
  }

  #[test]
  fn a_package_someone_asked_for_is_held() {
    let Ok(installed) = names(&["glib2", "gtk4"]);
    let Ok(asked_for) = names(&["gtk4"]);
    let Ok(inventory) = Inventory::read(&installed, AskedFor(&asked_for));

    assert_eq!(inventory.state("gtk4"), Ok(PackageState::Ok));
  }

  #[test]
  fn a_package_that_came_in_with_something_else_is_only_borrowed() {
    let Ok(installed) = names(&["glib2", "gtk4"]);
    let Ok(asked_for) = names(&["gtk4"]);
    let Ok(inventory) = Inventory::read(&installed, AskedFor(&asked_for));

    assert_eq!(inventory.state("glib2"), Ok(PackageState::Borrowed));
  }

  #[test]
  fn a_package_nothing_has_is_missing() {
    let Ok(inventory) = Inventory::read(&[], AskedFor(&[]));

    assert_eq!(inventory.state("wtype"), Ok(PackageState::NotFound));
  }

  #[test]
  fn an_explicit_request_does_not_invent_an_installed_name() {
    let Ok(requests) = names(&["gtk4"]);
    let Ok(inventory) = Inventory::read(&[], AskedFor(&requests));

    assert_eq!(inventory.state("gtk4"), Ok(PackageState::Ok));
    assert_eq!(inventory.missing(&requests), Ok(vec!["gtk4"]));
  }

  #[test]
  fn only_a_package_someone_asked_for_is_settled() {
    let Ok(asked_for) = PackageState::Ok.up_to_date();
    let Ok(borrowed) = PackageState::Borrowed.up_to_date();
    let Ok(missing) = PackageState::NotFound.up_to_date();

    assert_eq!(asked_for, UpToDate::Yes);
    assert_eq!(borrowed, UpToDate::No);
    assert_eq!(missing, UpToDate::No);
  }

  #[test]
  fn a_prebuilt_install_leaves_the_rust_toolchain_alone() {
    let Ok(named) = names(&["hyprland", "rust", "git"]);
    let Ok(source) = for_install(&named, Programs::Compile);
    let Ok(prebuilt) = for_install(&named, Programs::Prebuilt);

    assert_eq!(source.as_ref(), ["hyprland", "rust", "git"]);
    assert_eq!(prebuilt.as_ref(), ["hyprland", "git"]);
  }

  #[test]
  fn what_apply_installs_and_what_it_claims_are_different_lists() {
    let Ok(named) = names(&["glib2", "gtk4", "wtype"]);
    let Ok(installed) = names(&["glib2", "gtk4"]);
    let Ok(asked_for) = names(&["gtk4"]);
    let Ok(inventory) = Inventory::read(&installed, AskedFor(&asked_for));

    assert_eq!(inventory.missing(&named), Ok(vec!["wtype"]));
    assert_eq!(inventory.borrowed(&named), Ok(vec!["glib2"]));
  }

  #[test]
  fn nothing_is_both_missing_and_borrowed() {
    let Ok(named) = names(&["glib2", "wtype"]);
    let Ok(installed) = names(&["glib2"]);
    let Ok(asked_for) = names(&[]);
    let Ok(inventory) = Inventory::read(&installed, AskedFor(&asked_for));
    let Ok(missing) = inventory.missing(&named);
    let Ok(borrowed) = inventory.borrowed(&named);
    let missing_set: HashSet<&str> = missing.into_iter().collect();
    let borrowed_set: HashSet<&str> = borrowed.into_iter().collect();

    assert!(
      missing_set.is_disjoint(&borrowed_set),
      "{missing_set:?} and {borrowed_set:?}"
    );
  }
}
