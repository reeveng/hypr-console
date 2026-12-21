//! Selecting a Hyprland instance and invoking its command line tools.
//!
//! Session discovery can inspect another account's runtime directory. It opens
//! the lock relative to the instance directory and refuses symlinks and FIFOs.

use rustix::fs::FileType;
use std::collections::BTreeSet;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_external_programs::Program;
use console_core_never::Never;
use console_operating_system_files::transactions::{
  open_directory_at_no_follow, open_directory_no_follow, open_nonblocking_read_at,
};

use console_core_external_programs::Programs;

use crate::socket::{self, Socket};
use crate::{DispatchResult, Effect, LocalCompositor};

pub const SIGNATURE: &str = "HYPRLAND_INSTANCE_SIGNATURE";
pub const DISPLAY: &str = "WAYLAND_DISPLAY";

pub fn control_name() -> Result<&'static str, Never> {
  Program::Hyprctl.name()
}

pub fn control() -> Result<Command, Never> {
  Program::Hyprctl.command()
}

pub fn verify_configuration(config: &Path) -> Result<Command, Never> {
  let Ok(mut command) = Program::Hyprland.command();
  command.args(["--verify-config", "-c"]).arg(config);

  Ok(command)
}

#[cfg_attr(
  dylint_lib = "explicit082_no_built_shell_line",
  expect(
    explicit082_no_built_shell_line,
    reason = "Hyprland's -c option takes a configuration file path"
  )
)]
pub fn launch_arguments(config: &str) -> Result<Vec<String>, Never> {
  Program::Hyprland.arguments(&["-c", config])
}

pub fn start_command(config: &Path) -> Result<Command, Never> {
  let Ok(mut command) = Program::StartHyprland.command();
  command.args(["--", "--config"]).arg(config);

  Ok(command)
}

#[must_use = "this effect does nothing until it is run"]
pub fn create_headless<ProgramService: Programs>(
  mut command: Command,
) -> impl Effect<DispatchResult, Never, ProgramService> {
  move |programs: &mut ProgramService| {
    crate::run_control(command.args(["output", "create", "headless"]), programs)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn responds<ProgramService: Programs>(
  signature: &str,
) -> impl Effect<InstanceStatus, Never, ProgramService> {
  move |programs: &mut ProgramService| {
    let Ok(mut command) = control();

    Ok(
      match programs.capture(command.args(["-i", signature, "version"])) {
        Ok(output) => match output.status.code() {
          Some(0) => InstanceStatus::Responding,
          Some(_) | None => InstanceStatus::Unreachable,
        },
        Err(_unavailable) => InstanceStatus::Unreachable,
      },
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceStatus {
  Responding,
  Unreachable,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Session {
  pub runtime: PathBuf,
  pub signature: String,
  pub display: String,
}

pub trait Sessions {
  fn discover(&mut self, runtime: &Path) -> io::Result<Session>;

  fn signatures(&mut self, runtime: &Path) -> io::Result<BTreeSet<String>>;

  fn display(&mut self, directory: &Path) -> io::Result<Option<String>>;

  fn connect(&mut self, at: &Path) -> rustix::io::Result<()>;
}

impl Sessions for LocalCompositor {
  fn discover(&mut self, runtime: &Path) -> io::Result<Session> {
    Session::discover_local(runtime)
  }

  fn signatures(&mut self, runtime: &Path) -> io::Result<BTreeSet<String>> {
    local_signatures(runtime)
  }

  fn display(&mut self, directory: &Path) -> io::Result<Option<String>> {
    local_display(directory)
  }

  fn connect(&mut self, at: &Path) -> rustix::io::Result<()> {
    connect_locally(at)
  }
}

impl Session {
  #[must_use = "this effect does nothing until it is run"]
  pub fn discover<SessionService: Sessions>(
    runtime: &Path,
  ) -> impl Effect<Self, io::Error, SessionService> {
    move |sessions: &mut SessionService| sessions.discover(runtime)
  }

  fn discover_local(runtime: &Path) -> io::Result<Self> {
    let root = open_directory_no_follow(runtime)
      .and_then(|runtime_fd| {
        open_directory_at_no_follow(&runtime_fd, Path::new(socket::DIRECTORY))
      })
      .map_err(|fault| {
        io::Error::new(
          io::Error::from(fault).kind(),
          format!(
            "looking for a Hyprland session in {}: {fault}",
            runtime.display()
          ),
        )
      })?;
    let mut candidates = Vec::new();
    let entries = LocalFiles::run(filesystem::read_directory(runtime.join(socket::DIRECTORY)))
      .map_err(|fault| {
        io::Error::new(
          fault.kind(),
          format!(
            "looking for a Hyprland session in {}: {fault}",
            runtime.display()
          ),
        )
      })?;

    for entry in entries.flatten() {
      let signature = match entry.file_name().into_string() {
        Ok(signature) => signature,
        Err(_non_unicode_signature) => continue,
      };
      let metadata = match entry.metadata() {
        Ok(metadata) => metadata,
        Err(_unavailable) => continue,
      };

      candidates.extend(metadata.is_dir().then(|| {
        let modified = match metadata.modified() {
          Ok(modified) => Some(modified),
          Err(_modification_time_unavailable) => None,
        };
        (modified, signature)
      }));
    }

    candidates.sort_unstable();

    for (_, signature) in candidates.into_iter().rev() {
      let directory = match socket::instance_directory(runtime, &signature) {
        Ok(directory) => directory,
        Err(_invalid_signature) => continue,
      };
      let instance = match open_directory_at_no_follow(&root, Path::new(&signature)) {
        Ok(instance) => instance,
        Err(_instance_unavailable) => continue,
      };
      let display = match display_at(&instance) {
        Ok(Some(name)) => name,
        Ok(None) => continue,
        Err(fault) => {
          console_core_logging::debug!("reading compositor instance {signature}: {fault}");

          continue;
        }
      };
      #[cfg_attr(
        dylint_lib = "explicit086_no_climbing_join",
        expect(
          explicit086_no_climbing_join,
          reason = "display_at only returns wayland- followed by ASCII digits"
        )
      )]
      let display_path = runtime.join(&display);
      let display_metadata = match LocalFiles::run(filesystem::link_metadata(&display_path)) {
        Ok(metadata) => metadata,
        Err(_display_unavailable) => continue,
      };

      match FileType::from_raw_mode(display_metadata.mode()) {
        FileType::Socket => {}
        FileType::RegularFile
        | FileType::Directory
        | FileType::Symlink
        | FileType::Fifo
        | FileType::CharacterDevice
        | FileType::BlockDevice
        | FileType::Unknown => continue,
      }

      match connect_locally(&directory.join(Socket::Requests)) {
        Ok(()) => {
          return Ok(Self {
            runtime: runtime.to_owned(),
            signature,
            display,
          });
        }
        Err(fault) => {
          console_core_logging::debug!("connecting to compositor instance {signature}: {fault}")
        }
      }
    }

    Err(io::Error::new(
      io::ErrorKind::NotFound,
      format!(
        "no Hyprland session with a Wayland socket in {}",
        runtime.display()
      ),
    ))
  }

  pub fn apply(&self, command: &mut Command) -> Result<(), Never> {
    command
      .env("XDG_RUNTIME_DIR", &self.runtime)
      .env(SIGNATURE, &self.signature)
      .env(DISPLAY, &self.display);

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn signatures<SessionService: Sessions>(
  runtime: &Path,
) -> impl Effect<BTreeSet<String>, io::Error, SessionService> {
  move |sessions: &mut SessionService| sessions.signatures(runtime)
}

fn local_signatures(runtime: &Path) -> io::Result<BTreeSet<String>> {
  let entries = LocalFiles::run(filesystem::read_directory(runtime.join(socket::DIRECTORY)))?;

  Ok(
    entries
      .flatten()
      .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
      .filter_map(|entry| match entry.file_name().into_string() {
        Ok(signature) => Some(signature),
        Err(_non_unicode_signature) => None,
      })
      .collect(),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn display_in<SessionService: Sessions>(
  directory: &Path,
) -> impl Effect<Option<String>, io::Error, SessionService> {
  move |sessions: &mut SessionService| sessions.display(directory)
}

fn local_display(directory: &Path) -> io::Result<Option<String>> {
  let directory_fd = open_directory_no_follow(directory)?;

  display_at(&directory_fd)
}

fn display_at(directory: impl std::os::fd::AsFd) -> io::Result<Option<String>> {
  let file = open_nonblocking_read_at(directory, Path::new(LOCK_FILE))?;
  let metadata = console_core_atomic_writes::run_shared(
    console_core_atomic_writes::filesystem::file_metadata(),
    &file,
  )?;

  match metadata.is_file().then_some(file) {
    Some(lock) => {
      let said = console_core_bounded_reads::run(lock, console_core_bounded_reads::text(4096))?;
      let Ok(display) = display_from_lock(&said);

      Ok(display)
    }
    None => Ok(None),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn connects<SessionService: Sessions>(
  at: &Path,
) -> impl Effect<(), rustix::io::Errno, SessionService> {
  move |sessions: &mut SessionService| sessions.connect(at)
}

fn connect_locally(at: &Path) -> rustix::io::Result<()> {
  use rustix::net::{
    AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with,
  };

  let address = SocketAddrUnix::new(at)?;
  let socket = socket_with(
    AddressFamily::UNIX,
    SocketType::STREAM,
    SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
    None,
  )?;

  connect(&socket, &address)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DisplayName {
  ADisplay,
  SomethingElse,
}

fn classify_display(name: &str) -> Result<DisplayName, Never> {
  let rest = match name.strip_prefix("wayland-") {
    Some(rest) => rest,
    None => return Ok(DisplayName::SomethingElse),
  };

  let non_digit = rest.bytes().find(|byte| !byte.is_ascii_digit());

  Ok(match (rest.as_bytes(), non_digit) {
    ([_, ..], None) => DisplayName::ADisplay,
    ([], _) | (_, Some(_)) => DisplayName::SomethingElse,
  })
}

pub const LOCK_FILE: &str = "hyprland.lock";

pub fn display_from_lock(said: &str) -> Result<Option<String>, Never> {
  let name = match said.lines().nth(1) {
    Some(name) => name.trim().to_string(),
    None => return Ok(None),
  };

  let Ok(names) = classify_display(&name);

  Ok(match names {
    DisplayName::ADisplay => Some(name),
    DisplayName::SomethingElse => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn installed_sessions_use_the_watchdog_and_keep_the_config_path_as_one_argument() {
    let at = Path::new("/a directory/monitor.lua");
    let Ok(command) = start_command(at);
    let Ok(watchdog) = Program::StartHyprland.name();

    assert_eq!(command.get_program(), watchdog);
    assert_eq!(
      command.get_args().collect::<Vec<_>>(),
      ["--", "--config", "/a directory/monitor.lua"]
    );
  }

  #[test]
  fn discovery_pairs_the_instance_with_its_own_display() -> Result<(), Box<dyn std::error::Error>>
  {
    let directory = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("hyprland-discovery"),
    )?;
    let runtime = directory.as_path();
    let instance = runtime.join(socket::DIRECTORY).join("mine");
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_folders(&instance),
    )?;
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::create_folders(
        runtime.join(socket::DIRECTORY).join("incomplete"),
      ),
    )?;
    let record = instance.join(LOCK_FILE);
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(
      &record,
      b"42\nwayland-8\n",
    ))?;
    let control = console_operating_system_linux::unix_stream::LocalSocket::run(
      console_operating_system_linux::unix_stream::bind(instance.join(Socket::Requests)),
    )?;
    let _display = console_operating_system_linux::unix_stream::LocalSocket::run(
      console_operating_system_linux::unix_stream::bind(runtime.join("wayland-8")),
    )?;
    let _other = console_operating_system_linux::unix_stream::LocalSocket::run(
      console_operating_system_linux::unix_stream::bind(runtime.join("wayland-9")),
    )?;

    let discover = LocalCompositor::run(Session::discover(runtime))?;
    assert_eq!(
      discover,
      Session {
        runtime: runtime.to_owned(),
        signature: "mine".to_owned(),
        display: "wayland-8".to_owned(),
      }
    );

    drop(control);
    assert_eq!(
      LocalCompositor::run(Session::discover(runtime))
        .unwrap_err()
        .kind(),
      io::ErrorKind::NotFound,
      "a socket left on disk after the compositor dies cannot be selected",
    );

    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_folder_tree(runtime),
    )?;
    Ok(())
  }

  #[test]
  fn a_socket_named_after_a_display_is_not_the_display() {
    let named = |name: &str| {
      let Ok(named) = classify_display(name);

      named
    };

    assert_eq!(named("wayland-1"), DisplayName::ADisplay);
    assert_eq!(named("wayland-12"), DisplayName::ADisplay);
    assert_eq!(named("wayland-1.lock"), DisplayName::SomethingElse);
    assert_eq!(
      named("wayland-2-console-paper.sock"),
      DisplayName::SomethingElse,
      "the wallpaper daemon opens this beside the display it draws on, and it is \
             not the display"
    );
    assert_eq!(named("wayland-"), DisplayName::SomethingElse);
    assert_eq!(named("waylandish"), DisplayName::SomethingElse);
    assert_eq!(named("pipewire-0"), DisplayName::SomethingElse);
  }

  #[test]
  fn a_compositor_says_which_display_it_bound_on_the_second_line() {
    assert_eq!(
      display_from_lock("2015407\nwayland-1\n"),
      Ok(Some("wayland-1".to_string()))
    );
    assert_eq!(
      display_from_lock("2015407\nwayland-12"),
      Ok(Some("wayland-12".to_string()))
    );
  }

  #[test]
  fn a_lock_caught_half_written_names_no_display() {
    assert_eq!(display_from_lock(""), Ok(None));
    assert_eq!(
      display_from_lock("2015407\n"),
      Ok(None),
      "the pid is written before the display is"
    );
    assert_eq!(
      display_from_lock("2015407\nwayl"),
      Ok(None),
      "and the display is written a byte at a time"
    );
  }
}
