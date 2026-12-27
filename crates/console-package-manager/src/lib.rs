//! Package management for per-user applications, system deployment, and development tools.

#[cfg(feature = "catalogue")]
pub mod catalogue;

#[cfg(feature = "user")]
pub mod user {
  //! Search and transactions for an application profile using Nix.

  pub use console_package_manager_nix::{
    Activation, Estimate, Installable, LocalNix, NixService, Profile, ProfileEntry, SearchMatch,
    TestBuild, availability, build_browser_engines, build_test, check_daemon_store, installed_size,
    search,
  };
}

#[cfg(feature = "system")]
pub mod system {
  //! System package operations for the Arch deployment using pacman.

  pub use console_package_manager_pacman::applications;

  pub use console_package_manager_pacman::upgrade;

  pub use console_package_manager_pacman::{
    LocalPacman, Ownership, PacmanOutput, PacmanService, Removal, explicit, install_with,
    installed, mark_explicit, owner, pending_command, prune_cache_command, refresh_command,
    remove, system_upgrade_command, unmet_dependencies,
  };

  pub type InstallOutput = PacmanOutput;
}

#[cfg(feature = "tools")]
pub mod tools {
  //! Versioned developer tools for a project using mise.

  pub use console_package_manager_mise::{
    LocalTools, Operation, ToolService, applications, command,
  };
}

#[cfg(feature = "flatpak")]
pub mod flatpak {
  pub use console_package_manager_flatpak::*;
}
