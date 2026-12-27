//! Process and filesystem operations behind the Justfile's development recipes.

use console_core_iteration::reject::*;
use console_core_atomic_writes::{LocalFiles, filesystem};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};

use console_core_external_programs::{Program, command_for};
use console_core_never::Never;
use console_program_lifetime::{Effect, capture_output, wait_for_exit};

mod explicit;
mod machine;

const NIGHTLY: &str = "+nightly-2026-05-28";
const SERVO: &str = "crates/console-browser-renderer-servo";

pub(super) fn run(arguments: &[String]) -> io::Result<()> {
  let (name, flags) = arguments
    .split_first()
    .ok_or_else(|| io::Error::other("expected a Just recipe name"))?;
  dispatch(name, flags)
}

fn dispatch(name: &str, flags: &[String]) -> io::Result<()> {
  match name {
    "explicit" | "literals" => explicit::summary(name),
    "explicit-rust" | "explicit-batch" | "explicit-repair" | "explicit-apis" => {
      explicit::migration(name, flags)
    }
    "explicit-fix"
    | "explicit-fix-all"
    | "explicit-fix-reviewed"
    | "explicit-fix-branches"
    | "explicit-wrap"
    | "explicit-index-bulk"
    | "explicit-av1-transform-bounds"
    | "explicit-shadow-av1" => explicit::fix(name, flags),
    "unsafe-rust" => unsafe_rust(flags),
    _ => development(name, flags),
  }
}

fn development(name: &str, flags: &[String]) -> io::Result<()> {
  match name {
    "kernel-image"
    | "kernel"
    | "kernel-storage"
    | "kernel-storage-recovery"
    | "kernel-hibernation"
    | "kernel-task-scheduling"
    | "kernel-session"
    | "kernel-network"
    | "kernel-ipc-benchmark"
    | "kernel-input"
    | "kernel-browser"
    | "native-build"
    | "native-boot"
    | "native-check"
    | "compute-worker"
    | "compute-benchmark"
    | "video-presentation-benchmark" => machine::run(name, flags),
    "browser-pad-wasm" => browser_pad(),
    "browser" | "browser-servo-build" | "browser-servo" => browser(name, flags),
    "bench-ui" => bench_ui(flags),
    _ => maintenance(name),
  }
}

fn maintenance(name: &str) -> io::Result<()> {
  match name {
    "words" => words(),
    "shot" => shot(),
    _ => housekeeping(name),
  }
}

fn housekeeping(name: &str) -> io::Result<()> {
  match name {
    "capture" => capture_devices(),
    "lengths" => lengths(),
    "clean" => clean(),
    _unknown => Err(io::Error::other(format!("unknown Just recipe {name:?}"))),
  }
}

pub(super) struct Relative<'a>(&'a Path);

impl<'a> Relative<'a> {
  pub(super) fn new(path: &'a Path) -> io::Result<Self> {
    let mut parts = path.components().peekable();
    parts
      .peek()
      .ok_or_else(|| io::Error::other("missing file name"))?;
    parts
      .all(|part| matches!(part, Component::Normal(_)))
      .then_some(Self(path))
      .ok_or_else(|| io::Error::other(format!("invalid relative path {}", path.display())))
  }
}

impl AsRef<Path> for Relative<'_> {
  fn as_ref(&self) -> &Path {
    self.0
  }
}

fn command(program: Program) -> Result<Command, Never> {
  program.command()
}

fn cargo(arguments: &[&str]) -> Result<Command, Never> {
  let Ok(mut cargo) = command(Program::Cargo);
  cargo.args(arguments);

  Ok(cargo)
}

fn status(command: &mut Command) -> io::Result<ExitStatus> {
  wait_for_exit()
    .run(command)
    .map_err(|fault| io::Error::other(format!("could not run {command:?}: {fault}")))
}

fn checked(command: &mut Command) -> io::Result<()> {
  let exit = status(command)?;
  require_success(exit, command)
}

fn require_success(exit: ExitStatus, command: &Command) -> io::Result<()> {
  exit.success().then_some(()).ok_or_else(|| {
    io::Error::other(ChildExited {
      command: format!("{command:?}"),
      status: exit,
    })
  })
}

#[derive(Debug)]
struct ChildExited {
  command: String,
  status: ExitStatus,
}

impl fmt::Display for ChildExited {
  fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(text, "{} exited with {}", self.command, self.status)
  }
}

impl std::error::Error for ChildExited {}

pub(super) fn exit_code(fault: &io::Error) -> Result<ExitCode, Never> {
  let child = fault
    .get_ref()
    .and_then(|cause| cause.downcast_ref::<ChildExited>());

  match child.and_then(|failure| failure.status.code()) {
    Some(code) => status_code(code),
    None => Ok(ExitCode::FAILURE),
  }
}

pub(super) fn status_code(code: i32) -> Result<ExitCode, Never> {
  match u8::try_from(code) {
    Ok(byte) => Ok(ExitCode::from(byte)),
    Err(_outside_status_range) => Ok(ExitCode::FAILURE),
  }
}

fn output(command: &mut Command) -> io::Result<Vec<u8>> {
  command.stderr(Stdio::inherit());
  let result = capture_output().run(command)?;
  require_success(result.status, command)?;

  Ok(result.stdout)
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "The Just executable resolves the caller's tool locations, device and compiler settings once per recipe."
  )
)]
fn environment(key: &str) -> Result<Option<OsString>, Never> {
  Ok(std::env::var_os(key))
}

fn env_path(key: &str, fallback: impl AsRef<Path>) -> Result<PathBuf, Never> {
  let Ok(value) = environment(key);

  match value.reject(|path| path.is_empty()) {
    Some(path) => Ok(PathBuf::from(path)),
    None => Ok(fallback.as_ref().to_path_buf()),
  }
}

fn target_dir() -> Result<PathBuf, Never> {
  env_path("CARGO_TARGET_DIR", "target")
}

pub(super) fn temporary_dir() -> io::Result<PathBuf> {
  use console_core_temporary_directories::{LocalTemporaryDirectories, configured_root};
  let Ok(configured) = LocalTemporaryDirectories::run(configured_root());

  match configured.reject(|dir| dir.as_os_str().is_empty()) {
    Some(dir) => Ok(dir),
    None => default_temporary_dir(),
  }
}

#[cfg_attr(
  dylint_lib = "explicit085_no_shared_temporary",
  expect(
    explicit085_no_shared_temporary,
    reason = "When TMPDIR is unset, the development recipes prefer the existing per-user SSD folder. Fixture files are created exclusively and release directories are private."
  )
)]
fn default_temporary_dir() -> io::Result<PathBuf> {
  let root = Path::new("/var/tmp");
  let Ok(user) = environment("USER");
  let name = match user
    .as_deref()
    .and_then(|value| Path::new(value).file_name())
  {
    Some(name) => Relative::new(Path::new(name))?,
    None => return Ok(root.to_path_buf()),
  };
  resolve_temporary(root, root.join(name))
}

fn resolve_temporary(root: &Path, candidate: PathBuf) -> io::Result<PathBuf> {
  match LocalFiles::run(filesystem::metadata(&candidate)) {
    Ok(info) => choose_directory(info, candidate, root),
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(root.to_path_buf()),
      std::cmp::Ordering::Greater | std::cmp::Ordering::Less => Err(fault),
    },
  }
}

fn choose_directory(
  info: fs::Metadata,
  candidate: PathBuf,
  fallback: &Path,
) -> io::Result<PathBuf> {
  match info.file_type().is_dir().then_some(candidate) {
    Some(path) => Ok(path),
    None => Ok(fallback.to_path_buf()),
  }
}

fn install(source: &Path, target: &Path) -> io::Result<()> {
  let Ok(folder) = parent(target);
  LocalFiles::run(filesystem::create_folders(folder))?;

  let bytes = LocalFiles::run(filesystem::read(source))?;
  let mode = fs::Permissions::from_mode(0o644);
  LocalFiles::run(console_core_atomic_writes::whole_with_permissions(
    target, &bytes, mode,
  ))
  .map_err(io::Error::other)
}

fn parent(path: &Path) -> Result<&Path, Never> {
  match path
    .parent()
    .reject(|folder| folder.as_os_str().is_empty())
  {
    Some(folder) => Ok(folder),
    None => Ok(Path::new(".")),
  }
}

fn unsafe_rust(arguments: &[String]) -> io::Result<()> {
  let directory = Path::new("target/unsafe-rust");
  LocalFiles::run(filesystem::create_folders(directory))?;
  let executable = directory.join("check");
  let Ok(mut rustc) = command(Program::Rustc);
  let sysroot = output(rustc.args([NIGHTLY, "--print", "sysroot"]))?;
  let root = std::str::from_utf8(&sysroot).map_err(io::Error::other)?;
  let libraries = Path::new(root.trim_end()).join("lib");
  let mut link = std::ffi::OsString::from("link-args=-Wl,-rpath,");
  link.push(libraries.as_os_str());

  let Ok(mut tool) = command(Program::Rustc);
  checked(
    tool
      .args([NIGHTLY, "--edition=2024", "-O", "-L"])
      .arg(libraries)
      .arg("-C")
      .arg(link)
      .args(["tools/unsafe-rust.rs", "-o"])
      .arg(&executable),
  )?;
  let Ok(mut executable_command) = command_for(executable);
  checked(executable_command.args(arguments))
}

fn browser_pad() -> io::Result<()> {
  let wasm = Path::new("target/browser-pad/pad.wasm");
  let Ok(folder) = parent(wasm);
  LocalFiles::run(filesystem::create_folders(folder))?;
  let Ok(mut tool) = command(Program::Rustc);
  checked(
    tool
      .args([
        "+1.98.0",
        "--edition=2024",
        "--crate-type=cdylib",
        "--target=wasm32-unknown-unknown",
        "-C",
        "opt-level=z",
        "-C",
        "lto",
        "-C",
        "panic=abort",
        "-C",
        "strip=symbols",
        "crates/console-browser-extension/wasm/pad.rs",
        "-o",
      ])
      .arg(wasm),
  )?;
  install(
    wasm,
    Path::new("crates/console-browser-extension/web/pad.wasm"),
  )
}

fn browser(name: &str, arguments: &[String]) -> io::Result<()> {
  let Ok(servo) = env_path("CONSOLE_SERVO_TARGET_DIR", Path::new(SERVO).join("target"));
  let worker = servo.join("debug/console-browser-renderer-servo");

  match name {
    "browser" => {
      let Ok(mut build_command) = cargo(&[
        "build",
        "--quiet",
        "--locked",
        "-p",
        "console-application-browser",
        "-p",
        "console-browser-renderer-chromium",
      ]);
      checked(&mut build_command)?;
      let Ok(target_root) = target_dir();
      let Ok(mut executable_command) =
        command_for(target_root.join("debug/console-application-browser"));
      checked(
        executable_command
          .env("CONSOLE_BROWSER_SERVO_WORKER", worker)
          .args(arguments),
      )
    }
    "browser-servo-build" => {
      let Ok(mut build_command) = cargo(&["build", "--locked", "--manifest-path"]);
      checked(
        build_command
          .arg(Path::new(SERVO).join("Cargo.toml"))
          .arg("--target-dir")
          .arg(servo),
      )
    }
    "browser-servo" => {
      let Ok(mut build_command) = cargo(&[
        "run",
        "--quiet",
        "--locked",
        "-p",
        "console-application-browser",
        "--",
        "--servo-worker",
      ]);
      checked(build_command.arg(worker).args(arguments))
    }
    _unknown => Err(io::Error::other(format!("unknown browser recipe {name:?}"))),
  }
}

fn bench_ui(arguments: &[String]) -> io::Result<()> {
  let Ok(mut build_command) = cargo(&[
    "bench",
    "--locked",
    "-p",
    "console-status-bar",
    "-p",
    "console-application-browser",
    "-p",
    "console-draw-painting",
    "-p",
    "console-applications",
    "-p",
    "console-application-files",
    "-p",
    "console-application-calculator",
    "--bench",
    "status_bar",
    "--bench",
    "browser_ui",
    "--bench",
    "picture_painting",
    "--bench",
    "launcher_search",
    "--bench",
    "folder_listing",
    "--bench",
    "calculator_keypad",
    "--",
  ]);
  checked(build_command.args(arguments))
}

fn words() -> io::Result<()> {
  let Ok(mut build_command) = cargo(&["x", "test", "vocabulary"]);
  let result = output(&mut build_command)?;
  let directory = std::str::from_utf8(&result).map_err(io::Error::other)?;
  let log = LocalFiles::run(filesystem::read(
    Path::new(directory.trim_end()).join("console.log"),
  ))?;
  use std::io::Write;
  io::stdout().lock().write_all(&log)
}

fn shot() -> io::Result<()> {
  let Ok(mut build_command) = cargo(&[
    "x",
    "alone",
    "cargo",
    "run",
    "--quiet",
    "--bin",
    "console-desktop",
    "--",
    "shot",
    "desktop.png",
  ]);
  checked(&mut build_command)?;
  println!("desktop.png");

  Ok(())
}

fn from_device(remote_command: &str) -> io::Result<Vec<u8>> {
  let Ok(destination) = environment("CONSOLE_HOST");
  let host = destination
    .reject(|value| value.is_empty())
    .ok_or_else(|| io::Error::other("set CONSOLE_HOST to the SSH destination for the device"))?;
  let Ok(mut tool) = command(Program::Ssh);
  output(tool.arg("--").arg(host).arg(remote_command))
}

fn capture_devices() -> io::Result<()> {
  let captured =
    from_device("cd /etc/console && cargo run --release --locked --quiet --bin capture-devices")?;
  save_fixture(
    "crates/console-input-gamepad/fixtures/devices.json",
    &captured,
  )
}

fn lengths() -> io::Result<()> {
  let captured = from_device("cat /home/*/.local/state/console/checked")?;
  let mut lines: Vec<_> = captured
    .split_inclusive(|byte| *byte == b'\n')
    .map(|line| match line.strip_suffix(b"\n") {
      Some(text) => text,
      None => line,
    })
    .collect();
  lines.sort_unstable();
  let mut sorted = Vec::with_capacity(captured.len());

  for line in lines {
    sorted.extend_from_slice(line);
    sorted.push(b'\n');
  }

  save_fixture("crates/console-test-stages/fixtures/lengths", &sorted)
}

fn save_fixture(path: &str, bytes: &[u8]) -> io::Result<()> {
  LocalFiles::run(console_core_atomic_writes::whole(Path::new(path), bytes))
    .map_err(io::Error::other)?;
  let Ok(mut tool) = command(Program::Git);
  checked(tool.args(["diff", "--stat", "--", path]))
}

fn clean() -> io::Result<()> {
  for directory in [".stage", "target"] {
    clean_entry(directory)?;
  }

  Ok(())
}

fn clean_entry(directory: &str) -> io::Result<()> {
  match LocalFiles::run(filesystem::link_metadata(directory)) {
    Ok(info) => match (info.is_dir(), directory) {
      (true, path) => LocalFiles::run(filesystem::remove_folder_tree(path)),
      (false, path) => LocalFiles::run(filesystem::remove_file(path)),
    },
    Err(fault) => ignore_missing(fault),
  }
}

pub(super) fn ignore_missing(fault: io::Error) -> io::Result<()> {
  (fault.kind() == ErrorKind::NotFound)
    .then_some(())
    .ok_or(fault)
}

pub(super) fn require_file(path: &Path) -> io::Result<()> {
  let info = LocalFiles::run(filesystem::metadata(path))?;
  info
    .is_file()
    .then_some(())
    .ok_or_else(|| io::Error::other(format!("{} is not a file", path.display())))
}

fn read_lines<State>(
  reader: impl std::io::BufRead,
  state: &mut State,
  accept: impl Fn(&mut State, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
  let mut line = Vec::new();

  for next in reader.bytes() {
    dispatch_byte(next, &mut line, state, &accept)?;
  }

  accept(state, &line)
}

fn dispatch_byte<State>(
  next: io::Result<u8>,
  line: &mut Vec<u8>,
  state: &mut State,
  accept: &impl Fn(&mut State, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
  let byte = next?;

  match byte {
    b'\n' => {
      accept(state, line)?;
      line.clear();
    }
    other => append_byte(line, other)?,
  }

  Ok(())
}

fn append_byte(line: &mut Vec<u8>, byte: u8) -> io::Result<()> {
  (line.len() < 1_048_576).then_some(()).ok_or_else(|| {
    io::Error::new(
      ErrorKind::InvalidData,
      "child output line exceeds one megabyte",
    )
  })?;
  line.push(byte);
  Ok(())
}

fn prefixed(prefix: &str, value: impl AsRef<OsStr>) -> Result<std::ffi::OsString, Never> {
  let mut word = std::ffi::OsString::from(prefix);
  word.push(value);

  Ok(word)
}
