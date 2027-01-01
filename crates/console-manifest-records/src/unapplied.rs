//! The ways an apply does not happen, named rather than said.
//!
//! An apply walks a manifest: packages, then what is built, then the files,
//! then the services. Every step of it can fail, and for a long time each of
//! them failed by handing back a sentence -- so the one caller that might have
//! done something about a fault, the one that puts back what it had already
//! laid down, could only print it. A file whose directory will not be made and
//! a machine that is out of disk are the same string.
//!
//! One enum for the whole engine, because one apply walks all of it, and every
//! sentence it used to print is the `Display` arm for the variant that replaced
//! it: the journal reads as it did, and `put_back` can now ask what kind of
//! fault it is looking at.

use std::path::PathBuf;

use crate::manifest::{MARK, ONCE};
use console_manifest_migrations::sweeping::Moment;

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum Unapplied {
    NoKernelName(name: String, fault: std::io::Error) =>
      "{name} is not a name this kernel will hold: {fault}",
    AlreadyRunning => "another console apply is running on this machine.",
    NotEnough(said: String) => "{said}",
    NoRoom(said: String) => "{said}",
    WentBack(fault: Box<Unapplied>) => "{fault} (and what was already down went back)",
    Staging(live: String, what: &'static str, fault: std::io::Error) =>
      "{live}: {what}: {fault}",
    ProgramStagingStopped =>
      "programs: advancing the build: program staging did not request its next effect",
    ServiceStartupStopped => "service startup did not finish",
    NoUserFor(live: String, owner: String) => "{live}: no user called {owner}",
    NothingBeside(live: String, what: &'static str) =>
      "{live}: there is no file here to {what}",
    Unwritten(live: String, fault: console_operating_system_atomic_writes::Unwritten) =>
      "{live}: {fault}",
    Wrote(fault: console_operating_system_atomic_writes::Unwritten) => "{fault}",
    NothingKept(at: String) => "{at}: there is nothing kept here to put back",
    NoUser(whoever: String) => "no user called {whoever}",
    Owner(at: PathBuf, fault: std::io::Error) => ("{}: its owner: {fault}", at.display()),
    Directory(at: PathBuf, fault: std::io::Error) =>
      ("{}: its directory: {fault}", at.display()),
    NoMatches(named: String) =>
      ("machines.conf has a machine called [{named}] that says no {}, so \
               nothing could ever be it", crate::machines::MATCHES),
    Read(at: PathBuf, fault: std::io::Error) =>
      ("{} could not be read: {fault}", at.display()),
    Unsaid(at: PathBuf, fault: String) => ("{} could not be read: {fault}", at.display()),
    AsRoot(what: &'static str) => "console {what} has to run as root.",
    PacmanRefused => "pacman could not install what the manifest asks for.",
    PacmanUntold => "pacman would not be told the desktop asks for these.",
    PackageCheck(fault: std::io::Error) =>
      "could not check installed package providers: {fault}",
    PackageRemoval(package: &'static str, fault: std::io::Error) =>
      "pacman could not remove {package}: {fault}",
    NixStoreOwnership(path: PathBuf) =>
      ("{} needs root-controlled ownership and permissions before the Nix daemon can use it. \
       Preserve the existing store and convert it to multi-user Nix before retrying console apply.", path.display()),
    NixSetup { command: String, diagnostic: String } => "{command} failed: {diagnostic}",
    Restore(fell: Vec<String>) =>
      ("put back: {} would not run what this was about to install.", fell.join(", ")),
    GenerationExhausted => "all generation numbers have been used. Preserve the existing history and check the generation records before retrying.",
    CargoRefused => "cargo could not build what the manifest asks for.",
    NoProgram => "cargo was asked for with no program to run",
    NotAnExecutable(at: PathBuf) => ("{} must be a regular executable", at.display()),
    CheckoutSwitch(fault: std::io::Error) =>
      "could not switch the release checkout: {fault}",
    CargoUnrun(fault: std::io::Error) => "cargo could not be run: {fault}",
    CargoProgress(fault: std::io::Error) => "cargo progress could not be read: {fault}",
    CargoUnwaited(fault: std::io::Error) => "cargo could not be waited for: {fault}",
    Making(at: PathBuf, fault: std::io::Error) => ("{}: {fault}", at.display()),
    At(path: String, fault: std::io::Error) => "{path}: {fault}",
    Saving(path: String, fault: console_operating_system_atomic_writes::Unwritten) => "{path}: {fault}",
    TwiceSaid(file: String, entry: String, under: String) =>
      "{file} says {entry:?} under [{under}] and so does {MARK}: a \
               machine's own block is what is true there and not everywhere, so a \
               line in both of them is one of them being wrong",
    NoSuchSection(file: String, name: String) =>
      "{file} has a section called [{name}], which is not one this reads",
    InvalidFilePath(path: String) =>
      "{path:?} must be an absolute file path without empty, current or parent components",
    InvalidBuildName(name: String) =>
      "{name:?} must be a single executable name under [build]",
    BeforeAnySection(file: String, line: String) => "{file} has {line:?} before any section",
    OnceIsForFiles(file: String, entry: String, under: String) =>
      "{file} says {entry:?} under [{under}], and {ONCE} is a word only a \
               file takes: a package or a unit has no inside for anyone to own",
    OnlyOnce(file: String, entry: String, under: String) =>
      "{file} says {entry:?} under [{under}], and the only word an entry takes \
               after it is {ONCE}",
    WhatTimeItIs(fault: std::io::Error) => "what time it is: {fault}",
    MigrationStopped(moment: Moment, fault: Box<Unapplied>) =>
      "migration {moment} stopped at {fault}, so nothing after it has run and \
               nothing has been installed over it",
    Undone(fault: console_manifest_migrations::Undone) => "{fault}",
    Pruning(at: PathBuf, said: String) =>
      ("{} left the manifest and could not be moved to the attic: {said}", at.display()),
    NoBootEntry(number: u32) =>
      "snapshot {number} has no entry in the boot menu, so the next boot cannot be sent back to it",
    OneShotRefused(said: String) => "bootctl would not set the next boot: {said}",
    BootRecordingStopped =>
      "bootctl would not set the next boot: boot recording did not finish",
    OnASnapshot(number: u32) =>
      "this machine is running snapshot {number}, and an apply here would be written into the snapshot \
               rather than the machine; restart into the ordinary entry and apply there",
  }
}

impl std::error::Error for Unapplied {}

impl From<console_manifest_migrations::Undone> for Unapplied {
  fn from(fault: console_manifest_migrations::Undone) -> Self {
    Unapplied::Undone(fault)
  }
}

impl From<console_operating_system_atomic_writes::Unwritten> for Unapplied {
  fn from(fault: console_operating_system_atomic_writes::Unwritten) -> Self {
    Unapplied::Wrote(fault)
  }
}
