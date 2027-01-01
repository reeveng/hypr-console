//! Common package catalogue and transactions for the supported managers.

use console_core_schema::{Identity, Schema};
use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::PathBuf;
use std::process::Command;

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_device_external_programs::{Effect, Installed, LocalPrograms, Programs};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_search::{Match, Query, Term};

use crate::user::{self, Installable, Profile, ProfileEntry};
use crate::{flatpak, system, tools};

mod installation;
mod problem;
pub use installation::InstallationKey;
pub use problem::Problem;

pub trait PackageServices {
  type Nix: user::NixService;
  type Pacman: system::PacmanService;
  type Flatpak: Programs;
  type Mise: tools::ToolService;
  type Files: filesystem::FileSystem;

  fn nix(&mut self) -> &mut Self::Nix;

  fn pacman(&mut self) -> &mut Self::Pacman;

  fn flatpak(&mut self) -> &mut Self::Flatpak;

  fn mise(&mut self) -> &mut Self::Mise;

  fn files(&mut self) -> &mut Self::Files;
}

pub struct LocalPackages {
  nix: user::LocalNix,
  pacman: system::LocalPacman,
  flatpak: LocalPrograms,
  mise: tools::LocalTools,
  files: LocalFiles,
}

impl LocalPackages {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| {
      Ok(Self {
        nix: user::LocalNix::default(),
        pacman: system::LocalPacman::default(),
        flatpak: LocalPrograms,
        mise: tools::LocalTools::default(),
        files: LocalFiles,
      })
    }
  }
}

impl PackageServices for LocalPackages {
  type Nix = user::LocalNix;
  type Pacman = system::LocalPacman;
  type Flatpak = LocalPrograms;
  type Mise = tools::LocalTools;
  type Files = LocalFiles;

  fn nix(&mut self) -> &mut Self::Nix {
    &mut self.nix
  }

  fn pacman(&mut self) -> &mut Self::Pacman {
    &mut self.pacman
  }

  fn flatpak(&mut self) -> &mut Self::Flatpak {
    &mut self.flatpak
  }

  fn mise(&mut self) -> &mut Self::Mise {
    &mut self.mise
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, console_core_words::Words)]
#[schema(label)]
pub enum Manager {
  #[words(label = "pacman")]
  Pacman,
  #[words(label = "Flatpak")]
  Flatpak,
  #[words(label = "mise")]
  Mise,
  #[words(label = "Nixpkgs")]
  Nix,
  #[words(label = "AUR")]
  Aur,
}

impl Manager {
  pub const ALL: [Self; 5] = [
    Self::Pacman,
    Self::Flatpak,
    Self::Mise,
    Self::Nix,
    Self::Aur,
  ];

  fn selected(self, requested: Option<Self>) -> Result<Option<Self>, Never> {
    match requested {
      None => Ok(Some(self)),
      Some(manager) => Identity::SCHEMA.when_equivalent(&self, &manager, || self),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn availability<Services: PackageServices>(
    self,
  ) -> impl Effect<Installed, Never, Services> {
    move |services: &mut Services| match self {
      Self::Nix => user::availability().run(services.nix()),
      Self::Pacman => system::applications::availability().run(services.pacman()),
      Self::Flatpak => flatpak::availability().run(services.flatpak()),
      Self::Mise => tools::applications::availability().run(services.mise()),
      Self::Aur => system::applications::aur_availability().run(services.pacman()),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn search_remote<Services: PackageServices>(
    self,
    query: &str,
  ) -> impl Effect<Matches, io::Error, Services> {
    move |services: &mut Services| match self {
      Self::Nix => {
        let packages = user::search(query).run(services.nix())?;
        let Ok(results) = nix_results(packages, query);

        Ok(results)
      }
      Self::Aur => aur_results(services, query),
      Self::Pacman | Self::Flatpak | Self::Mise => Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "This manager uses the cached catalogue.",
      )),
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
  Nix(Installable),
  Pacman(String),
  Aur(String),
  Flatpak(flatpak::Reference),
  Mise {
    tool: String,
    version: Option<String>,
  },
}

impl Source {
  pub fn name(&self) -> Result<&str, Never> {
    Ok(match self {
      Self::Nix(package) => &package.attribute,
      Self::Pacman(name) | Self::Aur(name) => name,
      Self::Flatpak(package) => &package.id,
      Self::Mise { tool, .. } => tool,
    })
  }

  pub fn manager(&self) -> Result<Manager, Never> {
    Ok(match self {
      Self::Nix(_) => Manager::Nix,
      Self::Pacman(_) => Manager::Pacman,
      Self::Aur(_) => Manager::Aur,
      Self::Flatpak(_) => Manager::Flatpak,
      Self::Mise { .. } => Manager::Mise,
    })
  }

  pub fn label(&self) -> Result<&'static str, Never> {
    match self {
      Self::Nix(_) => Ok("Nix"),
      Self::Flatpak(reference) => Ok(match reference.installation {
        flatpak::Installation::User => "Flatpak (user)",
        flatpak::Installation::System => "Flatpak (system)",
      }),
      Self::Pacman(_) | Self::Aur(_) | Self::Mise { .. } => {
        let Ok(manager) = self.manager();
        manager.label()
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn install<Services: PackageServices>(
    &self,
    profile: &Profile,
    terminal: impl FnOnce() -> io::Result<Command>,
  ) -> impl Effect<(), io::Error, Services> {
    move |services: &mut Services| match self {
      Self::Nix(installable) => profile.install(installable).run(services.nix()),
      Self::Pacman(name) => {
        system::applications::change(name, system::applications::Change::Install)
          .run(services.pacman())
      }
      Self::Aur(name) => install_aur(name, services, terminal),
      Self::Flatpak(reference) => reference.install().run(services.flatpak()),
      Self::Mise { tool, .. } => tools::applications::install(tool).run(services.mise()),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn remove<Services: PackageServices>(
    &self,
    profile: &Profile,
    entry: Option<&ProfileEntry>,
  ) -> impl Effect<(), io::Error, Services> {
    move |services: &mut Services| match (self, entry) {
      (Self::Nix(_), Some(profile_entry)) => profile.remove(profile_entry).run(services.nix()),
      (Self::Nix(_), None) => Err(io::Error::other("No Nix profile entry was found.")),
      (Self::Pacman(name) | Self::Aur(name), _) => {
        system::applications::change(name, system::applications::Change::Remove)
          .run(services.pacman())
      }
      (Self::Flatpak(reference), _) => reference.remove().run(services.flatpak()),
      (Self::Mise { tool, version }, _) => remove_mise(tool, version, services),
    }
  }
}

fn install_aur<Services: PackageServices>(
  name: &str,
  services: &mut Services,
  terminal: impl FnOnce() -> io::Result<Command>,
) -> io::Result<()> {
  let command = terminal()?;

  system::applications::aur_install(name, command).run(services.pacman())
}

fn remove_mise<Services: PackageServices>(
  tool: &str,
  version: &Option<String>,
  services: &mut Services,
) -> io::Result<()> {
  match version {
    Some(version_2) => tools::applications::remove(tool, tools::applications::Version(version_2))
      .run(services.mise()),
    None => Err(io::Error::other("No installed mise version was selected.")),
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
  pub source: Source,
  pub title: String,
  pub description: String,
  pub version: String,
}

impl Package {
  fn keywords(&self) -> Result<Term, Never> {
    let Ok(name) = self.source.name();
    Term::new(&format!("{name} {} {}", self.title, self.description))
  }
}

#[doc = "Each literal word must occur in the package name, title or description."]
#[doc = "Prepare once per query. Empty input leaves an existing list unfiltered."]
pub struct PackageFilter {
  words: Vec<Query>,
}

impl PackageFilter {
  pub fn new(text: &str) -> Result<Self, Never> {
    let words = text
      .split_whitespace()
      .map(|word| {
        let Ok(query) = Query::new(word);
        query
      })
      .collect();
    Ok(Self { words })
  }

  pub fn matching<P: Borrow<Package>>(&self, package: P) -> Result<Option<P>, Never> {
    match self.words.as_slice() {
      [] => return Ok(Some(package)),
      [_, ..] => {}
    }

    let Ok(keywords) = package.borrow().keywords();
    let Ok(found) = self.matches(&keywords);

    Ok(match found {
      Match::Found => Some(package),
      Match::Absent => None,
    })
  }

  fn indexed<'a>(
    &self,
    (keywords, package): &'a (Term, Package),
  ) -> Result<Option<&'a Package>, Never> {
    let Ok(found) = self.matches(keywords);
    Ok(match found {
      Match::Found => Some(package),
      Match::Absent => None,
    })
  }

  fn matches(&self, keywords: &Term) -> Result<Match, Never> {
    for word in &self.words {
      let Ok(found) = word.matches(keywords);

      match found {
        Match::Found => {}
        Match::Absent => return Ok(Match::Absent),
      }
    }

    Ok(Match::Found)
  }
}

#[derive(Default)]
pub struct Matches {
  pub packages: Vec<Package>,
  pub total: u32,
}

pub struct Registered {
  pub package: Package,
  pub launcher: Option<PathBuf>,
}

type PackageIndex = BTreeMap<Manager, Vec<(Term, Package)>>;

#[derive(Default)]
pub struct Available {
  cached: PackageIndex,
  arch_packages: BTreeSet<String>,
}

impl Available {
  #[must_use = "this effect does nothing until it is run"]
  pub fn read<Services: PackageServices>() -> impl Effect<Self, Never, Services> {
    move |services: &mut Services| {
      let Ok(detected) = Catalogue::detecting().run(services);
      let mut available = Self::default();

      for manager in detected.managers {
        let Ok(()) = match manager {
          Manager::Pacman => available.arch(services),
          Manager::Flatpak => available.flatpak(services),
          Manager::Mise => available.mise(services),
          Manager::Nix | Manager::Aur => Ok(()),
        };
      }

      Ok(available)
    }
  }
}

#[derive(Default)]
pub struct Catalogue {
  managers: Vec<Manager>,
  pub installed: Vec<Registered>,
  cached: PackageIndex,
  arch_packages: BTreeSet<String>,
  available: Available,
}

impl Catalogue {
  #[must_use = "this effect does nothing until it is run"]
  pub fn detecting<Services: PackageServices>() -> impl Effect<Self, Never, Services> {
    move |services: &mut Services| {
      let mut managers = Vec::new();

      for source in Manager::ALL {
        let Ok(available) = source.availability().run(services);

        match available {
          Installed::Yes => managers.push(source),
          Installed::No => {}
        }
      }

      Ok(Self {
        managers,
        ..Self::default()
      })
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn read<Services: PackageServices>() -> impl Effect<Self, Never, Services> {
    move |services: &mut Services| {
      let Ok(mut catalogue) = Self::read_installed().run(services);
      let Ok(available) = Available::read().run(services);
      let Ok(()) = catalogue.set_available(available);
      Ok(catalogue)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn read_installed<Services: PackageServices>() -> impl Effect<Self, Never, Services> {
    move |services: &mut Services| {
      let Ok(mut catalogue) = Self::detecting().run(services);

      for manager in catalogue.managers.clone() {
        match manager {
          Manager::Pacman => {
            let Ok(()) = arch(services, &mut catalogue);
          }
          Manager::Flatpak => {
            let Ok(()) = flatpaks(services, &mut catalogue);
          }
          Manager::Mise => {
            let Ok(()) = mise_tools(services, &mut catalogue);
          }
          Manager::Nix | Manager::Aur => {}
        }
      }

      Ok(catalogue)
    }
  }

  pub fn set_available(&mut self, available: Available) -> Result<(), Never> {
    self.available = available;
    Ok(())
  }

  pub fn update_installed(&mut self, mut inventory: Self) -> Result<(), Never> {
    inventory.available = std::mem::take(&mut self.available);
    *self = inventory;
    Ok(())
  }

  pub fn managers(&self) -> Result<&[Manager], Never> {
    Ok(&self.managers)
  }

  pub fn remote_managers(&self) -> Result<impl Iterator<Item = Manager> + '_, Never> {
    Ok(
      self
        .managers
        .iter()
        .copied()
        .flat_map(|manager| match manager {
          Manager::Nix | Manager::Aur => Some(manager),
          Manager::Pacman | Manager::Flatpak | Manager::Mise => None,
        }),
    )
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn search<Services: PackageServices>(
    &self,
    manager: Manager,
    query: &str,
  ) -> impl Effect<Matches, io::Error, Services> {
    move |services: &mut Services| match manager {
      Manager::Nix | Manager::Aur => manager.search_remote(query).run(services),
      Manager::Pacman | Manager::Flatpak | Manager::Mise => {
        let Ok(results) = self.cached_matches(query, Some(manager));

        Ok(results)
      }
    }
  }

  pub fn cached_matches(&self, query: &str, manager: Option<Manager>) -> Result<Matches, Never> {
    match query.trim() {
      "" => return Ok(Matches::default()),
      _ => {}
    }

    let Ok(filter) = PackageFilter::new(query);
    let installed: BTreeSet<_> = self
      .installed
      .iter()
      .flat_map(|row| {
        let Ok(identity) = AvailableIdentity::of(&row.package.source);
        identity
      })
      .collect();
    let local = self
      .cached
      .iter()
      .flat_map(|(source, rows)| {
        let Ok(selected) = source.selected(manager);
        selected.map(|_| rows)
      })
      .flatten();
    let available = self
      .managers
      .iter()
      .flat_map(|source| {
        let Ok(selected) = source.selected(manager);
        selected.and_then(|key| self.available.cached.get(&key))
      })
      .flatten();
    let offers = available
      .flat_map(|row| {
        let Ok(matched) = filter.indexed(row);
        matched
      })
      .flat_map(|package| {
        let Ok(offer) = self.offer(package, &installed);
        offer
      });
    let candidates = local
      .flat_map(|row| {
        let Ok(matched) = filter.indexed(row);
        matched
      })
      .chain(offers)
      .collect();
    rank(candidates, query)
  }

  fn offer<'a>(
    &self,
    package: &'a Package,
    installed: &BTreeSet<AvailableIdentity<'_>>,
  ) -> Result<Option<&'a Package>, Never> {
    let present = match &package.source {
      Source::Pacman(name) => self.arch_packages.get(name).map(|_| ()),
      source @ (Source::Nix(_) | Source::Aur(_) | Source::Flatpak(_) | Source::Mise { .. }) => {
        let Ok(identity) = AvailableIdentity::of(source);
        identity.and_then(|key| installed.get(&key).map(|_| ()))
      }
    };

    Ok(match present {
      Some(()) => None,
      None => Some(package),
    })
  }

  pub fn includes(&self, package: &Package) -> Result<Option<()>, Never> {
    let Ok(manager) = package.source.manager();

    let Ok(enabled) = Identity::SCHEMA
      .first_in(&self.managers, &manager)
      .run(&mut ());

    Ok(match (enabled, &package.source) {
      (None, _) => None,
      (Some(_), Source::Aur(name)) => {
        match self
          .arch_packages
          .get(name)
          .or_else(|| self.available.arch_packages.get(name))
        {
          Some(_) => None,
          None => Some(()),
        }
      }
      (
        Some(_),
        Source::Nix(_) | Source::Pacman(_) | Source::Flatpak(_) | Source::Mise { .. },
      ) => Some(()),
    })
  }

  fn index(&mut self, package: Package) -> Result<(), Never> {
    index(&mut self.cached, package)
  }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum AvailableIdentity<'a> {
  Flatpak(flatpak::Installation, &'a str, &'a str),
  Mise(&'a str),
}

impl<'a> AvailableIdentity<'a> {
  fn of(source: &'a Source) -> Result<Option<Self>, Never> {
    Ok(match source {
      Source::Flatpak(app) => Some(Self::Flatpak(app.installation, &app.id, &app.branch)),
      Source::Mise { tool, .. } => Some(Self::Mise(tool)),
      Source::Nix(_) | Source::Pacman(_) | Source::Aur(_) => None,
    })
  }
}

fn index(index: &mut PackageIndex, package: Package) -> Result<(), Never> {
  let Ok(manager) = package.source.manager();
  let Ok(keywords) = package.keywords();
  index.entry(manager).or_default().push((keywords, package));
  Ok(())
}

pub fn name_in_profile(entry: &ProfileEntry) -> Result<Package, Never> {
  let Ok(installable) = Installable::nixpkgs(&entry.attribute);

  Ok(Package {
    source: Source::Nix(installable),
    title: entry.attribute.clone(),
    description: String::new(),
    version: String::new(),
  })
}

fn aur_results(services: &mut impl PackageServices, query: &str) -> io::Result<Matches> {
  match ::core::cmp::PartialOrd::partial_cmp(&(query.chars().count()), &(3)) {
    Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {}
    Some(::core::cmp::Ordering::Less) | None => return Ok(Matches::default()),
  }

  let words: Vec<_> = query.split_whitespace().collect();
  let names = system::applications::aur_search(&words).run(services.pacman())?;
  let Ok(installed) = system::installed().run(services.pacman());
  let mut arch: BTreeSet<_> = installed.into_iter().collect();

  match system::applications::repository_versions().run(services.pacman()) {
    Ok(available) => arch.extend(available.into_keys()),
    Err(fault) => console_core_logging::debug!(
      "could not compare AUR results with pacman repositories: {fault}"
    ),
  }

  let packages: Vec<_> = names
    .into_iter()
    .flat_map(|name| match arch.get(&name) {
      Some(_) => None,
      None => Some(name),
    })
    .map(|name| Package {
      source: Source::Aur(name.clone()),
      title: name,
      description: String::new(),
      version: String::new(),
    })
    .collect();
  let Ok(results) = rank(packages, query);

  Ok(results)
}

fn nix_results(entries: Vec<user::SearchMatch>, query: &str) -> Result<Matches, Never> {
  let packages: Vec<_> = entries
    .into_iter()
    .map(|entry| Package {
      source: Source::Nix(entry.installable),
      title: entry.name,
      description: entry.description,
      version: entry.version,
    })
    .collect();

  rank(packages, query)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Relevance {
  Exact,
  Prefix,
  Other,
}

fn rank<T: Borrow<Package>>(mut packages: Vec<T>, query: &str) -> Result<Matches, Never> {
  let lower = query.to_lowercase();
  packages.sort_by_cached_key(|package| {
    let row = package.borrow();
    let Ok(name) = row.source.name();
    let id = name.to_lowercase();
    let title = row.title.to_lowercase();

    let relevance = match (title.strip_prefix(&lower), id.strip_prefix(&lower)) {
      (Some(""), _) | (_, Some("")) => Relevance::Exact,
      (Some(_), _) | (_, Some(_)) => Relevance::Prefix,
      (None, None) => Relevance::Other,
    };
    (relevance, title, id)
  });
  let Ok(total) = fitted::<_, u32>(packages.len());
  packages.truncate(150);

  Ok(Matches {
    packages: packages
      .iter()
      .map(|package| package.borrow().clone())
      .collect(),
    total,
  })
}

struct Details {
  title: String,
  description: String,
  version: String,
}

fn package(source: Source, details: Details) -> Result<Package, Never> {
  Ok(Package {
    source,
    title: details.title,
    description: details.description,
    version: details.version,
  })
}

pub fn desktop_fields(entry: &str) -> Result<BTreeMap<&str, &str>, Never> {
  let mut lines = entry.lines().map(str::trim);

  for line in lines.by_ref() {
    match line {
      "[Desktop Entry]" => break,
      _ => continue,
    }
  }

  let mut fields = BTreeMap::new();

  for line in lines {
    match (line.strip_prefix('['), line.split_once('=')) {
      (Some(_), _) => break,
      (None, None) => continue,
      (None, Some((key, value))) => {
        let _previous = fields.insert(key, value);
      }
    }
  }

  Ok(fields)
}

fn record_arch(
  external: &mut Catalogue,
  versions: &BTreeMap<String, String>,
  desktops: &mut BTreeMap<String, Desktop>,
  name: String,
) -> Result<(), Never> {
  let version = match versions.get(&name) {
    Some(version) => version.clone(),
    None => return Ok(()),
  };
  let source = Source::Pacman(name.clone());
  let (title, description, launcher) = match desktops.remove(&name) {
    Some(app) => (app.title, app.description, Some(app.path)),
    None => (name, String::new(), None),
  };
  let Ok(package) = package(
    source,
    Details {
      title,
      description,
      version,
    },
  );
  let Ok(()) = external.index(package.clone());
  external.installed.push(Registered { package, launcher });

  Ok(())
}

fn arch(services: &mut impl PackageServices, external: &mut Catalogue) -> Result<(), Never> {
  let versions = match system::applications::installed_versions().run(services.pacman()) {
    Ok(versions) => versions,
    Err(fault) => {
      console_core_logging::warn!("could not read pacman inventory: {fault}");
      BTreeMap::new()
    }
  };
  let Ok(explicit) = system::explicit().run(services.pacman());
  external.arch_packages.extend(versions.keys().cloned());
  let mut names: BTreeSet<_> = explicit.into_iter().collect();
  let Ok(mut desktops) = desktop_apps(services);
  names.extend(desktops.keys().cloned());

  for name in names {
    let Ok(()) = record_arch(external, &versions, &mut desktops, name);
  }

  Ok(())
}

impl Available {
  fn arch(&mut self, services: &mut impl PackageServices) -> Result<(), Never> {
    match system::applications::repository_versions().run(services.pacman()) {
      Ok(available) => {
        self.arch_packages.extend(available.keys().cloned());

        for (name, version) in available {
          let Ok(package) = package(
            Source::Pacman(name.clone()),
            Details {
              title: name,
              description: String::new(),
              version,
            },
          );
          let Ok(()) = index(&mut self.cached, package);
        }
      }
      Err(fault) => console_core_logging::warn!("could not read pacman repositories: {fault}"),
    }

    Ok(())
  }
}

struct Desktop {
  title: String,
  description: String,
  path: std::path::PathBuf,
}

pub enum DesktopVisibility {
  ListedApplication,
  HiddenOrUnsupported,
}

fn desktop_text(
  services: &mut impl PackageServices,
  path: &std::path::Path,
) -> Result<Option<String>, Never> {
  match filesystem::read_text(path).run(services.files()) {
    Ok(text) => Ok(Some(text)),
    Err(fault) => {
      console_core_logging::debug!("{}: {fault}", path.display());
      Ok(None)
    }
  }
}

pub fn listed(fields: &BTreeMap<&str, &str>) -> Result<DesktopVisibility, Never> {
  match fields.get("Type") {
    Some(&"Application") => {}
    Some(_) | None => return Ok(DesktopVisibility::HiddenOrUnsupported),
  }

  for key in ["Hidden", "NoDisplay", "Terminal"] {
    match fields.get(key) {
      Some(&"true") => return Ok(DesktopVisibility::HiddenOrUnsupported),
      Some(_) | None => {}
    }
  }

  Ok(DesktopVisibility::ListedApplication)
}

fn comment_of(fields: &BTreeMap<&str, &str>) -> Result<String, Never> {
  Ok(match fields.get("Comment") {
    Some(comment) => (*comment).to_owned(),
    None => String::new(),
  })
}

fn named_desktop(fields: &BTreeMap<&str, &str>, path: PathBuf) -> Result<Option<Desktop>, Never> {
  Ok(match fields.get("Name") {
    Some(title) => Some(Desktop {
      title: (*title).to_owned(),
      description: {
        let Ok(answer) = comment_of(fields);

        answer
      },
      path,
    }),
    None => None,
  })
}

fn listed_desktop(text: &str, path: PathBuf) -> Result<Option<Desktop>, Never> {
  let Ok(fields) = desktop_fields(text);
  let Ok(visibility) = listed(&fields);

  match visibility {
    DesktopVisibility::ListedApplication => named_desktop(&fields, path),
    DesktopVisibility::HiddenOrUnsupported => Ok(None),
  }
}

fn desktop_app(
  services: &mut impl PackageServices,
  path: PathBuf,
) -> Result<Option<Desktop>, Never> {
  let Ok(text) = desktop_text(services, &path);

  match text {
    Some(text_2) => listed_desktop(&text_2, path),
    None => Ok(None),
  }
}

fn desktop_apps(services: &mut impl PackageServices) -> Result<BTreeMap<String, Desktop>, Never> {
  let mut apps = BTreeMap::new();
  let files = match system::applications::desktop_entries().run(services.pacman()) {
    Ok(files) => files,
    Err(fault) => {
      console_core_logging::warn!("could not read pacman desktop entries: {fault}");
      return Ok(apps);
    }
  };

  for (owner, path) in files {
    let Ok(app) = desktop_app(services, path);

    match app {
      Some(app_2) => {
        apps.entry(owner).or_insert(app_2);
      }
      None => {}
    }
  }

  Ok(apps)
}

fn flatpaks(services: &mut impl PackageServices, external: &mut Catalogue) -> Result<(), Never> {
  for installation in [flatpak::Installation::User, flatpak::Installation::System] {
    let installed = match flatpak::applications(installation, flatpak::Listing::Installed)
      .run(services.flatpak())
    {
      Ok(installed) => installed,
      Err(fault) => {
        console_core_logging::warn!("could not read installed Flatpaks: {fault}");
        continue;
      }
    };

    for app in installed {
      let Ok(package) = flatpak_package(app);
      let Ok(()) = external.index(package.clone());
      external.installed.push(Registered {
        package,
        launcher: None,
      });
    }
  }

  Ok(())
}

fn flatpak_package(app: flatpak::Application) -> Result<Package, Never> {
  let detail = format!("{} ({})", app.reference.remote, app.reference.branch);
  package(
    Source::Flatpak(app.reference),
    Details {
      title: app.title,
      description: detail,
      version: app.version,
    },
  )
}

fn mise_tools(
  services: &mut impl PackageServices,
  external: &mut Catalogue,
) -> Result<(), Never> {
  match tools::applications::installed_versions().run(services.mise()) {
    Ok(installed) => {
      for (tool, version) in installed {
        let source = Source::Mise {
          tool: tool.clone(),
          version: Some(version.clone()),
        };
        let Ok(package) = package(
          source,
          Details {
            title: tool,
            description: String::new(),
            version,
          },
        );
        let Ok(()) = external.index(package.clone());
        external.installed.push(Registered {
          package,
          launcher: None,
        });
      }
    }
    Err(fault) => console_core_logging::warn!("could not read installed mise tools: {fault}"),
  }

  Ok(())
}

impl Available {
  fn flatpak(&mut self, services: &mut impl PackageServices) -> Result<(), Never> {
    for installation in [flatpak::Installation::User, flatpak::Installation::System] {
      match flatpak::applications(installation, flatpak::Listing::Available)
        .run(services.flatpak())
      {
        Ok(available) => {
          for app in available {
            let Ok(package) = flatpak_package(app);
            let Ok(()) = index(&mut self.cached, package);
          }
        }
        Err(fault) => console_core_logging::warn!("could not read Flatpak catalogue: {fault}"),
      }
    }

    Ok(())
  }

  fn mise(&mut self, services: &mut impl PackageServices) -> Result<(), Never> {
    match tools::applications::registry().run(services.mise()) {
      Ok(available) => {
        for tool in available {
          let source = Source::Mise {
            tool: tool.clone(),
            version: None,
          };
          let Ok(package) = package(
            source,
            Details {
              title: tool,
              description: String::new(),
              version: String::new(),
            },
          );
          let Ok(()) = index(&mut self.cached, package);
        }
      }
      Err(fault) => console_core_logging::warn!("could not read mise registry: {fault}"),
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn cached_and_unindexed_packages_match_the_same_literal_words() {
    let package = Package {
      source: Source::Pacman("ink-tool".to_owned()),
      title: "Éditeur".to_owned(),
      description: "Draw vector art".to_owned(),
      version: "version-only".to_owned(),
    };
    let mut catalogue = Catalogue::default();
    let Ok(()) = catalogue.index(package.clone());

    for (text, expected) in [
      ("  VeCt\téDIT\nK-TO ", Some(&package)),
      ("draw DRAW", Some(&package)),
      ("art -tool", Some(&package)),
      ("draw missing", None),
      ("version-only", None),
      ("ink.*", None),
    ] {
      let Ok(filter) = PackageFilter::new(text);
      let Ok(direct) = filter.matching(&package);
      let Ok(cached) = catalogue.cached_matches(text, None);
      assert_eq!(direct, expected, "{text}");
      assert_eq!(
        cached.packages.iter().collect::<Vec<_>>(),
        expected.as_slice(),
        "{text}"
      );
    }

    let Ok(blank) = PackageFilter::new(" \t");
    assert_eq!(blank.matching(&package), Ok(Some(&package)));
    let Ok(empty) = catalogue.cached_matches(" \t", None);
    assert_eq!(empty.total, 0);
    assert!(empty.packages.is_empty());
  }

  #[test]
  fn browse_cache_prefers_current_installed_versions_and_survives_inventory_refresh() {
    let available_tool = Package {
      source: Source::Mise {
        tool: "node".to_owned(),
        version: None,
      },
      title: "node".to_owned(),
      description: String::new(),
      version: String::new(),
    };
    let installed_tool = Package {
      source: Source::Mise {
        tool: "node".to_owned(),
        version: Some("24".to_owned()),
      },
      version: "24".to_owned(),
      ..available_tool.clone()
    };
    let mut catalogue = Catalogue {
      managers: vec![Manager::Mise],
      ..Catalogue::default()
    };
    let mut available = Available::default();
    let Ok(()) = index(&mut available.cached, available_tool.clone());
    let Ok(()) = catalogue.set_available(available);
    let Ok(before) = catalogue.cached_matches("node", None);
    assert_eq!(
      before.packages.as_slice(),
      std::slice::from_ref(&available_tool)
    );

    let mut installed = Catalogue {
      managers: vec![Manager::Mise],
      installed: vec![Registered {
        package: installed_tool.clone(),
        launcher: None,
      }],
      ..Catalogue::default()
    };
    let Ok(()) = installed.index(installed_tool.clone());
    let Ok(()) = catalogue.update_installed(installed);
    let Ok(after) = catalogue.cached_matches("node", None);
    assert_eq!(after.packages, [installed_tool]);

    let Ok(()) = catalogue.update_installed(Catalogue {
      managers: vec![Manager::Mise],
      ..Catalogue::default()
    });
    let Ok(removed) = catalogue.cached_matches("node", None);
    assert_eq!(removed.packages, [available_tool]);
  }

  #[test]
  fn providers_return_the_same_result_type_and_keep_their_package_identity() -> io::Result<()> {
    let mut catalogue = Catalogue::default();
    let pacman = Package {
      source: Source::Pacman("zen-browser-bin".to_owned()),
      title: "Zen Browser".to_owned(),
      description: String::new(),
      version: "1.24.2b-1".to_owned(),
    };
    let flatpak = Package {
      source: Source::Flatpak(flatpak::Reference {
        id: "app.zen_browser.zen".to_owned(),
        branch: "stable".to_owned(),
        remote: "flathub".to_owned(),
        installation: flatpak::Installation::User,
      }),
      title: "Zen Browser".to_owned(),
      description: String::new(),
      version: "1.24.2b".to_owned(),
    };
    let Ok(()) = catalogue.index(pacman.clone());
    let Ok(()) = catalogue.index(flatpak.clone());
    let system = LocalPackages::run(catalogue.search(Manager::Pacman, "zen"))?;
    let user = LocalPackages::run(catalogue.search(Manager::Flatpak, "zen"))?;
    let Ok(all) = catalogue.cached_matches("zen browser", None);

    assert_eq!(system.packages, [pacman]);
    assert_eq!(user.packages, [flatpak]);
    assert_eq!(all.total, 2);

    Ok(())
  }
}
