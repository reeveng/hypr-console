//! Machine-readable Nix commands and transactions for a caller-supplied profile.

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use console_operating_system_atomic_writes::{LocalFiles, filesystem, open_lock_file, run_shared};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{
  Effect, Installed, LocalPrograms, Program, Programs, installed,
};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_device_locations::{Base, LocalPlaces, Locations};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

pub trait NixService {
  type Programs: Programs;
  type Places: Locations;

  fn programs(&mut self) -> &mut Self::Programs;

  fn locations(&mut self) -> &mut Self::Places;

  fn inspect_profile(&mut self, at: &Path) -> io::Result<()>;

  fn lock_profile(&mut self, profile: &Profile) -> io::Result<File>;
}

pub struct LocalNix {
  programs: LocalPrograms,
  places: LocalPlaces,
}

impl Default for LocalNix {
  fn default() -> Self {
    Self {
      programs: LocalPrograms,
      places: LocalPlaces,
    }
  }
}

impl LocalNix {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl NixService for LocalNix {
  type Programs = LocalPrograms;
  type Places = LocalPlaces;

  fn programs(&mut self) -> &mut Self::Programs {
    &mut self.programs
  }

  fn locations(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn inspect_profile(&mut self, at: &Path) -> io::Result<()> {
    LocalFiles::run(filesystem::link_metadata(at)).map(drop)
  }

  fn lock_profile(&mut self, profile: &Profile) -> io::Result<File> {
    profile.lock_locally()
  }
}

#[derive(Clone, Debug)]
pub struct Installable {
  pub attribute: String,
  reference: String,
}

impl PartialEq for Installable {
  fn eq(&self, other: &Self) -> bool {
    self.attribute == other.attribute
  }
}

impl Eq for Installable {}

impl PartialOrd for Installable {
  fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
    Some(self.cmp(other))
  }
}

impl Ord for Installable {
  fn cmp(&self, other: &Self) -> Ordering {
    self.attribute.cmp(&other.attribute)
  }
}

impl Installable {
  pub fn attribute_path(&self) -> Result<&str, Never> {
    Ok(match self.reference.strip_prefix("nixpkgs#") {
      Some(path) => path,
      None => &self.attribute,
    })
  }

  pub fn from_attribute_path(path: &str) -> Result<Self, Never> {
    let Ok(attribute) = short_attribute(path);
    Ok(Self {
      attribute: attribute.to_owned(),
      reference: format!("nixpkgs#{path}"),
    })
  }

  #[must_use]
  pub fn nixpkgs(attribute: &str) -> Result<Self, Never> {
    Ok(Self {
      attribute: attribute.to_owned(),
      reference: format!("nixpkgs#{attribute}"),
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn estimate<Service: NixService>(&self) -> impl Effect<Estimate, io::Error, Service> {
    move |nix: &mut Service| {
      let Ok(mut command) = command();
      let response = nix.programs().capture(
        command
          .args([
            "--option",
            "connect-timeout",
            "5",
            "--option",
            "download-attempts",
            "1",
          ])
          .args(["build", "--dry-run", "--no-link", "--", &self.reference]),
      )?;

      match response.status.code() {
        Some(0) => {
          let diagnostic = std::str::from_utf8(&response.stderr).map_err(io::Error::other)?;
          let Ok(estimate) = estimate_from(diagnostic);
          Ok(estimate)
        }
        Some(_) | None => checked(response).map(|_| Estimate::Unavailable),
      }
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Estimate {
  Present,
  Fetch { download: String, unpacked: String },
  RequiresBuild,
  Unavailable,
}

fn estimate_from(diagnostic: &str) -> Result<Estimate, Never> {
  let required = diagnostic
    .lines()
    .any(|line| line.ends_with("will be built:"))
    .then_some(Estimate::RequiresBuild);

  match required {
    Some(estimate) => return Ok(estimate),
    None => {}
  }

  let sizes = diagnostic.lines().find_map(|line| {
    let (_, totals) = line.split_once(" will be fetched (")?;
    let sizes = totals.strip_suffix(" unpacked):")?;
    sizes.split_once(" download, ")
  });

  estimate_from_with_sizes(diagnostic, sizes)
}

fn estimate_from_with_sizes(
  diagnostic: &str,
  sizes: Option<(&str, &str)>,
) -> Result<Estimate, Never> {
  Ok(match sizes {
    Some((download, unpacked)) => Estimate::Fetch {
      download: download.to_owned(),
      unpacked: unpacked.to_owned(),
    },
    None => match diagnostic.trim() {
      "" => Estimate::Present,
      _ => Estimate::Unavailable,
    },
  })
}

pub struct SearchMatch {
  pub installable: Installable,
  pub name: String,
  pub description: String,
  pub version: String,
}

#[derive(Clone, Debug)]
pub struct ProfileEntry {
  name: String,
  pub attribute: String,
  pub outputs: Vec<PathBuf>,
  pub activation: Activation,
}

#[must_use = "this effect does nothing until it is run"]
pub fn installed_size<Service: NixService>(
  outputs: &[PathBuf],
) -> impl Effect<u64, io::Error, Service> {
  move |nix: &mut Service| {
    match outputs {
      [] => return Err(io::Error::other("Nix profile entry has no store outputs")),
      [_, ..] => {}
    }

    let Ok(mut query) = command();
    let output = nix
      .programs()
      .capture(query.args(["path-info", "--size", "--"]).args(outputs))?;
    let bytes = checked(output)?;
    let sizes = std::str::from_utf8(&bytes).map_err(io::Error::other)?;
    sum_sizes(sizes)
  }
}

fn sum_sizes(sizes: &str) -> io::Result<u64> {
  let mut sizes_by_path = sizes.lines().map(|line| {
    let (_, bytes) = line
      .rsplit_once('\t')
      .ok_or_else(|| io::Error::other("Missing Nix store path size"))?;
    bytes.trim().parse::<u64>().map_err(io::Error::other)
  });
  let first = match sizes_by_path.next() {
    Some(bytes) => bytes?,
    None => return Err(io::Error::other("Nix returned no store path sizes")),
  };

  sizes_by_path.try_fold(first, |total, size| {
    let bytes = size?;
    total
      .checked_add(bytes)
      .ok_or_else(|| io::Error::other("Nix path sizes exceed the supported range"))
  })
}

#[derive(Clone)]
pub struct Profile {
  path: PathBuf,
}

enum Installation {
  Present,
  Absent,
}

impl From<bool> for Installation {
  fn from(installed: bool) -> Self {
    match installed {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

impl Profile {
  #[must_use]
  pub fn at(path: PathBuf) -> Result<Self, Never> {
    Ok(Self { path })
  }

  #[must_use]
  fn command(&self, action: &str) -> core::result::Result<Command, Never> {
    let Ok(mut command) = command();
    command
      .args(["profile", action, "--profile"])
      .arg(&self.path);
    Ok(command)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn list<Service: NixService>(&self) -> impl Effect<Vec<ProfileEntry>, io::Error, Service> {
    move |nix: &mut Service| {
      match nix.inspect_profile(&self.path) {
        Ok(_metadata) => {}
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
          ::core::cmp::Ordering::Equal => return Ok(Vec::new()),
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
        },
      }

      let Ok(mut command) = self.command("list");
      let response = nix.programs().capture(command.arg("--json"))?;
      let bytes = checked(response)?;
      profile_entries(&bytes)
    }
  }

  fn lock_locally(&self) -> io::Result<File> {
    let lock_path = self.profile_lock_path()?;
    let lock = LocalFiles::run(open_lock_file(&lock_path))?;
    run_shared(filesystem::try_lock(), &lock).map_err(|fault| match fault {
      TryLockError::WouldBlock => {
        io::Error::other("Another store window is changing your packages.")
      }
      TryLockError::Error(other) => other,
    })?;

    Ok(lock)
  }

  fn profile_lock_path(&self) -> io::Result<PathBuf> {
    let directory = self
      .path
      .parent()
      .ok_or_else(|| io::Error::other("Invalid Nix profile path"))?;
    let file = self
      .path
      .file_name()
      .ok_or_else(|| io::Error::other("Invalid Nix profile path"))?;
    let mut lock_name = file.to_os_string();
    lock_name.push(".lock");
    let lock_path = self.path.with_file_name(lock_name);
    LocalFiles::run(filesystem::create_folders(directory))?;
    Ok(lock_path)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn install<Service: NixService>(
    &self,
    package: &Installable,
  ) -> impl Effect<(), io::Error, Service> {
    move |nix: &mut Service| {
      let _lock = nix.lock_profile(self)?;
      let installed = self.installed(package, nix)?;

      match installed {
        Installation::Present => return Ok(()),
        Installation::Absent => {}
      }

      let Ok(mut command) = self.command("install");
      let response = nix
        .programs()
        .capture(command.arg("--").arg(&package.reference))?;

      match checked(response) {
        Ok(_) => Ok(()),
        Err(fault) => match self.installed(package, nix) {
          Ok(Installation::Present) => {
            console_core_logging::warn!(
              "Nix reported an error after installing {}: {fault}",
              package.attribute
            );
            Ok(())
          }
          Ok(Installation::Absent) | Err(_) => Err(fault),
        },
      }
    }
  }

  fn installed(
    &self,
    package: &Installable,
    nix: &mut impl NixService,
  ) -> io::Result<Installation> {
    let rows = self.list().run(nix)?;
    Ok(Installation::from(
      rows.iter().any(|row| row.attribute == package.attribute),
    ))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn remove<Service: NixService>(
    &self,
    package: &ProfileEntry,
  ) -> impl Effect<(), io::Error, Service> {
    move |nix: &mut Service| {
      let _lock = nix.lock_profile(self)?;
      let current = self.list().run(nix)?;
      let listed = current
        .iter()
        .find(|row| row.attribute == package.attribute);

      match listed {
        Some(row) => {
          match row.outputs.cmp(&package.outputs) {
            std::cmp::Ordering::Equal => {}
            std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
              return Err(io::Error::other(
                "The package changed. Open its details and try again.",
              ));
            }
          }

          let Ok(mut command) = self.command("remove");
          let response = nix.programs().capture(command.arg("--").arg(&row.name))?;
          checked(response)?;
        }
        None => {}
      }

      Ok(())
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn check_daemon_store<Service: NixService>() -> impl Effect<(), io::Error, Service> {
  move |nix: &mut Service| {
    let Ok(mut command) = Program::Nix.command();
    let output = nix
      .programs()
      .capture(command.args(["--store", "daemon", "store", "info"]))?;
    let _info = checked(output)?;

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn availability<Service: NixService>() -> impl Effect<Installed, Never, Service> {
  move |nix: &mut Service| {
    let Ok(name) = Program::Nix.name();

    installed(name).run(nix.programs())
  }
}

pub fn build_browser_engines(
  source: &Path,
  engines: &str,
  link: &Path,
) -> Result<Command, Never> {
  let Ok(mut build) = command();
  build
    .args(["build", "--file"])
    .arg(source.join("nix/browser-engines.nix"))
    .args(["--arg", "engines", engines, "--out-link"])
    .arg(link);
  Ok(build)
}

pub struct TestBuild<'a> {
  pub file: &'a Path,
  pub attribute: &'a str,
  pub panel_filter: Option<&'a str>,
}

pub fn build_test(request: TestBuild<'_>) -> Result<Command, Never> {
  let Ok(mut command) = Program::Nix.command();
  let options = request
    .panel_filter
    .into_iter()
    .flat_map(|selection| ["--argstr", "panelFilter", selection]);
  command
    .args([
      "build",
      "--extra-experimental-features",
      "nix-command flakes",
      "--impure",
      "--no-link",
      "--print-build-logs",
      "--print-out-paths",
      "--file",
    ])
    .arg(request.file)
    .args(options)
    .arg(request.attribute);

  Ok(command)
}

#[must_use]
fn command() -> core::result::Result<Command, Never> {
  let Ok(mut command) = Program::Nix.command();
  command
    .args([
      "--extra-experimental-features",
      "nix-command flakes",
      "--log-format",
      "raw",
    ])
    .env("NO_COLOR", "1")
    .stdin(Stdio::null());
  Ok(command)
}

fn checked(response: Output) -> io::Result<Vec<u8>> {
  console_device_external_programs::checked_bytes(response)
}

#[must_use = "this effect does nothing until it is run"]
pub fn search<Service: NixService>(
  query: &str,
) -> impl Effect<Vec<SearchMatch>, io::Error, Service> {
  move |nix: &mut Service| {
    let initial = search_command(query, None, nix)?;
    let Ok(access) = search_access(&initial);
    let response = match access {
      SearchAccess::Available => initial,
      SearchAccess::SystemStoreUnavailable => {
        let Ok(cache) = Base::Cache.ours().run(nix.locations());

        match cache {
          Some(directory) => {
            let store = directory.join("nixpkgs-search");
            search_command(query, Some(&store), nix)?
          }
          None => initial,
        }
      }
    };
    search_response(response)
  }
}

#[derive(Debug, PartialEq, Eq)]
enum SearchAccess {
  Available,
  SystemStoreUnavailable,
}

impl From<bool> for SearchAccess {
  fn from(store_unavailable: bool) -> Self {
    match store_unavailable {
      true => Self::SystemStoreUnavailable,
      false => Self::Available,
    }
  }
}

fn search_access(response: &Output) -> Result<SearchAccess, Never> {
  let diagnostic = match std::str::from_utf8(&response.stderr) {
    Ok(text) => text,
    Err(_unreadable) => return Ok(SearchAccess::Available),
  };
  let Ok(access) = system_store_access(diagnostic);
  Ok(match (access, response.status.code()) {
    (SearchAccess::SystemStoreUnavailable, None | Some(..=-1 | 1..)) => {
      SearchAccess::SystemStoreUnavailable
    }
    (SearchAccess::SystemStoreUnavailable, Some(0)) | (SearchAccess::Available, _) => {
      SearchAccess::Available
    }
  })
}

fn system_store_access(diagnostic: &str) -> Result<SearchAccess, Never> {
  let unavailable = diagnostic.lines().any(|line| {
    let denied = ["Permission denied", "Operation not permitted"]
      .into_iter()
      .any(|needle| line.contains(needle));
    let store_path = ["\"/nix/store/", "'/nix/store/"]
      .into_iter()
      .any(|prefix| line.contains(prefix));
    let lock_suffix = [".lock\"", ".lock'"]
      .into_iter()
      .any(|suffix| line.contains(suffix));
    let store_lock = matches!(
      (line.contains("opening lock file"), store_path, lock_suffix),
      (true, true, true)
    );
    let local = matches!(
      (line.contains("/nix/var/nix/db/"), store_lock),
      (true, _) | (_, true)
    );
    let daemon = ["connect to socket", "daemon-socket/socket"]
      .into_iter()
      .all(|needle| line.contains(needle));
    let disconnected = ["No such file or directory", "Connection refused"]
      .into_iter()
      .any(|message| line.contains(message));

    matches!(
      (
        local,
        daemon,
        denied,
        line.contains("Read-only file system"),
        disconnected
      ),
      (true, _, true, _, _)
        | (true, _, _, true, _)
        | (_, true, true, _, _)
        | (_, true, _, _, true)
    )
  });
  Ok(SearchAccess::from(unavailable))
}

fn search_command(
  query: &str,
  store: Option<&Path>,
  nix: &mut impl NixService,
) -> io::Result<Output> {
  let Ok(mut search) = command();

  match store {
    Some(root) => {
      search.arg("--store").arg(root);
    }
    None => {}
  }

  nix
    .programs()
    .capture(search.args(["search", "--json", "nixpkgs", "--"]).args(
      query.split_whitespace().map(|term| {
        let Ok(escaped) = literal(term);
        escaped
      }),
    ))
}

fn search_response(response: Output) -> io::Result<Vec<SearchMatch>> {
  let empty = ((!response.status.success())
    .then_some(&response.stderr)
    .is_some_and(|bytes| {
      std::str::from_utf8(bytes)
        .is_ok_and(|stderr| stderr.contains("no results for the given search term"))
    }))
  .then(Vec::new);

  match empty {
    Some(results) => return Ok(results),
    None => {}
  }

  let bytes = checked(response)?;
  search_entries(&bytes)
}

#[must_use]
fn literal(term: &str) -> core::result::Result<String, Never> {
  let mut pattern = String::new();

  for letter in term.chars() {
    match letter {
      '.' | '^' | '$' | '|' | '(' | ')' | '[' | ']' | '{' | '}' | '*' | '+' | '?' | '\\' => {
        pattern.push('\\');
      }
      _ => {}
    }

    pattern.push(letter);
  }

  Ok(pattern)
}

#[must_use]
fn short_attribute(key: &str) -> core::result::Result<&str, Never> {
  Ok(
    key
      .strip_prefix("packages.")
      .or_else(|| key.strip_prefix("legacyPackages."))
      .and_then(|entry| entry.split_once('.'))
      .map_or(key, |(_system, attribute)| attribute),
  )
}

const MAX_REPLY_BYTES: u32 = 32 * 1024 * 1024;
type Properties = Map<String, Value>;

fn decode<T: DeserializeOwned>(response: &[u8]) -> io::Result<T> {
  let Ok(length) = fitted::<_, u32>(response.len());

  match length.cmp(&MAX_REPLY_BYTES) {
    std::cmp::Ordering::Greater => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "Nix returned more than 32 MiB of package metadata.",
    )),
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
      serde_json::from_slice(response).map_err(io::Error::from)
    }
  }
}

fn property<T: DeserializeOwned>(entry: &mut Properties, name: &str) -> io::Result<Option<T>> {
  match entry.remove(name) {
    Some(value) => serde_json::from_value(value)
      .map(Some)
      .map_err(io::Error::from),
    None => Ok(None),
  }
}

fn text(entry: &mut Properties, name: &str) -> io::Result<String> {
  let value = property(entry, name)?;
  Ok(match value {
    Some(found) => found,
    None => String::new(),
  })
}

fn search_entries(response: &[u8]) -> io::Result<Vec<SearchMatch>> {
  let entries: BTreeMap<String, Properties> = decode(response)?;
  let mut by_attribute = BTreeMap::new();

  for (key, mut entry) in entries {
    let name = search_entries_for_key(&mut entry)?;
    let description = text(&mut entry, "description")?;
    let version = text(&mut entry, "version")?;
    let Ok(attribute) = short_attribute(&key);

    by_attribute
      .entry(attribute.to_owned())
      .or_insert(SearchMatch {
        installable: Installable {
          attribute: attribute.to_owned(),
          reference: format!("nixpkgs#{key}"),
        },
        name,
        description,
        version,
      });
  }

  Ok(by_attribute.into_values().collect())
}

fn search_entries_for_key(entry: &mut Map<String, Value>) -> io::Result<String> {
  let pname = property(entry, "pname")?;
  pname.ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::InvalidData,
      "A Nix search result has no package name.",
    )
  })
}

#[derive(Clone, Copy, Debug)]
pub enum Activation {
  Enabled,
  Disabled,
}

impl From<bool> for Activation {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Enabled,
      false => Self::Disabled,
    }
  }
}

fn profile_entries(response: &[u8]) -> io::Result<Vec<ProfileEntry>> {
  let mut profile: Properties = decode(response)?;
  let field = property(&mut profile, "elements")?;
  let entries: Vec<_> = match field {
    Some(Value::Object(entries)) => entries.into_iter().collect(),
    Some(Value::Array(entries)) => entries
      .into_iter()
      .enumerate()
      .map(|(index, entry)| (index.to_string(), entry))
      .collect(),
    Some(Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) | None => {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "The Nix profile contains no list of packages.",
      ));
    }
  };

  let mut rows = Vec::new();

  for (name, entry) in entries {
    let mut properties: Properties = serde_json::from_value(entry)?;
    let attribute_property = property::<Option<String>>(&mut properties, "attrPath")?;
    let attr_path = attribute_property.flatten();
    let path_values = property::<Vec<PathBuf>>(&mut properties, "storePaths")?;
    let store_paths = path_values.ok_or_else(|| {
      io::Error::new(
        io::ErrorKind::InvalidData,
        "A Nix profile entry has no store paths.",
      )
    })?;
    let activation = property::<bool>(&mut properties, "active")?;
    let active = activation.map_or(Activation::Enabled, |enabled| Activation::from(enabled));
    let Ok(attribute) = profile_entries_attribute(&name, &attr_path);
    rows.push(ProfileEntry {
      name,
      attribute,
      outputs: store_paths,
      activation: active,
    });
  }

  Ok(rows)
}

fn profile_entries_attribute(
  name: &str,
  attr_path: &Option<String>,
) -> core::result::Result<String, Never> {
  let full_key = match attr_path.as_deref() {
    Some(path) => path,
    None => name,
  };
  let Ok(short) = short_attribute(full_key);
  Ok(short.to_owned())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn installation_sizes_distinguish_cached_fetches_from_local_builds() -> io::Result<()> {
    let fetch =
      "these 2 paths will be fetched (17.62 MiB download, 81.25 MiB unpacked):\n  /nix/store/app";
    assert_eq!(
      estimate_from(fetch),
      Ok(Estimate::Fetch {
        download: String::from("17.62 MiB"),
        unpacked: String::from("81.25 MiB"),
      })
    );
    let build = format!("this derivation will be built:\n  /nix/store/app.drv\n{fetch}");
    assert_eq!(estimate_from(&build), Ok(Estimate::RequiresBuild));
    assert_eq!(estimate_from(""), Ok(Estimate::Present));
    assert_eq!(
      estimate_from("Unable to estimate the build"),
      Ok(Estimate::Unavailable)
    );
    let installed = sum_sizes("/nix/store/app\t  67108864\n/nix/store/app-lib\t  1048576\n")?;
    assert_eq!(installed, 68157440);
    Ok(())
  }

  #[test]
  fn only_nix_store_access_failures_retry_with_a_private_search_store() {
    for diagnostic in [
      "error: opening lock file '/nix/var/nix/db/big-lock': Permission denied",
      r#"error: opening lock file "/nix/var/nix/db/big-lock": Read-only file system"#,
      r#"error: opening lock file "/nix/store/1lkcg3fdn9ha9gww4nj6x0fxm58l0pdq-flake-registry.json.lock": Permission denied"#,
      "error: cannot connect to socket at '/nix/var/nix/daemon-socket/socket': No such file or directory",
      "error: cannot connect to socket at '/nix/var/nix/daemon-socket/socket': Operation not permitted",
    ] {
      assert_eq!(
        system_store_access(diagnostic),
        Ok(SearchAccess::SystemStoreUnavailable)
      );
    }

    for diagnostic in [
      "error: unable to download 'https://cache.nixos.org/nix-cache-info': Timeout was reached",
      "error: opening lock file '/home/account/.cache/nix/fetcher-cache-v4.sqlite': Permission denied",
      "error: opening lock file '/home/account/nix/store/registry.json.lock': Permission denied",
      "error: no results for the given search term",
    ] {
      assert_eq!(system_store_access(diagnostic), Ok(SearchAccess::Available));
    }
  }

  #[test]
  #[ignore = "requires a Nixpkgs fixture and a denied system store"]
  fn searches_with_an_unavailable_system_store() -> io::Result<()> {
    let results = LocalNix::run(search("obs"))?;
    assert!(
      results
        .iter()
        .any(|package| package.installable.attribute == "obs-studio")
    );
    Ok(())
  }

  #[test]
  fn search_keeps_the_full_installable_and_escapes_literal_queries() -> io::Result<()> {
    let bytes = br#"{
      "legacyPackages.x86_64-linux.obs-studio": {"pname":"obs-studio","description":"Screen recorder","version":"32.0"},
      "legacyPackages.x86_64-linux.obs-cli": {"pname":"obs-cli"},
      "packages.x86_64-linux.obs-studio": {"pname":"obs-studio"}
    }"#;
    let results = search_entries(bytes)?;
    assert_eq!(results.len(), 2);
    let studio = results
      .iter()
      .find(|row| row.installable.attribute == "obs-studio")
      .ok_or_else(|| io::Error::other("Missing OBS Studio search result"))?;
    assert_eq!(studio.name, "obs-studio");
    assert_eq!(
      studio.installable.reference,
      "nixpkgs#legacyPackages.x86_64-linux.obs-studio"
    );
    let Ok(profile_package) = Installable::nixpkgs("obs-studio");
    assert_eq!(studio.installable, profile_package);
    assert_eq!(studio.installable.cmp(&profile_package), Ordering::Equal);
    let Ok(pattern) = literal("c++[x].");
    assert_eq!(pattern, r"c\+\+\[x\]\.");
    Ok(())
  }

  #[test]
  fn reads_current_and_older_nix_profiles() -> io::Result<()> {
    let named = br#"{"elements":{"obs-studio":{"attrPath":"packages.x86_64-linux.obs-studio","storePaths":[]}}}"#;
    let older =
      br#"{"elements":[{"attrPath":"legacyPackages.x86_64-linux.obs-studio","storePaths":[]}]}"#;
    let named_rows = profile_entries(named)?;
    let older_rows = profile_entries(older)?;
    let named_row = named_rows
      .first()
      .ok_or_else(|| io::Error::other("Missing named profile entry"))?;
    let older_row = older_rows
      .first()
      .ok_or_else(|| io::Error::other("Missing indexed profile entry"))?;
    assert_eq!(named_row.name, "obs-studio");
    assert_eq!(older_row.name, "0");
    assert_eq!(older_row.attribute, "obs-studio");
    Ok(())
  }
}
