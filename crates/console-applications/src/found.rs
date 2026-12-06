//! What applications this machine has, and how to start one.
//!
//! The menu read all of this inside its own program for as long as it was the
//! only thing that wanted it. The home screen wants the same answer: it draws
//! a few of these on the wallpaper, and the card that puts one there lists
//! every one of them. Two programs reading the desktop files two ways would be
//! two answers to one question, and the second of them would be wrong in some
//! way no one had thought about -- a Steam icon found here and not there, a
//! terminal program run without its terminal.
//!
//! So it is here, once, and the menu is one of the callers rather than the
//! owner.
//!
//! An application whose icon cannot be found is given the theme's picture of
//! a program rather than none, because a square with nothing in it reads as
//! a hole in the home screen rather than as something to press.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{Effect, LocalFiles, Reader, Writer};
use console_core_external_programs::{LocalPrograms, Programs, installed};
use console_core_never::Never;
use console_core_places::{Base, LocalPlaces, Locations};

use crate::entry::Application;
use crate::icons::{FALLBACKS, SteamAppId, UNPICTURED};
use crate::{DesktopFiles, LocalDesktopFiles, cache, counts, entry, icons, words};

const HEAD: u32 = 65_536;

pub trait DiscoveryServices {
  type Places: Locations;
  type Entries: DesktopFiles;
  type Files: FileSystem + Reader + Writer;
  type Programs: Programs;

  fn places(&mut self) -> &mut Self::Places;

  fn entries(&mut self) -> &mut Self::Entries;

  fn files(&mut self) -> &mut Self::Files;

  fn programs(&mut self) -> &mut Self::Programs;
}

pub struct LocalDiscovery {
  places: LocalPlaces,
  entries: LocalDesktopFiles,
  files: LocalFiles,
  programs: LocalPrograms,
}

impl LocalDiscovery {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.run(&mut Self {
      places: LocalPlaces,
      entries: LocalDesktopFiles::default(),
      files: LocalFiles,
      programs: LocalPrograms,
    })
  }
}

impl DiscoveryServices for LocalDiscovery {
  type Places = LocalPlaces;
  type Entries = LocalDesktopFiles;
  type Files = LocalFiles;
  type Programs = LocalPrograms;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn entries(&mut self) -> &mut Self::Entries {
    &mut self.entries
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn programs(&mut self) -> &mut Self::Programs {
    &mut self.programs
  }
}

#[must_use]
pub fn counts_at<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let Ok(ours) = Base::State.ours().run(places);

    Ok(ours.map(|path| path.join("menu-counts")))
  }
}

fn index_at(places: &mut impl Locations) -> Result<Option<PathBuf>, Never> {
  let Ok(ours) = Base::Cache.ours().run(places);

  Ok(ours.map(|ours_2| ours_2.join("icon-index")))
}

fn kept_at(places: &mut impl Locations) -> Result<Option<PathBuf>, Never> {
  let Ok(ours) = Base::Cache.ours().run(places);

  Ok(ours.map(|ours_2| ours_2.join("menu-apps")))
}

fn icon_roots(places: &mut impl Locations) -> Result<Vec<PathBuf>, Never> {
  let Ok(home) = console_core_places::home().run(places);

  let Ok(share) = Base::Share.user().run(places);

  let mut roots = vec![
    PathBuf::from("/usr/share/icons"),
    PathBuf::from("/usr/share/pixmaps"),
  ];

  roots.extend(share.into_iter().map(|share_2| share_2.join("icons")));
  roots.extend(home.into_iter().map(|home_2| home_2.join(".icons")));

  Ok(roots)
}

fn steam_roots(places: &mut impl Locations) -> Result<Vec<PathBuf>, Never> {
  let Ok(home) = console_core_places::home().run(places);

  let Ok(share) = Base::Share.user().run(places);

  Ok(
    share
      .into_iter()
      .map(|share_2| share_2.join("Steam"))
      .chain(home.into_iter().map(|home_2| home_2.join(".steam/steam")))
      .collect(),
  )
}

fn icons_changed_at(
  services: &mut impl DiscoveryServices,
) -> Result<std::time::SystemTime, Never> {
  let mut newest = std::time::UNIX_EPOCH;

  let Ok(roots) = icon_roots(services.places());
  let files = services.files();

  for root in roots {
    let about = match filesystem::metadata(&root).run(files) {
      Ok(about) => about,
      Err(_unreadable) => continue,
    };

    newest = newest.max(match about.modified() {
      Ok(when) => when,
      Err(_no_modified_time) => std::time::UNIX_EPOCH,
    });

    let reading = match filesystem::read_directory(&root).run(files) {
      Ok(reading) => reading,
      Err(_unreadable) => continue,
    };

    'over_child_2: for child in reading.filter_map(Result::ok) {
      match filesystem::link_metadata(&child.path()).run(files) {
        Ok(about_2) => {
          newest = newest.max(match about_2.modified() {
            Ok(when) => when,
            Err(_no_modified_time) => std::time::UNIX_EPOCH,
          });
        }
        Err(_the_child_went_away) => continue 'over_child_2,
      }
    }
  }

  Ok(newest)
}

fn index(services: &mut impl DiscoveryServices) -> Result<BTreeMap<String, String>, Never> {
  let Ok(at) = index_at(services.places());

  let Ok(changed) = icons_changed_at(services);

  let kept = match at.as_ref() {
    Some(at_2) => match filesystem::metadata(at_2)
      .run(services.files())
      .and_then(|about| about.modified())
    {
      Ok(written) => written >= changed,
      Err(_index_timestamp_unavailable) => false,
    },
    None => false,
  };

  match (kept.then_some(()), at.as_ref()) {
    (Some(()), Some(path)) => match filesystem::read_text(path).run(services.files()) {
      Ok(said) => return icons::read(&said),
      Err(fault) => {
        console_core_logging::debug!("rebuilding the unreadable icon index: {fault}");
      }
    },
    (None, _) | (Some(()), None) => {}
  }

  let Ok(roots) = icon_roots(services.places());

  let Ok(built) = icons::built(&roots).run(services.entries());

  match at {
    Some(at_3) => {
      let said = icons::serialize(&built)?;
      let Ok(()) = remember(&at_3, &said, services.files());
    }
    None => {}
  }

  Ok(built)
}

fn steam_icon(
  appid: SteamAppId<'_>,
  services: &mut impl DiscoveryServices,
) -> Result<Option<String>, Never> {
  let mut fallbacks: BTreeMap<String, String> = BTreeMap::new();

  let Ok(roots) = steam_roots(services.places());
  let files = services.files();

  for root in roots {
    let cache = root.join("appcache/librarycache").join(&appid);

    let reading = match filesystem::read_directory(&cache).run(files) {
      Ok(reading) => reading,
      Err(_unreadable) => continue,
    };

    let mut paths: Vec<PathBuf> = reading
      .filter_map(Result::ok)
      .map(|entry| entry.path())
      .collect();
    paths.sort();

    'over_pictures: for path in paths {
      let suffix = path
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_lowercase);

      match suffix.as_deref() {
        Some("jpg" | "png") => {}
        Some(_) | None => continue 'over_pictures,
      }

      let written = match path.to_str() {
        Some(written) => written,
        None => continue 'over_pictures,
      };

      let head = match read_head(&path, files) {
        Ok(head) => head,
        Err(_unreadable) => continue 'over_pictures,
      };

      let size = match console_core_picture_sizes::size(&head) {
        Ok(size) => size,
        Err(_unmeasured) => continue 'over_pictures,
      };

      match ::core::primitive::bool::then_some(size.width == size.height, ()) {
        ::core::option::Option::Some(()) => return Ok(Some(written.to_owned())),
        ::core::option::Option::None => {}
      }

      let name = match path.file_name().and_then(OsStr::to_str) {
        Some(name) => name,
        None => continue 'over_pictures,
      };

      fallbacks
        .entry(name.to_owned())
        .or_insert_with(|| written.to_owned());
    }
  }

  Ok(
    FALLBACKS
      .iter()
      .find_map(|wanted| fallbacks.get(*wanted).cloned()),
  )
}

fn read_head(path: &Path, files: &mut (impl FileSystem + Reader)) -> std::io::Result<Vec<u8>> {
  let resolved = filesystem::canonicalize(path).run(files)?;

  console_core_atomic_writes::read_prefix(&resolved, HEAD).run(files)
}

fn icon_at(
  name: &str,
  index: &BTreeMap<String, String>,
  services: &mut impl DiscoveryServices,
) -> Result<Option<String>, Never> {
  match name.len() {
    0 => return Ok(None),
    1.. => {}
  }

  match ::core::primitive::bool::then_some(name.starts_with('/'), ()) {
    ::core::option::Option::Some(()) => {
      return Ok(match filesystem::metadata(name).run(services.files()) {
        Ok(about) => about.is_file().then(|| name.to_owned()),
        Err(_icon_unavailable) => None,
      });
    }
    ::core::option::Option::None => {}
  }

  match index.get(name) {
    Some(found) => return Ok(Some(found.clone())),
    None => {}
  }

  let appid = SteamAppId::from_icon(name)?;

  let appid_3 = match appid {
    Some(appid_2) => appid_2,
    None => return Ok(None),
  };

  steam_icon(appid_3, services)
}

fn icon_or_default(
  found: Option<String>,
  index: &BTreeMap<String, String>,
) -> Result<Option<String>, Never> {
  Ok(found.or_else(|| index.get(UNPICTURED).cloned()))
}

pub struct Found {
  pub applications: BTreeMap<String, Application>,
  pub icon: BTreeMap<String, String>,
}

#[must_use]
pub fn machine<Dependency: DiscoveryServices>() -> impl Effect<Found, Never, Dependency> {
  |services: &mut Dependency| discover_machine(services)
}

fn discover_machine(services: &mut impl DiscoveryServices) -> Result<Found, Never> {
  let Ok(index) = index(services);

  let mut applications: BTreeMap<String, Application> = BTreeMap::new();
  let mut icon: BTreeMap<String, String> = BTreeMap::new();

  let Ok(roots) = console_core_places::applications().run(services.places());

  let Ok(files) = entry::files(&roots).run(services.entries());

  for path in files {
    let said = match filesystem::read_text(&path).run(services.files()) {
      Ok(said) => said,
      Err(_unreadable) => continue,
    };

    let Ok(application) = entry::read_with(&said, services.programs(), |programs, word| {
      installed(word).run(programs)
    });

    let application_3 = match application {
      Some(application_2) => application_2,
      None => continue,
    };

    match ::core::primitive::bool::then_some(applications.contains_key(&application_3.name), ()) {
      ::core::option::Option::Some(()) => continue,
      ::core::option::Option::None => {}
    }

    let Ok(found) = icon_at(&application_3.icon, &index, services);
    let found_2 = icon_or_default(found, &index)?;

    match found_2 {
      Some(found_3) => {
        icon.insert(application_3.name.clone(), found_3);
      }
      None => {}
    }

    applications.insert(application_3.name.clone(), application_3);
  }

  let Ok(()) = keep(&applications, &icon, services);

  Ok(Found { applications, icon })
}

#[must_use]
pub fn quickly<Dependency: DiscoveryServices>() -> impl Effect<Found, Never, Dependency> {
  |services: &mut Dependency| discover_quickly(services)
}

fn discover_quickly(services: &mut impl DiscoveryServices) -> Result<Found, Never> {
  let mut applications: BTreeMap<String, Application> = BTreeMap::new();

  let Ok(roots) = console_core_places::applications().run(services.places());

  let Ok(files) = entry::files(&roots).run(services.entries());

  for path in files {
    let said = match filesystem::read_text(&path).run(services.files()) {
      Ok(said) => said,
      Err(_unreadable) => continue,
    };

    let Ok(application) = entry::read_with(&said, services.programs(), |programs, word| {
      installed(word).run(programs)
    });

    let application_3 = match application {
      Some(application_2) => application_2,
      None => continue,
    };

    applications
      .entry(application_3.name.clone())
      .or_insert(application_3);
  }

  Ok(Found {
    applications,
    icon: BTreeMap::new(),
  })
}

fn said_at(at: Option<PathBuf>, files: &mut impl Reader) -> Result<String, Never> {
  let at_3 = match at {
    Some(at_2) => at_2,
    None => return Ok(String::new()),
  };

  match console_core_atomic_writes::text_or_empty(&at_3).run(files) {
    Ok(said) => Ok(said),
    Err(fault) => {
      console_core_logging::warn!("could not read saved applications or counts: {fault}");

      Ok(String::new())
    }
  }
}

#[must_use]
pub fn load_cached<Dependency: DiscoveryServices>() -> impl Effect<Found, Never, Dependency> {
  |services: &mut Dependency| cached(services)
}

fn cached(services: &mut impl DiscoveryServices) -> Result<Found, Never> {
  let mut applications: BTreeMap<String, Application> = BTreeMap::new();
  let mut icon: BTreeMap<String, String> = BTreeMap::new();

  let Ok(at) = kept_at(services.places());

  let Ok(remembered) = said_at(at, services.files());

  let held = cache::read(&remembered)?;

  for held_2 in held {
    match held_2.picture.len() {
      0 => {}
      1.. => {
        icon.insert(held_2.application.name.clone(), held_2.picture);
      }
    }

    applications.insert(held_2.application.name.clone(), held_2.application);
  }

  Ok(Found { applications, icon })
}

fn keep(
  applications: &BTreeMap<String, Application>,
  icon: &BTreeMap<String, String>,
  services: &mut impl DiscoveryServices,
) -> Result<(), Never> {
  let Ok(held) = kept_at(services.places());

  let at = match held {
    Some(at) => at,
    None => return Ok(()),
  };

  let said = cache::serialize(applications, icon)?;

  match filesystem::read_text(&at).run(services.files()) {
    Ok(before) => match before.cmp(&said) {
      core::cmp::Ordering::Equal => return Ok(()),
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
    },
    Err(fault) => console_core_logging::debug!("refreshing the saved application list: {fault}"),
  }

  remember(&at, &said, services.files())
}

fn remember(at: &Path, said: &str, files: &mut impl Writer) -> Result<(), Never> {
  match console_core_atomic_writes::whole_with_folders(at, said.as_bytes()).run(files) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("could not keep {}: {fault}", at.display()),
  }

  Ok(())
}

#[must_use]
pub fn load_counts<Dependency: DiscoveryServices>()
-> impl Effect<BTreeMap<String, u64>, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(at) = counts_at().run(services.places());
    let Ok(said) = said_at(at, services.files());

    counts::read(&said)
  }
}

#[must_use]
pub fn command<Dependency: DiscoveryServices>(
  application: &Application,
) -> impl Effect<Option<Vec<String>>, Never, Dependency> {
  move |services: &mut Dependency| command_with(application, services)
}

fn command_with(
  application: &Application,
  services: &mut impl DiscoveryServices,
) -> Result<Option<Vec<String>>, Never> {
  let Ok(()) = bump(&application.name).run(services);

  let words = words::split(&application.command)?;

  let arguments = match words {
    Some(arguments) => arguments,
    None => {
      console_core_logging::warn!(
        "{}: {:?} is not a command",
        application.name,
        application.command
      );

      return Ok(None);
    }
  };

  let launched = match ::core::primitive::bool::then_some(application.terminal, ()) {
    ::core::option::Option::Some(()) => {
      let Ok(terminal) = crate::launch::in_terminal(arguments);

      terminal
    }
    ::core::option::Option::None => arguments,
  };

  console_core_logging::info!("chose {}: {}", application.name, launched.join(" "));

  Ok(Some(launched))
}

#[must_use]
pub fn bump<Dependency: DiscoveryServices>(name: &str) -> impl Effect<(), Never, Dependency> {
  move |services: &mut Dependency| bump_with(name, services)
}

fn bump_with(name: &str, services: &mut impl DiscoveryServices) -> Result<(), Never> {
  let Ok(held) = counts_at().run(services.places());

  let at = match held {
    Some(at) => at,
    None => return Ok(()),
  };

  let Ok(counted) = load_counts().run(services);

  let bumped = counts::increment(counted, name)?;

  let said = counts::serialize(&bumped)?;

  remember(&at, &said, services.files())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn index() -> Result<BTreeMap<String, String>, Never> {
    Ok(BTreeMap::from([
      ("firefox".to_string(), "/icons/firefox.png".to_string()),
      (UNPICTURED.to_string(), "/icons/program.png".to_string()),
    ]))
  }

  #[test]
  fn an_application_with_no_icon_file_is_given_the_picture_of_a_program() {
    let Ok(index) = index();

    assert_eq!(
      icon_or_default(None, &index),
      Ok(Some("/icons/program.png".to_string()))
    );
  }

  #[test]
  fn an_application_whose_icon_was_found_keeps_it() {
    let found = Some("/icons/firefox.png".to_string());
    let Ok(index) = index();

    assert_eq!(icon_or_default(found.clone(), &index), Ok(found));
  }
}
