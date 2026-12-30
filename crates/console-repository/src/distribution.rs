//! Build and update identities. Connected devices and sessions never select an archive.

pub const REPOSITORY: &str = "https://github.com/reeveng/hypr-console";
pub const RELEASE_API: &str = "https://api.github.com/repos/reeveng/hypr-console/releases";
pub const TAG_PREFIX: &str = "console-v";
pub const FIRMWARE: &str = "console-operating-system-unified-extensible-firmware-interface";
pub const GENERATION: &str = "consoleos";
pub const RELEASE_DIRECTORY: &str = "target/console-release";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatingSystem {
  Linux,
  ConsoleOs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Release {
  pub name: &'static str,
  pub target: &'static str,
  pub archive: &'static str,
}

#[doc = "Installed Linux updaters already request this exact archive name."]
pub const LINUX: Release = Release {
  name: "linux",
  target: "x86_64-unknown-linux-gnu",
  archive: "console-x86_64.tar.gz",
};

pub const CONSOLE_OS: Release = Release {
  name: "consoleos",
  target: "x86_64-unknown-uefi",
  archive: "consoleos-x86_64.img.gz",
};

impl OperatingSystem {
  pub const fn release(self) -> Result<Release, console_core_never::Never> {
    Ok(match self {
      Self::Linux => LINUX,
      Self::ConsoleOs => CONSOLE_OS,
    })
  }
}
