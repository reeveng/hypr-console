//! Every program this desktop runs and did not write.
//!
//! There was a table of these in a test, with a scan of the source under it:
//! it looked for a string literal at the front of an arguments and asked the
//! machine whether a program by that name was installed. That is a net, and a
//! net is what gets built when the thing itself cannot be enumerated. This is
//! the thing itself. One variant per program, so the list is exhaustive
//! because the compiler says so, and a program no one thought about is a
//! variant that does not exist rather than a word that slipped past a scan.
//!
//! [`Origin`] is the other half, and is what makes the list worth holding. A
//! program has to be on the machine before it will run, `desktop.conf` is what
//! puts it there, and for a year three of these were on the device only
//! because something else had dragged them in. So every [`Origin::Package`]
//! below is checked against `[packages]` by a test. The other origins cover
//! base Arch, development tools, the handheld's preinstalled session tools,
//! and optional integrations that handle a missing executable in their UI.
//!
//! What the enum cannot reach is a program named inside another program's
//! arguments: `sh -c`, and the word after `stdbuf`. Those are written with
//! [`Program::name`], which is why it is public -- the program is still a
//! variant, it is simply spelled into an argument rather than run directly.
//! [`Program::command_from`] puts bare names under the specified directory and
//! keeps registered absolute paths. Neither case searches PATH.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

#[cfg(feature = "std")]
use console_core_iteration::reject::*;

extern crate alloc;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
#[cfg(feature = "std")]
use std::{
  path::{Path, PathBuf},
  process::Command,
};

use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;

#[cfg(feature = "std")]
struct RegisteredName<'a>(&'a std::ffi::OsStr);

#[cfg(feature = "std")]
impl AsRef<Path> for RegisteredName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

pub mod shell {
  pub use console_core_shells::*;
}

#[cfg(feature = "std")]
mod lookup;
#[cfg(feature = "std")]
pub use lookup::{Installed, installed, provide, provide_with};

#[cfg(feature = "std")]
pub struct LocalPrograms;

#[cfg(feature = "std")]
impl LocalPrograms {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

#[cfg(feature = "std")]
pub trait Programs {
  fn path_setting(&mut self) -> Result<Option<std::ffi::OsString>, Never>;

  fn metadata(&mut self, at: &Path) -> std::io::Result<std::fs::Metadata>;

  fn absolute(&mut self, at: &Path) -> std::io::Result<std::path::PathBuf>;

  fn capture(&mut self, command: &mut Command) -> std::io::Result<std::process::Output>;
}

#[cfg(feature = "std")]
impl Programs for LocalPrograms {
  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    allow(
      explicit026_env_read_once,
      reason = "the program provider owns the PATH setting"
    )
  )]
  fn path_setting(&mut self) -> Result<Option<std::ffi::OsString>, Never> {
    Ok(std::env::var_os("PATH"))
  }

  fn metadata(&mut self, at: &Path) -> std::io::Result<std::fs::Metadata> {
    console_operating_system_files_local::path_metadata(at)
  }

  fn absolute(&mut self, at: &Path) -> std::io::Result<std::path::PathBuf> {
    std::path::absolute(at)
  }

  fn capture(&mut self, command: &mut Command) -> std::io::Result<std::process::Output> {
    console_core_processes::Effect::run(console_core_processes::capture_output(), command)
  }
}

#[cfg(feature = "std")]
pub use console_core_processes::{PrivateLine, replace_process};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
  Package(&'static str),
  Arch,
  Developing,
  Optional,
  Handheld,
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "one table generates Program, EVERY and the exhaustive name and origin matches, so adding a program cannot leave any of those four inventories out of sync"
  )
)]
macro_rules! programs {
    ($($variant:ident, $name:literal, $origin:expr;)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Program {
            $($variant,)*
        }

        pub const EVERY: &[Program] = &[$(Program::$variant,)*];

        impl Program {
            pub const fn name(self) -> Result<&'static str, Never> {
                Ok(match self {
                    $(Program::$variant => $name,)*
                })
            }

            pub const fn origin(self) -> Result<Origin, Never> {
                Ok(match self {
                    $(Program::$variant => $origin,)*
                })
            }
        }
    };
}

programs! {
    Alacritty, "alacritty", Origin::Package("alacritty");
    Bootctl, "bootctl", Origin::Arch;
    Bubblewrap, "bwrap", Origin::Package("bubblewrap");
    Busctl, "busctl", Origin::Arch;
    Calendar, "cal", Origin::Arch;
    Cargo, "cargo", Origin::Package("rust");
    CargoNextest, "cargo-nextest", Origin::Developing;
    Cat, "cat", Origin::Arch;
    Cc, "cc", Origin::Developing;
    Chmod, "chmod", Origin::Arch;
    Chromium, "chromium", Origin::Optional;
    Cmake, "cmake", Origin::Package("cmake");
    Cp, "cp", Origin::Arch;
    Curl, "curl", Origin::Package("curl");
    Cxx, "c++", Origin::Developing;
    Date, "date", Origin::Arch;
    DbusDaemon, "dbus-daemon", Origin::Arch;
    Df, "df", Origin::Arch;
    Dot, "dot", Origin::Developing;
    Du, "du", Origin::Arch;
    Echo, "echo", Origin::Arch;
    Env, "env", Origin::Arch;
    Ffmpeg, "ffmpeg", Origin::Package("ffmpeg");
    Ffprobe, "ffprobe", Origin::Package("ffmpeg");
    Flatpak, "flatpak", Origin::Optional;
    Foot, "foot", Origin::Optional;
    FprintdEnroll, "fprintd-enroll", Origin::Optional;
    Gdbus, "gdbus", Origin::Package("glib2");
    Getent, "getent", Origin::Arch;
    Gio, "gio", Origin::Package("glib2");
    Git, "git", Origin::Package("git");
    GlslangValidator, "glslangValidator", Origin::Developing;
    Grim, "grim", Origin::Package("grim");
    Hostname, "hostname", Origin::Developing;
    Hostnamectl, "hostnamectl", Origin::Arch;
    Hyprctl, "hyprctl", Origin::Package("hyprland");
    Hyprland, "Hyprland", Origin::Package("hyprland");
    HyprwireScanner, "hyprwire-scanner", Origin::Developing;
    Id, "id", Origin::Arch;
    Iw, "iw", Origin::Package("iw");
    Just, "just", Origin::Developing;
    Locale, "locale", Origin::Arch;
    LocaleGen, "locale-gen", Origin::Arch;
    Localectl, "localectl", Origin::Arch;
    LocalSend, "localsend", Origin::Package("localsend");
    LlvmObjdump, "llvm-objdump", Origin::Developing;
    Logger, "logger", Origin::Arch;
    Ls, "ls", Origin::Arch;
    Mise, "mise", Origin::Developing;
    Mkdir, "mkdir", Origin::Arch;
    Mktemp, "mktemp", Origin::Arch;
    Modprobe, "modprobe", Origin::Arch;
    Mv, "mv", Origin::Arch;
    Nix, "nix", Origin::Package("nix");
    Nmcli, "nmcli", Origin::Package("networkmanager");
    NotifySend, "notify-send", Origin::Package("libnotify");
    Osascript, "/usr/bin/osascript", Origin::Optional;
    Paccache, "paccache", Origin::Package("pacman-contrib");
    Pacman, "pacman", Origin::Arch;
    PacmanConf, "pacman-conf", Origin::Arch;
    Pactl, "pactl", Origin::Package("libpulse");
    Passwd, "passwd", Origin::Arch;
    Pgrep, "pgrep", Origin::Arch;
    PkgConfig, "pkg-config", Origin::Developing;
    Pkexec, "pkexec", Origin::Handheld;
    Pkill, "pkill", Origin::Arch;
    Powerprofilesctl, "powerprofilesctl", Origin::Package("power-profiles-daemon");
    Ps, "ps", Origin::Arch;
    PwCat, "pw-cat", Origin::Package("pipewire-audio");
    PwMetadata, "pw-metadata", Origin::Package("pipewire");
    PwRecord, "pw-record", Origin::Package("pipewire-audio");
    QemuX86_64, "qemu-system-x86_64", Origin::Developing;
    Rm, "rm", Origin::Arch;
    Runuser, "runuser", Origin::Arch;
    Rustc, "rustc", Origin::Developing;
    Rustup, "rustup", Origin::Developing;
    Scp, "scp", Origin::Developing;
    SevenZip, "7z", Origin::Package("7zip");
    Sha256sum, "sha256sum", Origin::Arch;
    Sh, "sh", Origin::Arch;
    Sleep, "sleep", Origin::Arch;
    Ss, "ss", Origin::Arch;
    Snapper, "snapper", Origin::Package("snapper");
    SpirvVal, "spirv-val", Origin::Developing;
    Sqlite3, "sqlite3", Origin::Optional;
    Ssh, "ssh", Origin::Developing;
    StartHyprland, "start-hyprland", Origin::Package("hyprland");
    Stdbuf, "stdbuf", Origin::Arch;
    Steam, "steam", Origin::Handheld;
    SteamSetSession, "/usr/lib/steamos/steam-set-session", Origin::Handheld;
    StockSessionSelect, "/usr/bin/steamos-session-select", Origin::Handheld;
    Sudo, "sudo", Origin::Package("sudo");
    Syncthing, "syncthing", Origin::Package("syncthing");
    Systemctl, "systemctl", Origin::Arch;
    Tesseract, "tesseract", Origin::Package("tesseract");
    SystemdAnalyze, "systemd-analyze", Origin::Arch;
    SystemdInhibit, "systemd-inhibit", Origin::Arch;
    SystemdRun, "systemd-run", Origin::Arch;
    SystemdSysusers, "systemd-sysusers", Origin::Arch;
    SystemdTmpfiles, "systemd-tmpfiles", Origin::Arch;
    Tar, "tar", Origin::Arch;
    Timedatectl, "timedatectl", Origin::Arch;
    Timeout, "timeout", Origin::Arch;
    True, "true", Origin::Arch;
    Udevadm, "udevadm", Origin::Arch;
    WhisperCli, "whisper-cli", Origin::Package("whisper-cpp");
    Wpctl, "wpctl", Origin::Package("wireplumber");
    Wtype, "wtype", Origin::Package("wtype");
    XdgMime, "xdg-mime", Origin::Package("xdg-utils");
    WindowsPowerShell, "powershell.exe", Origin::Optional;
    XdgOpen, "xdg-open", Origin::Package("xdg-utils");
    XdgSettings, "xdg-settings", Origin::Package("xdg-utils");
    UpdateDesktopDatabase, "update-desktop-database", Origin::Optional;
    Yay, "yay", Origin::Optional;
    YtDlp, "yt-dlp", Origin::Package("yt-dlp");
}

#[cfg(feature = "std")]
#[doc = "Construct a command from a caller-selected executable, such as a toolchain path or a configured program override."]
pub fn command_for(selected: impl AsRef<std::ffi::OsStr>) -> Result<Command, Never> {
  Ok(Command::new(selected))
}

impl Program {
  #[doc = "Resolve a local executable before constructing its fallible launch command."]
  #[cfg(feature = "std")]
  #[must_use = "this effect does nothing until it is run"]
  pub fn provide<ProgramService: Programs>(
    self,
  ) -> impl Effect<Command, std::io::Error, ProgramService> {
    move |programs: &mut ProgramService| {
      let Ok(name) = self.name();
      let executable = provide(name).run(programs)?;

      Ok(Command::new(executable))
    }
  }

  #[cfg(feature = "std")]
  pub fn command(self) -> Result<Command, Never> {
    let Ok(name) = self.name();

    Ok(Command::new(name))
  }

  #[cfg(feature = "std")]
  pub fn command_from(self, directory: &Path) -> Result<Command, Never> {
    let Ok(name) = self.name();
    let path = Path::new(name);
    let mut parts = path.components();

    Ok(match (parts.next(), parts.next()) {
      (Some(std::path::Component::Normal(component)), None) => {
        Command::new(directory.join(RegisteredName(component)))
      }
      _ => Command::new(path),
    })
  }

  pub fn arguments(self, rest: &[&str]) -> Result<Vec<String>, Never> {
    let Ok(name) = self.name();

    Ok(
      core::iter::once(name.to_string())
        .chain(rest.iter().map(|word| (*word).to_string()))
        .collect(),
    )
  }

  pub fn words(self, rest: Vec<String>) -> Result<Vec<String>, Never> {
    let Ok(name) = self.name();

    Ok(core::iter::once(name.to_string()).chain(rest).collect())
  }
}

#[cfg(feature = "std")]
#[derive(Debug)]
pub enum Unprinted {
  Absent,
  Unran(String, std::io::Error),
  NotText(String, std::string::FromUtf8Error),
}

#[cfg(feature = "std")]
impl std::fmt::Display for Unprinted {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unprinted::Absent => write!(to, "there was no program to run"),
      Unprinted::Unran(program, fault) => write!(to, "{program} would not run: {fault}"),
      Unprinted::NotText(program, fault) => {
        write!(to, "{program} printed invalid UTF-8: {fault}")
      }
    }
  }
}

#[cfg(feature = "std")]
impl std::error::Error for Unprinted {}

#[cfg(feature = "std")]
pub fn checked_bytes(response: std::process::Output) -> std::io::Result<Vec<u8>> {
  match response.status.code() {
    Some(0) => {
      return Ok(response.stdout);
    }
    Some(_) | None => {}
  }

  let stderr = std::str::from_utf8(&response.stderr).map_err(|fault| {
    std::io::Error::new(
      std::io::ErrorKind::InvalidData,
      format!(
        "The command exited with {} and printed unreadable diagnostics: {fault}",
        response.status
      ),
    )
  })?;
  let mut lines: Vec<_> = stderr.trim().lines().rev().take(10).collect();

  match lines.as_slice() {
    [] => Err(std::io::Error::other(format!(
      "The command exited with {}.",
      response.status
    ))),
    _diagnostic => {
      lines.reverse();
      Err(std::io::Error::other(lines.join("\n")))
    }
  }
}

#[cfg(feature = "std")]
pub fn checked_text(program: &str, output: std::process::Output) -> std::io::Result<String> {
  match output.status.code() {
    Some(0) => String::from_utf8(output.stdout).map_err(std::io::Error::other),
    Some(_) | None => {
      let detail = match std::str::from_utf8(&output.stderr) {
        Ok(message) => message.trim().to_owned(),
        Err(fault) => format!("Invalid UTF-8 in stderr: {fault}"),
      };

      Err(std::io::Error::other(format!(
        "{program} exited with {}. {detail}",
        output.status
      )))
    }
  }
}

#[cfg(feature = "std")]
#[must_use = "this effect does nothing until it is run"]
pub fn capture_output<Word: AsRef<str>, ProgramService: Programs>(
  arguments: &[Word],
) -> impl Effect<String, Unprinted, ProgramService> {
  move |programs: &mut ProgramService| capture(arguments, programs)
}

#[cfg(feature = "std")]
#[must_use = "this effect does nothing until it is run"]
pub fn capture_text<Dependency: Programs>(
  mut command: Command,
) -> impl Effect<String, std::io::Error, Dependency> {
  move |programs: &mut Dependency| {
    let output = programs.capture(&mut command)?;

    match (output.status.code(), output) {
      (Some(0), done) => String::from_utf8(done.stdout).map_err(std::io::Error::other),
      (Some(_) | None, failed) => {
        let detail = std::str::from_utf8(&failed.stderr).map_err(std::io::Error::other)?;
        Err(std::io::Error::other(format!(
          "{} {}",
          failed.status,
          detail.trim()
        )))
      }
    }
  }
}

#[cfg(feature = "std")]
fn capture<Word: AsRef<str>, P: Programs>(
  arguments: &[Word],
  programs: &mut P,
) -> Result<String, Unprinted> {
  let (program, rest) = match arguments.split_first() {
    Some((program, rest)) => (program, rest),
    None => return Err(Unprinted::Absent),
  };
  let name = program.as_ref();
  let executable = executable(name, programs)?;
  let mut command = Command::new(executable);
  command.args(rest.iter().map(AsRef::as_ref));

  read_output(name, &mut command, programs)
}

#[cfg(feature = "std")]
fn executable<P: Programs>(name: &str, programs: &mut P) -> Result<PathBuf, Unprinted> {
  let Ok(resolution) = console_core_processes::launch_resolution();

  match resolution {
    console_core_processes::LaunchResolution::Search => provide(name)
      .run(programs)
      .map_err(|fault| Unprinted::Unran(name.to_string(), fault)),
    console_core_processes::LaunchResolution::System => Ok(PathBuf::from(name)),
  }
}

#[cfg(feature = "std")]
fn read_output<P: Programs>(
  name: &str,
  command: &mut Command,
  programs: &mut P,
) -> Result<String, Unprinted> {
  match programs.capture(command) {
    Ok(done) => {
      String::from_utf8(done.stdout).map_err(|fault| Unprinted::NotText(name.to_string(), fault))
    }
    Err(fault) => Err(Unprinted::Unran(name.to_string(), fault)),
  }
}

#[cfg(feature = "std")]
#[must_use = "this effect does nothing until it is run"]
pub fn path<ProgramService: Programs>() -> impl Effect<Option<String>, Never, ProgramService> {
  |programs: &mut ProgramService| {
    let Ok(configured) = programs.path_setting();
    let text = configured.as_deref().and_then(std::ffi::OsStr::to_str);

    Ok(text.reject(|value| value.is_empty()).map(str::to_owned))
  }
}

#[cfg(feature = "std")]
#[must_use = "this effect does nothing until it is run"]
pub fn path_entries<ProgramService: Programs>()
-> impl Effect<Option<Vec<std::path::PathBuf>>, Never, ProgramService> {
  |programs: &mut ProgramService| {
    let Ok(configured) = programs.path_setting();

    Ok(configured.map(|path| std::env::split_paths(&path).collect()))
  }
}

#[cfg(all(test, feature = "std"))]
mod tests {
  use super::*;

  #[test]
  fn no_two_programs_answer_to_the_same_name() {
    let mut names: Vec<&str> = EVERY
      .iter()
      .map(|program| {
        let Ok(name) = program.name();
        name
      })
      .collect();
    names.sort_unstable();
    let mut once = names.clone();
    once.dedup();

    assert_eq!(once, names, "two variants share a name");
  }

  #[test]
  fn registered_programs_use_the_directory_for_bare_names_and_keep_absolute_paths() {
    let directory = Path::new("/registered-programs");

    for program in EVERY {
      let Ok(name) = program.name();
      let path = Path::new(name);
      let Ok(command) = program.command_from(directory);
      let placed = Path::new(command.get_program());

      match path.components().next() {
        Some(std::path::Component::RootDir | std::path::Component::Prefix(_)) => {
          assert_eq!(placed, path)
        }
        Some(
          std::path::Component::Normal(_)
          | std::path::Component::CurDir
          | std::path::Component::ParentDir,
        )
        | None => {
          assert_eq!(path.file_name(), Some(std::ffi::OsStr::new(name)));
          assert_eq!(placed.parent(), Some(directory));
          assert_eq!(placed.file_name(), path.file_name());
        }
      }
    }
  }

  #[test]
  fn the_argv_starts_with_the_program() {
    let Ok(arguments) = Program::Hyprctl.arguments(&["monitors", "-j"]);

    assert_eq!(arguments, ["hyprctl", "monitors", "-j"]);
  }

  #[test]
  fn owned_words_are_carried_the_same_way() {
    let told = vec!["trash".to_string(), "--".to_string()];

    let Ok(words) = Program::Gio.words(told);

    assert_eq!(words, ["gio", "trash", "--"]);
  }
}
