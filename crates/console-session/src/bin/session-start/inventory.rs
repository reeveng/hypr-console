//! Enumerate only on a user-requested export. Project manager records onto
//! the fields needed to find a package in a destination's own repositories.
use super::{Base, Failure, LocalPlaces};
use console_core_never::Never;
use console_core_schema::Schema;
use console_package_manager::catalogue::{Catalogue, LocalPackages, Manager, Source};
use console_package_manager::flatpak::Installation;
use console_package_manager::user::{LocalNix, Profile};
use console_session_restore::session::configuration::installation::{PACKAGE, Package, Scope};
use std::collections::BTreeSet;

fn request(source: Source) -> Result<Package, Never> {
  Ok(match source {
    Source::Pacman(id) => Package::Pacman(id),
    Source::Aur(id) => Package::Aur(id),
    Source::Mise { tool, .. } => Package::Mise(tool),
    Source::Nix(item) => Package::Nixpkgs(item.attribute),
    Source::Flatpak(app) => Package::Flatpak {
      id: app.id,
      scope: match app.installation {
        Installation::User => Scope::User,
        Installation::System => Scope::System,
      },
      branch: app.branch,
    },
  })
}

pub(super) fn installed() -> Result<Vec<Package>, Failure> {
  let Ok(catalogue) = LocalPackages::run(Catalogue::read_installed());
  let Ok(managers) = catalogue.managers();
  let mut packages = BTreeSet::new();
  if managers.contains(&Manager::Nix) {
    let Ok(folder) = LocalPlaces::run(Base::State.ours());
    let state = folder.ok_or("missing software store state directory")?;
    let Ok(profile) = Profile::at(state.join("software-store/profile"));
    let entries = LocalNix::run(profile.list())?;
    for entry in entries {
      packages.insert(Package::Nixpkgs(entry.attribute));
    }
  }
  for record in catalogue.installed {
    let Ok(package) = request(record.package.source);
    packages.insert(package);
  }
  let mut portable = Vec::new();
  for package in packages {
    match PACKAGE.check(&package) {
      Ok(()) => portable.push(package),
      Err(_) => console_core_logging::warn!("omitting a nonportable software identifier"),
    }
  }
  Ok(portable)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_package_manager::flatpak::Reference;

  #[test]
  fn remotes_and_tool_versions_never_cross_the_boundary() {
    let Ok(flatpak) = request(Source::Flatpak(Reference {
      installation: Installation::User,
      id: "org.example.App".into(),
      branch: "stable".into(),
      remote: "https://private@example.invalid".into(),
    }));
    assert_eq!(
      flatpak,
      Package::Flatpak {
        id: "org.example.App".into(),
        branch: "stable".into(),
        scope: Scope::User,
      }
    );
    let Ok(tool) = request(Source::Mise {
      tool: "rust".into(),
      version: Some("private".into()),
    });
    assert_eq!(tool, Package::Mise("rust".into()));
  }
}
