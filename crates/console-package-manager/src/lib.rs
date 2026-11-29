//! Package management for per-user applications, system deployment, and development tools.

#[cfg(feature = "catalogue")]
pub mod catalogue;

#[cfg(feature = "user")]
pub mod user {
  //! Search and transactions for an application profile using Nix.

  pub use console_package_manager_nix::{
    Activation, Estimate, Installable, Profile, ProfileEntry, SearchMatch, availability,
    installed_size, search,
  };
}

#[cfg(feature = "system")]
pub mod system {
  //! System package operations for the Arch deployment using pacman.

  pub use console_package_manager_pacman::applications;

  pub use console_package_manager_pacman::{
    Ownership, PacmanOutput, Removal, explicit, install_with, installed, mark_explicit, owner,
    remove, unmet_dependencies,
  };

  pub type InstallOutput = PacmanOutput;
}

#[cfg(feature = "tools")]
pub mod tools {
  //! Versioned developer tools for a project using mise.

  pub use console_package_manager_mise::{Operation, applications, command};
}

#[cfg(feature = "flatpak")]
pub mod flatpak {
  pub use console_package_manager_flatpak::*;
}
