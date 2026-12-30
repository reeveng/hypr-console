//! Standard Linux browser profile roots and Gecko's registered profile paths.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_never::Never;
use console_operating_system::Effect;

#[derive(Clone, Copy, console_core_words::Words)]
pub(super) enum Family {
  #[words(filename = "places.sqlite")]
  Gecko,
  #[words(filename = "History")]
  Chromium,
}

pub(super) struct Profile {
  pub family: Family,
  pub database: PathBuf,
}

const GECKO_HOME: &[&str] = &[".librewolf", ".mozilla/firefox", ".zen", ".floorp"];
const GECKO_CONFIG: &[&str] = &["librewolf", "mozilla/firefox", "firefox", "zen", "floorp"];
const CHROMIUM_CONFIG: &[&str] = &[
  "chromium",
  "google-chrome",
  "google-chrome-beta",
  "google-chrome-canary",
  "google-chrome-for-testing",
  "google-chrome-unstable",
  "BraveSoftware/Brave-Browser",
  "microsoft-edge",
  "vivaldi",
  "opera",
];
const FLATPAK: &[(Family, &str)] = &[
  (Family::Gecko, "io.gitlab.librewolf-community/.librewolf"),
  (
    Family::Gecko,
    "io.gitlab.librewolf-community/config/librewolf",
  ),
  (Family::Gecko, "org.mozilla.firefox/.mozilla/firefox"),
  (Family::Gecko, "org.mozilla.firefox/config/mozilla/firefox"),
  (Family::Gecko, "app.zen_browser.zen/.zen"),
  (Family::Gecko, "app.zen_browser.zen/config/zen"),
  (Family::Chromium, "org.chromium.Chromium/config/chromium"),
  (Family::Chromium, "com.google.Chrome/config/google-chrome"),
  (
    Family::Chromium,
    "com.brave.Browser/config/BraveSoftware/Brave-Browser",
  ),
  (Family::Chromium, "com.microsoft.Edge/config/microsoft-edge"),
  (Family::Chromium, "com.vivaldi.Vivaldi/config/vivaldi"),
];

#[must_use = "this effect does nothing until it is run"]
pub(super) fn find<'request, Dependency: FileSystem>(
  home: &'request Path,
  config: &'request Path,
) -> impl Effect<Vec<Profile>, Never, Dependency> + 'request {
  move |files: &mut Dependency| discover_roots(home, config, files)
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "all joined roots are fixed relative paths listed above"
  )
)]
fn discover_roots(
  home: &Path,
  config: &Path,
  files: &mut impl FileSystem,
) -> Result<Vec<Profile>, Never> {
  let flatpak = home.join(".var/app");
  let Ok(standard_config) = console_core_places::Base::Configuration.under(home);
  let roots = GECKO_HOME
    .iter()
    .map(|root| (Family::Gecko, home.join(root)))
    .chain([config, &standard_config].into_iter().flat_map(|base| {
      GECKO_CONFIG
        .iter()
        .map(move |root| (Family::Gecko, base.join(root)))
        .chain(
          CHROMIUM_CONFIG
            .iter()
            .map(move |root| (Family::Chromium, base.join(root))),
        )
    }))
    .chain(
      FLATPAK
        .iter()
        .map(|(family, root)| (*family, flatpak.join(root))),
    );
  let mut databases = BTreeMap::new();

  for (family, root) in roots {
    let Ok(()) = discover(&root, family, &mut databases, files);
  }

  Ok(databases.into_values().collect())
}

fn discover(
  root: &Path,
  family: Family,
  found: &mut BTreeMap<PathBuf, Profile>,
  files: &mut impl FileSystem,
) -> Result<(), Never> {
  let listed = match filesystem::read_directory(root).run(files) {
    Ok(listed) => listed,
    Err(fault) => {
      let Ok(()) = missing(&fault);
      return Ok(());
    }
  };

  let Ok(()) = insert(root, family, found, files);

  for profile in listed.flatten() {
    let Ok(()) = insert(&profile.path(), family, found, files);
  }

  let Ok(paths) = registered_for(family, root, files);

  for profile in paths {
    let Ok(()) = insert(&profile, family, found, files);
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "Family::filename returns one of two fixed database filenames"
  )
)]
fn insert(
  root: &Path,
  family: Family,
  found: &mut BTreeMap<PathBuf, Profile>,
  files: &mut impl FileSystem,
) -> Result<(), Never> {
  let Ok(filename) = family.filename();
  let database = root.join(filename);

  match filesystem::canonicalize(&database).run(files) {
    Ok(canonical) => {
      let _profile = found.entry(canonical.clone()).or_insert(Profile {
        family,
        database: canonical,
      });
    }
    Err(fault) => {
      let Ok(()) = missing(&fault);
    }
  }

  Ok(())
}

fn registered_for(
  family: Family,
  root: &Path,
  files: &mut impl FileSystem,
) -> Result<Vec<PathBuf>, Never> {
  match family {
    Family::Gecko => registered(root, files),
    Family::Chromium => Ok(Vec::new()),
  }
}

fn registered(root: &Path, files: &mut impl FileSystem) -> Result<Vec<PathBuf>, Never> {
  let ini = match filesystem::read_text(root.join("profiles.ini")).run(files) {
    Ok(ini) => ini,
    Err(fault) => {
      let Ok(()) = missing(&fault);
      return Ok(Vec::new());
    }
  };

  let mut paths = Vec::new();

  for profile in ini
    .split("\n[")
    .flat_map(|block| block.trim_start_matches('[').strip_prefix("Profile"))
  {
    let path = profile
      .lines()
      .find_map(|line| line.trim().strip_prefix("Path="));

    match path {
      Some(written) => {
        let Ok(at) = registered_path(root, Path::new(written));
        paths.extend(at);
      }
      None => {}
    }
  }

  Ok(paths)
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "relative profile paths are joined only after rejecting parent components"
  )
)]
fn registered_path(root: &Path, profile: &Path) -> Result<Option<PathBuf>, Never> {
  Ok(match PathOrigin::from(profile.is_absolute()) {
    PathOrigin::Absolute => Some(profile.to_path_buf()),
    PathOrigin::Relative => (match profile.as_os_str().as_encoded_bytes() {
      [] => false,
      _ => profile
        .components()
        .all(|part| matches!(part, Component::CurDir | Component::Normal(_))),
    })
    .then(|| root.join(profile)),
  })
}

fn missing(fault: &std::io::Error) -> Result<(), Never> {
  use std::cmp::Ordering;

  let kind = fault.kind();

  match (
    kind.cmp(&std::io::ErrorKind::NotFound),
    kind.cmp(&std::io::ErrorKind::NotADirectory),
  ) {
    (Ordering::Equal, _) | (_, Ordering::Equal) => {}
    _ => console_core_logging::debug!("Habits browser profile discovery: {fault}"),
  }

  Ok(())
}

enum PathOrigin {
  Absolute,
  Relative,
}

impl ::core::convert::From<bool> for PathOrigin {
  fn from(absolute: bool) -> Self {
    match absolute {
      true => Self::Absolute,
      false => Self::Relative,
    }
  }
}
