//! Read packages for the Store's profile and supply its terminal for AUR installs.

use std::convert::Infallible;
use std::io;

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::LocalPrograms;
use console_device_external_programs::{Effect, Installed, Program};
use console_package_manager::catalogue::{
  Catalogue, LocalPackages, Manager, Package, PackageServices,
};
use console_package_manager::system;
use console_package_manager::user::Profile;

use super::{Local, has};

pub struct Inventory {
  pub nix: Installed,
  pub profile: io::Result<Vec<Local>>,
  pub catalogue: Catalogue,
  pub pacman_changes: Installed,
  pub terminal: Installed,
}

#[must_use = "this effect does nothing until it is run"]
pub fn inventory<Dependency: PackageServices>(
  profile: &Profile,
) -> impl Effect<Inventory, Infallible, Dependency> {
  move |services: &mut Dependency| {
    let Ok(catalogue) = Catalogue::read_installed().run(services);
    let Ok(nix) = Manager::Nix.availability().run(services);
    let Ok(pacman_changes) = system::applications::can_change().run(services.pacman());
    let Ok(terminal) = has(Program::Alacritty).run(services.flatpak());
    let listed = match nix {
      Installed::Yes => super::list(profile).run(services),
      Installed::No => Ok(Vec::new()),
    };

    Ok(Inventory {
      nix,
      profile: listed,
      catalogue,
      pacman_changes,
      terminal,
    })
  }
}

pub fn install(package: &Package, profile: &Profile) -> io::Result<()> {
  LocalPackages::run(package.source.install(profile, || {
    let mut terminal = LocalPrograms::run(Program::Alacritty.provide())?;
    terminal.arg("-e");

    Ok(terminal)
  }))
}
