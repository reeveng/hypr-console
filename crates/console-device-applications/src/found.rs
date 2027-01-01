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

use std::cmp::Ordering;
use std::collections::{BTreeMap, btree_map::Entry};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader, Writer};
use console_device_external_programs::{LocalPrograms, Programs, installed};
use console_core_never::Never;
use console_device_locations::{Base, LocalPlaces, Locations};

use crate::entry::{Application, LaunchMode};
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
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Default for LocalDiscovery {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      entries: LocalDesktopFiles::default(),
      files: LocalFiles,
      programs: LocalPrograms,
    }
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

#[must_use = "this effect does nothing until it is run"]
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
  let Ok(home) = console_device_locations::home().run(places);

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
  let Ok(home) = console_device_locations::home().run(places);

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
    let Ok(updated) = root_change(&root, files);
    newest = newest.max(updated);
  }

  Ok(newest)
}

fn root_change(root: &Path, files: &mut impl FileSystem) -> Result<std::time::SystemTime, Never> {
  let about = match filesystem::metadata(root).run(files) {
    Ok(directory) => directory,
    Err(_unreadable) => return Ok(std::time::UNIX_EPOCH),
  };
  let Ok(mut newest) = modified(about);
  let reading = match filesystem::read_directory(root).run(files) {
    Ok(children) => children,
    Err(_unreadable) => return Ok(newest),
  };

  for child in reading.flatten() {
    let Ok(when) = child_change(&child.path(), files);
    newest = newest.max(when);
  }

  Ok(newest)
}

fn child_change(
  path: &Path,
  files: &mut impl FileSystem,
) -> Result<std::time::SystemTime, Never> {
  match filesystem::link_metadata(path).run(files) {
    Ok(about) => modified(about),
    Err(_child_disappeared) => Ok(std::time::UNIX_EPOCH),
  }
}

fn modified(about: std::fs::Metadata) -> Result<std::time::SystemTime, Never> {
  Ok(match about.modified() {
    Ok(when) => when,
    Err(_no_modified_time) => std::time::UNIX_EPOCH,
  })
}

fn index(services: &mut impl DiscoveryServices) -> Result<BTreeMap<String, String>, Never> {
  let Ok(at) = index_at(services.places());
  let Ok(changed) = icons_changed_at(services);
  let Ok(cached) = cached_index(at.as_deref(), changed, services.files());

  match cached {
    Some(icons) => return Ok(icons),
    None => {}
  }

  let Ok(roots) = icon_roots(services.places());
  let Ok(built) = icons::built(&roots).run(services.entries());

  match at {
    Some(path) => {
      let Ok(said) = icons::serialize(&built);
      let Ok(()) = remember(&path, &said, services.files());
    }
    None => {}
  }

  Ok(built)
}

fn cached_index(
  at: Option<&Path>,
  changed: std::time::SystemTime,
  files: &mut (impl FileSystem + Reader),
) -> Result<Option<BTreeMap<String, String>>, Never> {
  let path = match at {
    Some(file) => file,
    None => return Ok(None),
  };
  let written = filesystem::metadata(path)
    .run(files)
    .and_then(|about| about.modified());

  match written.map(|time| time.cmp(&changed)) {
    Ok(Ordering::Equal | Ordering::Greater) => read_index(path, files),
    Ok(Ordering::Less) => Ok(None),
    Err(_index_timestamp_unavailable) => Ok(None),
  }
}

fn read_index(
  path: &Path,
  files: &mut impl FileSystem,
) -> Result<Option<BTreeMap<String, String>>, Never> {
  Ok(match filesystem::read_text(path).run(files) {
    Ok(said) => {
      let Ok(entries) = icons::read(&said);
      Some(entries)
    }
    Err(fault) => {
      console_core_logging::debug!("rebuilding the unreadable icon index: {fault}");
      None
    }
  })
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

    let Ok(square) = library_picture(&cache, files, &mut fallbacks);

    match square {
      Some(path) => return Ok(Some(path)),
      None => {}
    }
  }

  Ok(
    FALLBACKS
      .iter()
      .find_map(|wanted| fallbacks.get(*wanted).cloned()),
  )
}

fn library_picture(
  cache: &Path,
  files: &mut (impl FileSystem + Reader),
  fallbacks: &mut BTreeMap<String, String>,
) -> Result<Option<String>, Never> {
  let reading = match filesystem::read_directory(cache).run(files) {
    Ok(entries) => entries,
    Err(_unreadable) => return Ok(None),
  };
  let mut paths: Vec<PathBuf> = reading.flatten().map(|entry| entry.path()).collect();
  paths.sort();

  for path in paths {
    let Ok(square) = picture_candidate(&path, files, fallbacks);

    match square {
      Some(found) => return Ok(Some(found)),
      None => {}
    }
  }

  Ok(None)
}

fn picture_candidate(
  path: &Path,
  files: &mut (impl FileSystem + Reader),
  fallbacks: &mut BTreeMap<String, String>,
) -> Result<Option<String>, Never> {
  let suffix = path
    .extension()
    .and_then(OsStr::to_str)
    .map(str::to_lowercase);
  let written = match (suffix.as_deref(), path.to_str()) {
    (Some("jpg" | "png"), Some(text)) => text,
    _ => return Ok(None),
  };
  let Ok(shape) = proportions(path, files);

  match shape {
    Some(Ordering::Equal) => return Ok(Some(written.to_owned())),
    Some(Ordering::Less | Ordering::Greater) => {
      let Ok(()) = keep_fallback(path, written, fallbacks);
    }
    None => {}
  }

  Ok(None)
}

fn proportions(
  path: &Path,
  files: &mut (impl FileSystem + Reader),
) -> Result<Option<Ordering>, Never> {
  let head = match read_head(path, files) {
    Ok(bytes) => bytes,
    Err(_unreadable) => return Ok(None),
  };

  Ok(match console_core_picture_sizes::size(&head) {
    Ok(size) => Some(size.width.cmp(&size.height)),
    Err(_unmeasured) => None,
  })
}

fn keep_fallback(
  path: &Path,
  written: &str,
  fallbacks: &mut BTreeMap<String, String>,
) -> Result<(), Never> {
  match path.file_name().and_then(OsStr::to_str) {
    Some(name) => {
      fallbacks
        .entry(name.to_owned())
        .or_insert_with(|| written.to_owned());
    }
    None => {}
  }

  Ok(())
}

fn read_head(path: &Path, files: &mut (impl FileSystem + Reader)) -> std::io::Result<Vec<u8>> {
  let resolved = filesystem::canonicalize(path).run(files)?;

  console_operating_system_atomic_writes::read_prefix(&resolved, HEAD).run(files)
}

fn icon_at(
  name: &str,
  index: &BTreeMap<String, String>,
  services: &mut impl DiscoveryServices,
) -> Result<Option<String>, Never> {
  match name.as_bytes() {
    [] => return Ok(None),
    [b'/', ..] => return absolute_icon(name, services.files()),
    _ => {}
  }

  match index.get(name) {
    Some(found) => Ok(Some(found.clone())),
    None => {
      let Ok(appid) = SteamAppId::from_icon(name);
      application_icon(appid, services)
    }
  }
}

fn absolute_icon(name: &str, files: &mut impl FileSystem) -> Result<Option<String>, Never> {
  Ok(match filesystem::metadata(name).run(files) {
    Ok(about) => about.is_file().then(|| name.to_owned()),
    Err(_icon_unavailable) => None,
  })
}

fn application_icon(
  appid: Option<SteamAppId<'_>>,
  services: &mut impl DiscoveryServices,
) -> Result<Option<String>, Never> {
  match appid {
    Some(id) => steam_icon(id, services),
    None => Ok(None),
  }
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

#[must_use = "this effect does nothing until it is run"]
pub fn machine<Dependency: DiscoveryServices>() -> impl Effect<Found, Never, Dependency> {
  |services: &mut Dependency| discover_machine(services)
}

fn discover_machine(services: &mut impl DiscoveryServices) -> Result<Found, Never> {
  let Ok(index) = index(services);

  let Ok(found) = discover_applications(services, |name, provider| {
    let Ok(picture) = icon_at(name, &index, provider);

    icon_or_default(picture, &index)
  });
  let Ok(()) = keep(&found.applications, &found.icon, services);

  Ok(found)
}

#[must_use = "this effect does nothing until it is run"]
pub fn quickly<Dependency: DiscoveryServices>() -> impl Effect<Found, Never, Dependency> {
  |services: &mut Dependency| discover_applications(services, |_, _| Ok(None))
}

fn discover_applications<Dependency: DiscoveryServices>(
  services: &mut Dependency,
  picture: impl Fn(&str, &mut Dependency) -> Result<Option<String>, Never>,
) -> Result<Found, Never> {
  let mut applications = BTreeMap::new();
  let mut icon = BTreeMap::new();
  let Ok(roots) = console_device_locations::applications().run(services.places());
  let Ok(files) = entry::files(&roots).run(services.entries());

  for path in files {
    let Ok(parsed) = read_application(&path, services);
    let application = match parsed {
      Some(application) => application,
      None => continue,
    };
    let slot = match applications.entry(application.name.clone()) {
      Entry::Vacant(slot) => slot,
      Entry::Occupied(_) => continue,
    };

    let Ok(resolved) = picture(&application.icon, services);
    icon.extend(resolved.map(|file| (application.name.clone(), file)));
    slot.insert(application);
  }

  Ok(Found { applications, icon })
}

fn read_application(
  path: &Path,
  services: &mut impl DiscoveryServices,
) -> Result<Option<Application>, Never> {
  let said = match filesystem::read_text(path).run(services.files()) {
    Ok(said) => said,
    Err(_unreadable) => return Ok(None),
  };

  entry::read_with(&said, services.programs(), |programs, word| {
    installed(word).run(programs)
  })
}

fn said_at(at: Option<PathBuf>, files: &mut impl Reader) -> Result<String, Never> {
  let at_3 = match at {
    Some(at_2) => at_2,
    None => return Ok(String::new()),
  };

  match console_operating_system_atomic_writes::text_or_empty(&at_3).run(files) {
    Ok(said) => Ok(said),
    Err(fault) => {
      console_core_logging::warn!("could not read saved applications or counts: {fault}");

      Ok(String::new())
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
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

  let Ok(said) = cache::serialize(applications, icon);

  refresh_cache(&at, &said, services.files())
}

fn refresh_cache(
  at: &Path,
  said: &str,
  files: &mut (impl FileSystem + Writer),
) -> Result<(), Never> {
  match filesystem::read_text(at).run(files) {
    Ok(before) => match before.as_str().cmp(said) {
      core::cmp::Ordering::Equal => return Ok(()),
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
    },
    Err(fault) => console_core_logging::debug!("refreshing the saved application list: {fault}"),
  }

  remember(at, said, files)
}

fn remember(at: &Path, said: &str, files: &mut impl Writer) -> Result<(), Never> {
  match console_operating_system_atomic_writes::whole_with_folders(at, said.as_bytes()).run(files) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("could not keep {}: {fault}", at.display()),
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
pub fn load_counts<Dependency: DiscoveryServices>()
-> impl Effect<BTreeMap<String, u64>, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(at) = counts_at().run(services.places());
    let Ok(said) = said_at(at, services.files());

    counts::read(&said)
  }
}

pub fn arguments(application: &Application) -> Result<Option<Vec<String>>, Never> {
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

  let launched = match LaunchMode::from(application.terminal) {
    LaunchMode::Terminal => {
      let Ok(terminal) = crate::launch::in_terminal(arguments);

      terminal
    }
    LaunchMode::Direct => arguments,
  };

  console_core_logging::info!("chose {}: {}", application.name, launched.join(" "));

  Ok(Some(launched))
}

#[must_use = "this effect does nothing until it is run"]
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
