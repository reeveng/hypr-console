//! Device check operations that need the device's kernel, files, or session.
//!
//! Deployment confirmation reserves exit status 1 for a declined prompt.
//! Session setup failures use a separate status so the caller can prompt in
//! the terminal. InputPlumber replies before releasing a chord, so the chord
//! command gives it time to release before a caller can repeat the chord.

use console_core_iteration::reject::*;
use console_core_places::LocalPlaces;
use console_core_time::Duration;
use std::collections::{BTreeSet, VecDeque};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};

use console_bus::connection::Bus;
use console_bus::connection::{Connector, Effect, LocalBus};
use console_bus::messages::{Kind, Message, Value};
use console_compositor::session::Session;
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_external_programs::{LocalPrograms, Program, Programs};
use console_core_internal_programs::{CONFIRM_DOES, InternalProgram};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_input_gamepad::front;
use console_repository::RelativePath;
use console_waiting::clock::{Clock, LiveClock};

use crate::machine::LocalCommands;
use crate::migration_files::{self, HomeMove, Move, MovePaths};

#[derive(PartialEq, Eq)]
enum CompositeDevices {
  Found,
  Absent,
}

impl From<bool> for CompositeDevices {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Found,
      false => Self::Absent,
    }
  }
}

enum DeviceClaim {
  Claimed,
  Unclaimed,
}

impl From<bool> for DeviceClaim {
  fn from(claimed: bool) -> Self {
    match claimed {
      true => Self::Claimed,
      false => Self::Unclaimed,
    }
  }
}

enum Visit {
  New,
  Seen,
}

impl From<bool> for Visit {
  fn from(new: bool) -> Self {
    match new {
      true => Self::New,
      false => Self::Seen,
    }
  }
}

enum ThemePath {
  BeneathRoot,
  OutsideRoot,
}

impl From<bool> for ThemePath {
  fn from(beneath_root: bool) -> Self {
    match beneath_root {
      true => Self::BeneathRoot,
      false => Self::OutsideRoot,
    }
  }
}

enum IconEntry {
  Directory,
  File,
}

impl From<bool> for IconEntry {
  fn from(directory: bool) -> Self {
    match directory {
      true => Self::Directory,
      false => Self::File,
    }
  }
}

#[must_use]
pub fn dispatch(words: &[String]) -> Result<Option<ExitCode>, Never> {
  let (verb, arguments) = match words.split_first() {
    Some(command) => command,
    None => return Ok(None),
  };

  let result = match (verb.as_str(), arguments) {
    ("device-session", [owner, program, arguments_2 @ ..]) => {
      let Ok(mut child) = console_core_external_programs::command_for(program);
      child.args(arguments_2);
      let Ok(status) = in_session(owner, child);
      return Ok(Some(status));
    }
    ("device-confirm", [label, question]) => {
      let Ok(program) = InternalProgram::Confirm.path();
      let Ok(mut card) = console_core_external_programs::command_for(program);
      card.env(CONFIRM_DOES, label).arg(question);
      let Ok(status) = in_session("-", card);
      return Ok(Some(status));
    }
    ("device-session", _) => Err(io::Error::from(InvalidRequest::Session)),
    (console_awake::heartbeat::COMMAND, []) => {
      console_awake::heartbeat::LocalHeartbeat::run(console_awake::heartbeat::run(
        io::stdin().lock(),
        io::stdout().lock(),
        console_awake::heartbeat::EVERY,
      ))
    }
    ("device-inspect", arguments_3) => inspect(arguments_3),
    ("device-progress", arguments_4) => device_progress(arguments_4),
    ("migration-move-home", [old, new]) => migration_files::move_home(HomeMove { old, new })
      .run(&mut (LocalPlaces, LocalFiles, LocalCommands))
      .map(|outcome| match outcome {
        Move::Finished => println!("  {old} -> {new}"),
        Move::Skipped => {}
      }),
    ("migration-move-pictures", [old, new]) => migration_files::move_pictures(MovePaths {
      from: Path::new(old),
      to: Path::new(new),
    })
    .run(&mut (LocalFiles, LocalCommands)),
    ("migration-sweep", [into, patterns @ ..]) => {
      migration_files::sweep(Path::new(into), patterns).run(&mut (LocalFiles, LocalCommands))
    }
    ("device-repeat-chord", [count, capabilities @ ..]) => {
      let capabilities_2: Vec<_> = capabilities.iter().map(String::as_str).collect();
      count
        .parse::<u32>()
        .map_err(|_| io::Error::from(InvalidRequest::ChordCount))
        .and_then(|count_2| {
          let Ok(mut clock) = LiveClock::started();
          repeat_chord(count_2, &capabilities_2, &mut clock).run(&mut LocalBus)
        })
    }
    ("device-runtime-file", [operation, at]) => runtime_file(operation, Path::new(at)),
    _ => return Ok(None),
  };

  Ok(Some(match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("console {verb}: {fault}");
      ExitCode::FAILURE
    }
  }))
}

enum InvalidRequest {
  Session,
  ChordCount,
  SessionUid,
  Inspection,
  ProgressValue,
  ProgressRange,
  ProgressOperation,
  MissingRuntime,
  RuntimeOperation,
  RuntimeFileName,
}

impl From<InvalidRequest> for io::Error {
  fn from(fault: InvalidRequest) -> Self {
    let message = match fault {
      InvalidRequest::Session => "device-session OWNER PROGRAM [ARG ...]",
      InvalidRequest::ChordCount => "invalid chord count",
      InvalidRequest::SessionUid => "invalid session UID",
      InvalidRequest::Inspection => "unknown device inspection or arguments",
      InvalidRequest::ProgressValue => "invalid progress value",
      InvalidRequest::ProgressRange => "progress is beyond 100 percent",
      InvalidRequest::ProgressOperation => "invalid progress operation",
      InvalidRequest::MissingRuntime => "XDG_RUNTIME_DIR is missing",
      InvalidRequest::RuntimeOperation => "unknown runtime file operation",
      InvalidRequest::RuntimeFileName => "the runtime file must be a single name",
    };

    Self::new(io::ErrorKind::InvalidInput, message)
  }
}

#[must_use]
fn in_session(owner: &str, mut command: Command) -> Result<ExitCode, Never> {
  const SESSION_UNAVAILABLE: u8 = 97;
  let launch = |program: &mut Command| {
    let uid = match owner {
      "-" => {
        let Ok(user) =
          console_core_places::Locations::user_id(&mut console_core_places::LocalPlaces);
        user
      }
      name => {
        let Ok(mut id) = Program::Id.command();
        let text = LocalPrograms::run(read_program(id.args(["-u", "--", name])))?;
        text
          .trim()
          .parse::<u32>()
          .map_err(|_| InvalidRequest::SessionUid)?
      }
    };
    let account = uid.to_string();
    let relative = single_name(Path::new(&account))?;
    let session = console_compositor::LocalCompositor::run(Session::discover(
      Path::new("/run/user").join(relative).as_path(),
    ))?;
    let Ok(()) = session.apply(program);

    let Err(fault) = console_core_external_programs::Effect::run(
      console_core_external_programs::replace_process(),
      program,
    );
    Ok::<_, io::Error>(fault)
  };

  Ok(match launch(&mut command) {
    Ok(fault) => {
      console_core_logging::warn!(
        "console device-session: {:?}: {fault}",
        command.get_program()
      );
      ExitCode::from(SESSION_UNAVAILABLE)
    }
    Err(fault) => {
      console_core_logging::warn!("console device-session: {fault}");
      ExitCode::from(SESSION_UNAVAILABLE)
    }
  })
}

fn inspect(arguments: &[String]) -> io::Result<()> {
  let words: Vec<&str> = arguments.iter().map(String::as_str).collect();

  match words.as_slice() {
    ["boot-menu"] => boot_menu(),
    ["claimed-gamepad"] => claimed_gamepad(),
    ["input-holders"] => inspect_holders(),
    ["icons-missing", theme, icons @ ..] => {
      missing_icons(Path::new("/usr/share/icons"), theme, icons)
    }
    _ => Err(io::Error::from(InvalidRequest::Inspection)),
  }
}

fn inspect_holders() -> io::Result<()> {
  let holders = LocalFiles::run(input_holders())?;

  for (command, path) in holders {
    println!("{command} {}", path.display());
  }

  Ok(())
}

fn device_progress(arguments: &[String]) -> io::Result<()> {
  use console_notifications_client::updating::{self, Progress};

  let write = |amount: &str, label: &str| {
    let permille: u16 = amount.parse().map_err(|_| InvalidRequest::ProgressValue)?;

    match permille.cmp(&updating::WHOLE) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Greater => return Err(io::Error::from(InvalidRequest::ProgressRange)),
    }

    let Ok(()) =
      console_notifications_client::LocalNotifications::run(updating::wrote(&Progress {
        permille,
        label: label.to_owned(),
      }));
    Ok(())
  };

  let (operation, operands) = match arguments.split_first() {
    Some(parts) => parts,
    None => return Err(io::Error::from(InvalidRequest::ProgressOperation)),
  };

  match (operation.as_str(), operands) {
    ("clear", []) => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(updating::clear());
      Ok(())
    }
    ("write", [amount, label]) => write(amount, label),
    ("then", [amount, label, program, words @ ..]) => {
      write(amount, label)?;
      let Ok(mut command) = console_core_external_programs::command_for(program);
      command.args(words);
      let Err(fault) = console_core_external_programs::Effect::run(
        console_core_external_programs::replace_process(),
        &mut command,
      );
      Err(fault)
    }
    _ => Err(io::Error::from(InvalidRequest::ProgressOperation)),
  }
}

fn runtime_file(operation: &str, at: &Path) -> io::Result<()> {
  let name = single_name(at)?;
  let Ok(runtime_directory) = LocalPlaces::run(console_core_places::runtime());
  let runtime = runtime_directory.ok_or(InvalidRequest::MissingRuntime)?;
  let path = runtime.join(name);

  let result = match operation {
    "read" => console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(path),
    )
    .map(|contents| print!("{contents}")),
    "remove" => console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_file(path),
    ),
    _ => return Err(io::Error::from(InvalidRequest::RuntimeOperation)),
  };

  match result {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

fn single_name(path: &Path) -> io::Result<RelativePath<'_>> {
  let mut components = path.components();

  match (components.next(), components.next()) {
    (Some(Component::Normal(_)), None) => {
      RelativePath::new(path).map_err(|fault| io::Error::new(io::ErrorKind::InvalidInput, fault))
    }
    _ => Err(io::Error::from(InvalidRequest::RuntimeFileName)),
  }
}

#[must_use = "this effect does nothing until it is run"]
fn read_program<Dependency: Programs>(
  command: &mut Command,
) -> impl Effect<String, io::Error, Dependency> {
  move |programs: &mut Dependency| read_with(command, programs)
}

fn read_with(command: &mut Command, programs: &mut impl Programs) -> io::Result<String> {
  let output = programs.capture(command)?;

  match output.status.code() {
    Some(0) => String::from_utf8(output.stdout)
      .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault)),
    Some(_) | None => {
      let stderr = match std::str::from_utf8(&output.stderr) {
        Ok(text) => text.trim().to_owned(),
        Err(fault) => format!("stderr is not UTF-8: {fault}"),
      };
      Err(io::Error::other(format!(
        "{command:?} {}: {stderr}",
        output.status
      )))
    }
  }
}

fn boot_menu() -> io::Result<()> {
  const VARIABLE: &str =
    "/sys/firmware/efi/efivars/LoaderConfigTimeoutOneShot-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";
  let mounts = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(crate::snapshot::MOUNTS),
  )?;
  let Ok(observed) = crate::snapshot::root_in(mounts.as_bytes());
  let root_bytes = observed.ok_or_else(|| io::Error::other("root mount is missing"))?;
  let root = std::str::from_utf8(root_bytes).map_err(io::Error::other)?;
  let left = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read(VARIABLE),
  ) {
    Ok(bytes) => {
      let contents = bytes
        .get(4..)
        .ok_or_else(|| io::Error::other("truncated EFI variable"))?;
      let (words, _) = contents.as_chunks::<2>();
      let text: Vec<u16> = words
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .take_while(|word| *word != 0)
        .collect();
      String::from_utf16(&text)
        .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))?
    }
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => String::new(),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
    },
  };
  println!("{root}\n{left}");
  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
fn input_holders<Dependency: filesystem::FileSystem>()
-> impl Effect<BTreeSet<(String, PathBuf)>, io::Error, Dependency> {
  move |files: &mut Dependency| holders_with(files)
}

fn holders_with(
  files: &mut impl filesystem::FileSystem,
) -> io::Result<BTreeSet<(String, PathBuf)>> {
  let mut holders = BTreeSet::new();

  let processes = filesystem::read_directory("/proc").run(files)?;

  for process in processes.flatten() {
    let name = process.file_name();

    let process_number = match name.to_str() {
      Some(text) => text.parse::<u32>(),
      None => continue,
    };

    match process_number {
      Ok(_number) => {}
      Err(_not_a_process_number) => continue,
    }

    let opened = match filesystem::read_directory(process.path().join("fd")).run(files) {
      Ok(opened) => opened,
      Err(_process_descriptors_unavailable) => continue,
    };

    let mut devices = Vec::new();

    'descriptors: for descriptor in opened.flatten() {
      let target = match filesystem::read_link(descriptor.path()).run(files) {
        Ok(path) => path,
        Err(_descriptor_target_unavailable) => continue 'descriptors,
      };

      devices.extend(target.starts_with("/dev/input").then_some(target));
    }

    match devices.len() {
      0 => continue,
      1.. => {}
    }

    let command = match filesystem::read_text(process.path().join("comm")).run(files) {
      Ok(command) => command,
      Err(_process_name_unavailable) => continue,
    };

    for path in devices {
      holders.insert((command.trim_end().to_owned(), path));
    }
  }

  Ok(holders)
}

fn claimed_gamepad() -> io::Result<()> {
  let Ok(mut bus) = front::composite_devices();
  let objects = LocalPrograms::run(read_program(&mut bus))?;
  inspect_controllers(&objects)
}

fn inspect_controllers(objects: &str) -> io::Result<()> {
  let mut composites = objects
    .lines()
    .map(str::trim)
    .reject(|object| {
      let Ok(kind) = composite_device(object);
      kind == CompositeDevices::Absent
    })
    .peekable();

  match CompositeDevices::from(composites.peek().is_some()) {
    CompositeDevices::Found => query_claims(composites).and_then(list_claims),
    CompositeDevices::Absent => list_claims(BTreeSet::new()),
  }
}

fn composite_device(object: &str) -> Result<CompositeDevices, Never> {
  let instance = object
    .rsplit('/')
    .next()
    .and_then(|name| name.strip_prefix("CompositeDevice"));

  Ok(match instance.map(str::parse::<u32>) {
    Some(Ok(_index)) => CompositeDevices::Found,
    Some(Err(_invalid_integer)) => CompositeDevices::Absent,
    None => CompositeDevices::Absent,
  })
}

fn query_claims<'a>(composites: impl Iterator<Item = &'a str>) -> io::Result<BTreeSet<String>> {
  let mut claimed = BTreeSet::new();
  let mut system = Bus::system().run(&mut LocalBus).map_err(io::Error::other)?;

  for object in composites {
    let Ok(query) = front::source_device_paths(object);
    let reply = Bus::call(&query)
      .run(&mut system)
      .map_err(io::Error::other)?;
    let paths = source_paths(&reply)?;
    let Ok(names) = source_names(paths);
    claimed.extend(names);
  }

  Ok(claimed)
}

fn source_names(paths: &[Value]) -> Result<Vec<String>, Never> {
  Ok(
    paths
      .iter()
      .flat_map(|path| match path {
        Value::Word(name) | Value::Path(name) => Some(name.clone()),
        Value::Byte(_)
        | Value::Truth(_)
        | Value::Signed16(_)
        | Value::Unsigned16(_)
        | Value::Signed32(_)
        | Value::Unsigned32(_)
        | Value::Signed64(_)
        | Value::Unsigned64(_)
        | Value::Fraction(_)
        | Value::Shape(_)
        | Value::List(_)
        | Value::Group(_)
        | Value::Variant { .. } => None,
      })
      .collect(),
  )
}

fn list_claims(claimed: BTreeSet<String>) -> io::Result<()> {
  let devices = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(front::DEVICES),
  )?;

  let Ok(nodes) = controller_nodes(&devices);

  for node in nodes {
    let status = match DeviceClaim::from(claimed.contains(format!("/dev/input/{node}").as_str()))
    {
      DeviceClaim::Claimed => "claimed",
      DeviceClaim::Unclaimed => "unclaimed",
    };
    println!("{node} {status}");
  }

  Ok(())
}

fn source_paths(reply: &Message) -> io::Result<&[Value]> {
  match (reply.kind, reply.values.as_slice()) {
    (Kind::Answer, [Value::Variant { value, .. }]) => match value.as_ref() {
      Value::List(paths) => Ok(paths),
      Value::Byte(_)
      | Value::Truth(_)
      | Value::Signed16(_)
      | Value::Unsigned16(_)
      | Value::Signed32(_)
      | Value::Unsigned32(_)
      | Value::Signed64(_)
      | Value::Unsigned64(_)
      | Value::Fraction(_)
      | Value::Word(_)
      | Value::Path(_)
      | Value::Shape(_)
      | Value::Group(_)
      | Value::Variant { .. } => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "InputPlumber returned no source device paths",
      )),
    },
    (Kind::ErrorReply, _) => Err(io::Error::other(format!(
      "InputPlumber SourceDevicePaths: {:?} {:?}",
      reply.fault, reply.values
    ))),
    (Kind::Answer | Kind::Signal | Kind::Call, _) => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "InputPlumber returned no source device paths",
    )),
  }
}

#[must_use = "iterators are lazy and must be consumed"]
fn controller_nodes(devices: &str) -> Result<impl Iterator<Item = &str>, Never> {
  Ok(
    devices
      .split("\n\n")
      .reject(|device| {
        !device.lines().any(|line| {
          line
            .strip_prefix("N: Name=\"Legion-Controller ")
            .and_then(|name| name.strip_suffix('"'))
            .reject(|name| name.is_empty())
            .is_some_and(|name| !name.contains([' ', '"']))
        })
      })
      .flat_map(|device| {
        device
          .lines()
          .flat_map(|line| line.strip_prefix("H: Handlers="))
          .flat_map(str::split_whitespace)
          .reject(|name| !name.starts_with("event"))
      }),
  )
}

fn missing_icons(root: &Path, theme: &str, icons: &[&str]) -> io::Result<()> {
  let canonical = LocalFiles::run(filesystem::canonicalize(&root))?;
  let initial_themes = ThemeWalk {
    pending: VecDeque::from([theme.to_owned(), "hicolor".to_owned()]),
    seen: BTreeSet::new(),
    directories: VecDeque::new(),
  };
  let directories = iterate(initial_themes, |mut themes| {
    Ok(match themes.pending.pop_front() {
      Some(next) => {
        let Ok(()) = themes.visit(&canonical, &next);
        Step::Again(themes)
      }
      None => Step::Halt(themes.directories),
    })
  })
  .map_err(io::Error::other)?;
  let initial_scan = IconWalk {
    directories,
    walked: BTreeSet::new(),
    found: BTreeSet::new(),
  };
  let found = iterate(initial_scan, |mut scan| {
    Ok(match scan.directories.pop_front() {
      Some(directory) => {
        let Ok(()) = scan.visit(&canonical, &directory);
        Step::Again(scan)
      }
      None => Step::Halt(scan.found),
    })
  })
  .map_err(io::Error::other)?;

  for icon in icons.iter().reject(|icon| found.contains(**icon)) {
    println!("{icon}");
  }

  Ok(())
}

struct ThemeWalk {
  pending: VecDeque<String>,
  seen: BTreeSet<String>,
  directories: VecDeque<PathBuf>,
}

impl ThemeWalk {
  fn visit(&mut self, root: &Path, theme: &str) -> Result<(), Never> {
    let name = match single_name(Path::new(theme)) {
      Ok(name) => name,
      Err(_invalid_theme_name) => return Ok(()),
    };

    match Visit::from(self.seen.insert(theme.to_owned())) {
      Visit::New => {}
      Visit::Seen => return Ok(()),
    }

    let at = match LocalFiles::run(filesystem::canonicalize(&root.join(name))) {
      Ok(resolved) => resolved,
      Err(_unavailable_theme) => return Ok(()),
    };

    match ThemePath::from(at.starts_with(root)) {
      ThemePath::BeneathRoot => self.directories.push_back(at.clone()),
      ThemePath::OutsideRoot => return Ok(()),
    }

    self.visit_inherited(at)
  }

  fn visit_inherited(&mut self, at: PathBuf) -> Result<(), Never> {
    let index = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(at.join("index.theme")),
    ) {
      Ok(index) => index,
      Err(_unavailable_index) => return Ok(()),
    };

    let Ok(inherited) = console_core_initialization_files::field(
      &index,
      console_core_initialization_files::Under("Icon Theme"),
      console_core_initialization_files::Key("Inherits"),
    );

    match inherited {
      Some(themes_list) => self.pending.extend(
        themes_list
          .split(',')
          .map(|parent| parent.trim().to_owned()),
      ),
      None => {}
    }

    Ok(())
  }
}

struct IconWalk {
  directories: VecDeque<PathBuf>,
  walked: BTreeSet<PathBuf>,
  found: BTreeSet<String>,
}

impl IconWalk {
  fn visit(&mut self, root: &Path, directory: &Path) -> Result<(), Never> {
    let real = match LocalFiles::run(filesystem::canonicalize(&directory)) {
      Ok(resolved) => resolved,
      Err(_directory_unavailable) => return Ok(()),
    };

    match ThemePath::from(real.starts_with(root)) {
      ThemePath::OutsideRoot => return Ok(()),
      ThemePath::BeneathRoot => {}
    }

    self.visit_real(real)
  }

  fn visit_real(&mut self, real: PathBuf) -> Result<(), Never> {
    match Visit::from(self.walked.insert(real.clone())) {
      Visit::New => {}
      Visit::Seen => return Ok(()),
    }

    let entries = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_directory(real),
    ) {
      Ok(entries) => entries,
      Err(_directory_unreadable) => return Ok(()),
    };

    for entry in entries.flatten() {
      let path = entry.path();
      let Ok(()) = self.inspect(path);
    }

    Ok(())
  }

  fn inspect(&mut self, path: PathBuf) -> Result<(), Never> {
    let directory = match LocalFiles::run(filesystem::metadata(&path)) {
      Ok(metadata) => IconEntry::from(metadata.is_dir()),
      Err(_metadata_unavailable) => IconEntry::File,
    };

    Self::inspect_continued(self, path, directory)
  }

  fn inspect_continued(&mut self, path: PathBuf, directory: IconEntry) -> Result<(), Never> {
    match directory {
      IconEntry::Directory => self.directories.push_back(path),
      IconEntry::File => match path.extension().and_then(|extension| extension.to_str()) {
        Some("svg" | "png") => {
          self.found.extend(
            path
              .file_stem()
              .and_then(|stem| stem.to_str())
              .map(str::to_owned),
          );
        }
        Some(_) | None => {}
      },
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
fn repeat_chord<ConnectorService: Connector>(
  count: u32,
  capabilities: &[&str],
  clock: &mut impl Clock,
) -> impl Effect<(), io::Error, ConnectorService> {
  move |connector: &mut ConnectorService| {
    match count {
      0 => return Ok(()),
      1.. => {}
    }

    let bus = Bus::system().run(connector).map_err(io::Error::other)?;
    let Ok(command) = front::chord_message(capabilities);

    chord_rounds(
      &mut (bus, clock),
      count,
      |(connected, _)| {
        let reply = Bus::call(&command)
          .run(connected)
          .map_err(io::Error::other)?;

        match reply.kind {
          Kind::Answer => Ok(()),
          Kind::ErrorReply => Err(io::Error::other(format!(
            "SendButtonChord: {:?} {:?}",
            reply.fault, reply.values
          ))),
          Kind::Call | Kind::Signal => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "SendButtonChord returned an unexpected D-Bus message",
          )),
        }
      },
      |(_, clock_2)| clock_2.pause(Duration::from_millis(120)),
    )
  }
}

fn chord_rounds<State>(
  state: &mut State,
  count: u32,
  send: impl Fn(&mut State) -> io::Result<()>,
  release: impl Fn(&mut State) -> Result<(), Never>,
) -> io::Result<()> {
  for _ in 0..count {
    send(state)?;
    let Ok(()) = release(state);
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Debug, PartialEq, Eq)]
  enum ChordStep {
    Send,
    Release,
  }

  #[test]
  fn each_chord_releases_before_the_next_one_starts() -> io::Result<()> {
    use ChordStep::{Release, Send};

    let mut seen = Vec::new();
    chord_rounds(
      &mut seen,
      2,
      |steps| {
        steps.push(Send);
        Ok(())
      },
      |steps| {
        steps.push(Release);
        Ok(())
      },
    )?;

    assert_eq!(seen, [Send, Release, Send, Release]);
    Ok(())
  }

  #[test]
  fn source_devices_come_from_the_properties_get_variant() -> io::Result<()> {
    let paths = vec![Value::Word("/dev/input/event9".to_owned())];
    let Ok(property) = Value::variant("as", Value::List(paths.clone()));
    let reply = Message {
      kind: Kind::Answer,
      values: vec![property],
      ..Message::default()
    };

    let decoded = source_paths(&reply)?;
    assert_eq!(decoded, paths);
    Ok(())
  }
}
