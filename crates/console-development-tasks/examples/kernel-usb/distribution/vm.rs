//! Installed sessions reload all disk state. Only disposable tests can
//! restore a launcher that has already mounted a disk. Disposable machines
//! use a stable CPU model and each launch gets its own firmware variable store.
//! The checkpoint key includes the guest acknowledgements expected by this runner.
use super::*;
use console_core_bounded_reads::{Line, LineEnding, ReadError};
use console_core_computer_concepts::Equality;
use console_core_external_programs::{LocalPrograms, Program};
use console_core_iteration::{Step, iterate};
use console_core_places::{LocalPlaces, Locations};
use console_operating_system::descriptor_wait::{self, LocalPolling, Wake};
use console_operating_system::program_lifetime::LocalSignals;
use console_operating_system_descriptors::{Conditions, WatchSource};
use console_program_lifetime::LocalChildren;
use console_waiting::{
  Schedule,
  clock::{Clock, LiveClock},
  until_some_handed_result,
};
use serde_json::value::RawValue;
use std::collections::BTreeMap;
use std::io::BufRead;

mod elf;
pub(super) mod firmware;

const CACHE: &str = "target/consoleos/vm";
const PANEL: &str = "VGA,id=internal,vgamem_mb=16,xres=1280,yres=800,xmax=1280,ymax=800";
const SERIAL: &str = "serial.log";
const DISK: &str = "test.img";
type Build = (Vec<u8>, Option<u8>);
type Steps = Vec<(String, String)>;

pub(super) fn accelerator(requested: &str) -> Result<&'static str> {
  match requested {
    "kvm" => Ok("kvm"),
    "tcg" => Ok("tcg"),
    "auto" => match transactions::open_read_write(Path::new("/dev/kvm")) {
      Ok(_device) => Ok("kvm"),
      Err(_unavailable) => Ok("tcg"),
    },
    _ => Err(Failure::from("expected auto, kvm or tcg")),
  }
}

enum Machine {
  Installed,
  Disposable,
}

pub(super) enum Serial {
  Terminal,
  Log,
  Silent,
}

pub(super) fn installed(disk: &Path, serial: Serial, accel: &str) -> Result<Command> {
  machine(Machine::Installed, disk, serial, accel)
}

fn machine(mode: Machine, disk: &Path, serial: Serial, accel: &str) -> Result<Command> {
  const DRIVE: &str = concat!(
    "virtio-blk-pci,drive=os,disable-modern=on,disable-legacy=off,",
    "queue-size=8,num-queues=1,request-merging=off,bootindex=1"
  );
  let disk_name = disk.to_str().ok_or("invalid disk path")?;
  let path = disk_name.replace(',', ",,");
  let Ok(mut qemu) = Program::QemuX86_64.command();
  let cpu = match (&mode, accel) {
    (Machine::Installed, "kvm") => "host",
    _ => "qemu64",
  };
  qemu.args(["-machine", "q35", "-cpu", cpu, "-m", "256M"]);
  let code = ovmf(FirmwareImage::Code)?;
  let variables = ovmf(FirmwareImage::Variables)?;
  qemu.args([
    "-drive",
    &format!("if=pflash,format=raw,readonly=on,file={}", code.display()),
    "-drive",
    &format!(
      "if=pflash,format=raw,snapshot=on,file={}",
      variables.display()
    ),
  ]);
  qemu.args([
    "-drive",
    &format!("if=none,id=os,format=raw,file={path}"),
    "-device",
    DRIVE,
    "-device",
    "qemu-xhci,id=xhci",
    "-device",
    "qemu-xhci,id=touch,addr=09.0",
    "-device",
    "usb-tablet,bus=touch.0",
    "-device",
    "usb-kbd,bus=xhci.0",
    "-nic",
    "none",
    "-serial",
    match serial {
      Serial::Terminal => "stdio",
      Serial::Log => "file:serial.log",
      Serial::Silent => "null",
    },
    "-no-reboot",
    "-device",
    "isa-debug-exit,iobase=0xf4,iosize=0x04",
    "-accel",
    accel,
    "-vga",
    "none",
    "-device",
    PANEL,
  ]);
  Ok(qemu)
}

fn headless(command: &mut Command) -> std::result::Result<(), Never> {
  command
    .args(["-display", "none", "-qmp", "stdio"])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped());
  Ok(())
}

fn emulator() -> Result<PathBuf> {
  let Ok(name) = Program::QemuX86_64.name();
  let path = LocalPrograms::run(console_core_external_programs::provide(name))?;
  Ok(path)
}

#[derive(Clone, Copy)]
enum DisplayChoice {
  Automatic,
  RequireQemu,
}

fn cached_modes(path: &Path, stamp: &Value) -> Result<Option<String>> {
  let bytes = match LocalFiles::run(filesystem::read(path)) {
    Ok(bytes) => bytes,
    Err(_unreadable_cache) => return Ok(None),
  };
  let (saved, modes) = match serde_json::from_slice::<(Value, String)>(&bytes) {
    Ok(record) => record,
    Err(_stale_format) => return Ok(None),
  };
  Ok((&saved == stamp).then_some(modes))
}

fn display_modes(choice: DisplayChoice) -> Result<String> {
  let binary = emulator()?;
  let info = LocalFiles::run(filesystem::metadata(&binary))?;
  let Ok(modules) = LocalPlaces.variable_text("QEMU_MODULE_DIR");
  let stamp = json!([
    info.dev(),
    info.ino(),
    info.ctime(),
    info.ctime_nsec(),
    modules
  ]);
  let path = Path::new(OUT).join("display.json");
  let cached = match choice {
    DisplayChoice::Automatic => cached_modes(&path, &stamp)?,
    DisplayChoice::RequireQemu => None,
  };

  match cached {
    Some(modes) => return Ok(modes),
    None => {}
  }

  probe_modes(binary, &path, stamp)
}

fn probe_modes(binary: PathBuf, path: &Path, stamp: Value) -> Result<String> {
  let Ok(mut command) = console_core_external_programs::command_for(binary);
  command.args(["-display", "help"]);
  let output =
    console_core_processes::Effect::run(capture_command(COMMAND_BUDGET), &mut command)?;

  output
    .status
    .success()
    .then_some(())
    .ok_or("QEMU display probe failed")?;
  let modes = String::from_utf8([output.stdout, output.stderr].concat())?;
  let record = serde_json::to_vec(&(stamp, &modes))?;
  LocalFiles::run(console_core_atomic_writes::whole_with_folders(
    path, &record,
  ))?;
  Ok(modes)
}

fn configured_accelerator() -> Result<&'static str> {
  let Ok(setting) = LocalPlaces.variable_text("CONSOLEOS_ACCEL");

  match setting.as_deref() {
    Some(requested) => accelerator(requested),
    None => accelerator("auto"),
  }
}

fn native_display() -> Result<Option<&'static str>> {
  let Ok(display) = LocalPlaces.variable_text("CONSOLEOS_DISPLAY");
  let required = match display.as_deref() {
    Some("wayland") => return Ok(None),
    Some("qemu") => DisplayChoice::RequireQemu,
    Some("auto") | None => DisplayChoice::Automatic,
    Some(_) => return Err(Failure::from("invalid CONSOLEOS_DISPLAY")),
  };
  select_backend(required)
}

fn select_backend(required: DisplayChoice) -> Result<Option<&'static str>> {
  let modes = display_modes(required)?;
  let backend = ["gtk", "sdl", "cocoa"]
    .into_iter()
    .find(|mode| modes.lines().any(|line| line == *mode));

  match (backend, required) {
    (None, DisplayChoice::RequireQemu) => Err(Failure::from("QEMU has no local window backend")),
    (None, DisplayChoice::Automatic) | (Some(_), _) => Ok(backend),
  }
}

#[derive(Clone, Copy)]
enum Backend {
  Native(&'static str),
  Wayland,
}

fn backend() -> Result<Backend> {
  let selected = native_display()?;

  match selected {
    Some(name) => Ok(Backend::Native(name)),
    None => {
      let Ok(display) = LocalPlaces::run(console_core_places::wayland_display());
      display
        .map(|_socket| Backend::Wayland)
        .ok_or_else(|| Failure::from("need a Wayland display or graphical QEMU"))
    }
  }
}

fn native_session(guest: &mut BoundToParent) -> Result<()> {
  let exited = LocalSignals::run(guest.exit_descriptor())?;
  let mut watched = [WatchSource::from((&exited, Conditions::READABLE))];
  let ready = iterate(&mut watched, |sources| {
    let wait = descriptor_wait::wait(sources, None);
    let wake = console_operating_system::Effect::run(wait, &mut LocalPolling);

    Ok(match wake {
      Ok(Wake::Interrupted | Wake::TimedOut) => Step::Again(sources),
      Ok(Wake::Ready) => Step::Halt(Ok(())),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?;
  ready?;
  let observed = LocalChildren::run(guest.try_wait())?;
  let exit = observed.ok_or("QEMU exit descriptor signalled before exit")?;

  match exit.code() {
    Some(0 | 65) => Ok(()),
    Some(_) | None => Err(Failure::from(format!("QEMU exited with {exit}"))),
  }
}

fn window(
  mut command: Command,
  work: &Path,
  display: Backend,
  viewer: window::Viewer,
) -> Result<()> {
  match display {
    Backend::Native(name) => {
      command.args(["-display", name]);
      resolver::with_guest(command, native_session)
    }
    Backend::Wayland => {
      let Ok(()) = headless(&mut command);
      window::show(command, work, viewer)
    }
  }
}

pub(super) fn interactive(path: &Path, access: disk::Access, data: &[u8]) -> Result<()> {
  match access {
    disk::Access::Accounts => println!("Enter one key. F9 locks, F12 signs out."),
    disk::Access::Anonymous => {
      println!("C opens Calculator, F1 Editor, F2 Reader, Esc returns or exits.")
    }
  }

  let accel = configured_accelerator()?;
  let display = backend()?;
  let Ok(cold) = LocalPlaces.variable("CONSOLEOS_COLD");
  scratch(|work| {
    let source = LocalFiles::run(filesystem::canonicalize(path))?;
    let mut command = installed(&source, Serial::Silent, accel)?;
    command.current_dir(work);

    match cold {
      Some(_force_cold) => {}
      None => {
        let adapter = match display {
          Backend::Native(_) => firmware::Adapter::None,
          Backend::Wayland => firmware::Adapter::Ethernet,
        };

        match firmware::prepare(work, data, accel, adapter) {
          Ok(()) => {
            command.args(["-incoming", "file:firmware.vm"]);
          }
          Err(error) => eprintln!("Using cold boot ({error})"),
        }
      }
    }

    window(command, work, display, window::Viewer::Installed)
  })
}

fn guest(accel: &str, work: &Path) -> Result<Command> {
  let mut cmd = machine(Machine::Disposable, Path::new(DISK), Serial::Log, accel)?;
  cmd.current_dir(work);
  Ok(cmd)
}

pub(super) fn seed(data: &mut [u8], probe: &[u8]) -> Result<u8> {
  let version = match probe {
    [0xb8, value @ (1 | 2), 0, 0, 0, 0xcd, 0x80, 0xeb, 0xf7] => *value,
    _ => return Err(Failure::from("unapproved Probe")),
  };
  const OFFSET: u32 = 25 * 512;
  let record = disk::record(1, probe)?;
  disk::put(data, OFFSET, &record)?;
  Ok(version)
}

fn provision(work: &Path, cache: &Path, config: Option<&str>) -> Result<Build> {
  let link = work.join("packages");
  let Ok(mut build) = Program::Timeout.command();
  build
    .args([
      "600",
      "nix",
      "build",
      "--impure",
      "--file",
      "nix/consoleos-vm.nix",
      "--out-link",
    ])
    .arg(&link);

  match config {
    Some(path) => {
      let module = LocalFiles::run(filesystem::canonicalize(Path::new(path)))?;
      build.args(["--argstr", "configuration"]).arg(module);
    }
    None => {}
  }

  checked(&mut build)?;
  let system = LocalFiles::run(filesystem::canonicalize(&link))?;
  println!("ConsoleOS {}", system.display());
  let calculator = LocalFiles::run(filesystem::canonicalize(&system.join("calculator")))?;
  let _lock = lock(&cache.join("kernel.lock"))?;
  let application_directory = calculator.parent().ok_or("missing Calculator")?;
  let kernel = image::compile(
    application_directory,
    "consoleos-test",
    &cache.join("cargo"),
  )?;
  let program_bytes = LocalFiles::run(filesystem::read(calculator))?;
  let mut data = image::disk_image(&kernel, &program_bytes)?;
  let program = system.join("test.elf");
  let existing = entry(&program)?;

  match existing {
    Entry::Present(_) => elf::install(&mut data, &program)?,
    Entry::Missing => {}
  }

  let probe = system.join("probe");
  let installed = entry(&probe)?;
  let version = match installed {
    Entry::Present(_) => {
      let bytes = LocalFiles::run(filesystem::read(probe))?;
      let version = seed(&mut data, &bytes)?;
      Some(version)
    }
    Entry::Missing => None,
  };
  Ok((data, version))
}

fn identity(cmd: &Command) -> Result<Value> {
  let binary = emulator()?;
  let args = std::iter::once(cmd.get_program())
    .chain(cmd.get_args())
    .map(|word| word.to_str().ok_or("invalid QEMU argument"))
    .collect::<std::result::Result<Vec<_>, _>>()?;
  let firmware_code = ovmf(FirmwareImage::Code)?;
  let variables = ovmf(FirmwareImage::Variables)?;
  let code = checksum(firmware_code)?;
  let storage = checksum(variables)?;
  let emulator_id = checksum(&binary)?;
  let Ok(protocol) = smoke(Some(1));
  Ok(
    json!({"command":args,"emulator":emulator_id,"protocol":protocol, "testSlot":1,
      "firmware":[code,storage]}),
  )
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Receipt {
  Matched,
  Unrelated,
  Incomplete,
}

struct Expected<'a>(&'a str);

impl Expected<'_> {
  fn classify(&self, line: &str) -> Result<Receipt> {
    let text = match line.strip_suffix('\r') {
      Some(crlf) => crlf,
      None => line,
    };

    match text.strip_prefix("console-kernel: ") {
      Some(message) => self.compare(message),
      None => Ok(Receipt::Unrelated),
    }
  }

  fn compare(&self, message: &str) -> Result<Receipt> {
    match (
      Equality::from(message == self.0),
      self.0,
      message.starts_with("Native test "),
    ) {
      (Equality::Equal, _, _) => Ok(Receipt::Matched),
      (Equality::Unequal, "Native test exit 0", true) => Err(Failure::from(format!(
        "console-kernel: {}",
        message.trim_end()
      ))),
      (Equality::Unequal, _, _) => Ok(Receipt::Unrelated),
    }
  }
}

fn incomplete(error: io::Error) -> Result<Receipt> {
  match Equality::from(error.kind() == io::ErrorKind::UnexpectedEof) {
    Equality::Equal => Ok(Receipt::Incomplete),
    Equality::Unequal => Err(Failure::from(error)),
  }
}

fn next_receipt(log: &mut impl BufRead, expected: Expected<'_>) -> Result<Receipt> {
  let Ok(mut line) = Line::new(65_536, LineEnding::Required);

  match console_core_bounded_reads::Effect::run(line.read(), log) {
    Ok(Some(bytes)) => {
      let text = std::str::from_utf8(bytes)?;
      expected.classify(text)
    }
    Ok(None) => Ok(Receipt::Incomplete),
    Err(ReadError::Io(error)) => incomplete(error),
    Err(error) => Err(Failure::from(error)),
  }
}

pub(super) fn receipt(log: &mut (impl BufRead + Seek), message: &str) -> Result<Receipt> {
  let position = log.stream_position()?;
  let observed = next_receipt(log, Expected(message))?;

  match observed {
    Receipt::Incomplete => {
      log.seek(io::SeekFrom::Start(position))?;
    }
    Receipt::Matched | Receipt::Unrelated => {}
  }

  Ok(observed)
}

fn scan(log: &mut io::BufReader<File>, message: &str, deadline: Instant) -> Result<Receipt> {
  iterate(log, |input| {
    let observed = before_deadline(input, message, deadline);

    Ok(match observed {
      Ok(Receipt::Unrelated) => Step::Again(input),
      Ok(done @ (Receipt::Incomplete | Receipt::Matched)) => Step::Halt(Ok(done)),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?
}

fn before_deadline(
  log: &mut io::BufReader<File>,
  message: &str,
  deadline: Instant,
) -> Result<Receipt> {
  let Ok(now) = SystemMonotonicClock::observe();

  match now.cmp(&deadline) {
    std::cmp::Ordering::Less => receipt(log, message),
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Ok(Receipt::Incomplete),
  }
}

fn waiting_for(child: &mut BoundToParent, message: &str) -> Result<Option<()>> {
  let exited = LocalChildren::run(child.try_wait())?;

  match exited {
    Some(status) => Err(Failure::from(format!(
      "guest exited {status} before {message}"
    ))),
    None => Ok(None),
  }
}

fn expect(
  log: &mut io::BufReader<File>,
  guest: &mut BoundToParent,
  message: &str,
  deadline: Instant,
) -> Result<()> {
  let Ok(now) = SystemMonotonicClock::observe();
  let Ok(schedule) = Schedule::asking_every(
    deadline.saturating_duration_since(now),
    Duration::from_millis(5),
  );
  let Ok(mut clock) = LiveClock::started();
  let mut sources = (log, guest);
  let found = console_waiting::Effect::run(
    until_some_handed_result(schedule, &mut sources, |(input, child)| {
      let observed = scan(input, message, deadline)?;

      match observed {
        Receipt::Matched => Ok(Some(())),
        Receipt::Incomplete | Receipt::Unrelated => waiting_for(child, message),
      }
    }),
    &mut clock,
  )?;
  found.ok_or_else(|| Failure::from(format!("missing guest response {message:?}")))
}

fn ready(
  log: &mut io::BufReader<File>,
  guest: &mut BoundToParent,
  deadline: Instant,
) -> Result<()> {
  for message in [
    "ConsoleOS opened the installed generation (Fresh)",
    "Console launcher",
    "Console keyboard ready",
  ] {
    expect(log, guest, message, deadline)?;
  }

  Ok(())
}

pub(super) fn reset(work: &Path, data: &[u8]) -> Result<()> {
  disk::stage(&work.join(DISK), data)?;
  LocalFiles::run(publish(&work.join(SERIAL), &[]))?;
  Ok(())
}

fn capture(work: &Path, cmd: Command, data: &[u8], target: &Path) -> Result<()> {
  save_machine(work, cmd, data, target, ready)
}

#[cfg(test)]
mod monitor_tests {
  use super::{
    Progress::{Migrating, Restoring},
    Result,
  };

  #[test]
  fn migration_and_restore_wait_for_their_own_completion_signals() -> Result<()> {
    assert_eq!(Migrating.received(r#"{"status":"active"}"#)?, None);
    assert_eq!(Migrating.received(r#"{"status":"completed"}"#)?, Some(()));
    assert!(Migrating.received(r#"{"status":"cancelled"}"#).is_err());
    assert!(Migrating.received(r#"{"status":"failed"}"#).is_err());
    assert!(Migrating.received("{}").is_err());
    assert_eq!(Restoring.received(r#"{"running":false}"#)?, None);
    assert_eq!(Restoring.received(r#"{"running":true}"#)?, Some(()));
    assert!(Restoring.received(r#"{"running":"yes"}"#).is_err());
    Ok(())
  }
}

enum Progress {
  Migrating,
  Restoring,
}

impl Progress {
  fn probe(&self, monitor: &mut Monitor) -> Result<Option<()>> {
    let query = match self {
      Self::Migrating => "query-migrate",
      Self::Restoring => "query-status",
    };
    let reply = monitor.query(query, json!({}))?;
    self.received(reply.get())
  }

  fn received(&self, reply: &str) -> Result<Option<()>> {
    let fields: BTreeMap<String, Box<RawValue>> = serde_json::from_str(reply)?;

    match self {
      Self::Migrating => migration_progress(&fields, reply),
      Self::Restoring => {
        let running = fields.get("running").ok_or("missing running status")?;
        let active: bool = serde_json::from_str(running.get())?;
        Ok(active.then_some(()))
      }
    }
  }

  fn wait(&self, monitor: &mut Monitor, deadline: Instant) -> Result<()> {
    let (interval, timeout) = match self {
      Self::Migrating => (10, "checkpoint timed out"),
      Self::Restoring => (5, "timed out restoring the ConsoleOS launcher"),
    };
    let Ok(now) = SystemMonotonicClock::observe();
    let remaining = deadline.checked_duration_since(now).ok_or(timeout)?;
    let Ok(schedule) = Schedule::asking_every(remaining, Duration::from_millis(interval));
    let Ok(mut clock) = LiveClock::started();
    let found = console_waiting::Effect::run(
      until_some_handed_result(schedule, monitor, |active| self.probe(active)),
      &mut clock,
    )?;
    found.ok_or_else(|| Failure::from(timeout))
  }
}

fn migration_progress(
  fields: &BTreeMap<String, Box<RawValue>>,
  reply: &str,
) -> Result<Option<()>> {
  let field = fields.get("status").ok_or("missing migration status")?;
  let status: String = serde_json::from_str(field.get())?;

  match status.as_str() {
    "completed" => Ok(Some(())),
    "failed" | "cancelled" => Err(Failure::from(format!("migration failed {reply}"))),
    _ => Ok(None),
  }
}

struct Session<'a> {
  guest: &'a mut BoundToParent,
  monitor: Monitor,
  log: io::BufReader<File>,
  start: Instant,
  deadline: Instant,
}

impl<'a> Session<'a> {
  fn connect(guest: &'a mut BoundToParent, work: &Path, start: Instant) -> Result<Self> {
    let deadline = start
      .checked_add(Duration::from_secs(90))
      .ok_or("session deadline overflow")?;
    let monitor = Monitor::connect_until(guest, Some(deadline))?;
    let serial = LocalFiles::run(filesystem::open_read_only(work.join(SERIAL)))?;
    Ok(Self {
      guest,
      monitor,
      log: io::BufReader::new(serial),
      start,
      deadline,
    })
  }

  fn shutdown(&mut self, maximum: Duration) -> Result<std::process::ExitStatus> {
    let Ok(now) = SystemMonotonicClock::observe();
    let remaining = self.deadline.saturating_duration_since(now);
    super::super::wait_for_shutdown(self.guest, remaining.min(maximum))
  }

  fn save(&mut self, target: &Path) -> Result<()> {
    let absolute = std::path::absolute(target)?;
    let uri = format!("file:{}", absolute.display());
    self.monitor.execute("migrate", json!({"uri":uri}))?;
    Progress::Migrating.wait(&mut self.monitor, self.deadline)?;
    self.monitor.execute("quit", json!({}))?;
    let status = self.shutdown(Duration::from_secs(5))?;
    status
      .success()
      .then_some(())
      .ok_or_else(|| Failure::from("checkpoint guest failed"))
  }
}

fn verify_checkpoint(work: &Path, data: &[u8], start: Instant) -> Result<()> {
  let observed = LocalFiles::run(filesystem::read(work.join(DISK)))?;

  match Equality::from(observed == data) {
    Equality::Unequal => {
      let offset = observed
        .iter()
        .zip(data)
        .position(|(a, b)| a != b)
        .map(|position| {
          let Ok(bytes) = console_core_number_conversion::fixed_index(position);
          bytes
        });
      return Err(Failure::from(format!(
        "guest wrote to disk before checkpoint at {offset:?}"
      )));
    }
    Equality::Equal => {}
  }

  let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);
  println!("Captured clean machine in {:.3}s", elapsed.as_secs_f64());
  Ok(())
}

fn save_machine(
  work: &Path,
  mut cmd: Command,
  data: &[u8],
  target: &Path,
  wait: fn(&mut io::BufReader<File>, &mut BoundToParent, Instant) -> Result<()>,
) -> Result<()> {
  reset(work, data)?;
  let Ok(()) = headless(&mut cmd);
  let Ok(start) = SystemMonotonicClock::observe();
  resolver::with_guest(cmd, |guest| {
    let mut session = Session::connect(guest, work, start)?;
    wait(&mut session.log, session.guest, session.deadline)?;
    session.save(target)
  })?;
  verify_checkpoint(work, data, start)
}

struct SavedMachine {
  key: Value,
  sha256: String,
  probe: Option<u8>,
}

impl SavedMachine {
  fn read(path: &Path, mode: Machine) -> Result<Self> {
    let bytes = LocalFiles::run(filesystem::read(path))?;
    let mut fields: BTreeMap<String, Value> = serde_json::from_slice(&bytes)?;
    let key = fields.remove("key").ok_or("missing machine key")?;
    let digest = fields.remove("sha256").ok_or("missing machine checksum")?;
    let sha256 = serde_json::from_value(digest)?;
    let probe = match mode {
      Machine::Installed => None,
      Machine::Disposable => {
        let version = fields.remove("probe").ok_or("missing checkpoint probe")?;
        serde_json::from_value(version)?
      }
    };
    Ok(Self { key, sha256, probe })
  }

  fn matches(&self, key: &Value, state: &Path) -> Result<Equality> {
    match Equality::from(&self.key == key) {
      Equality::Unequal => Ok(Equality::Unequal),
      Equality::Equal => verify_file(state, &self.sha256),
    }
  }
}

fn verify_file(path: &Path, expected: &str) -> Result<Equality> {
  let file = entry(path)?;

  match file {
    Entry::Missing => Ok(Equality::Unequal),
    Entry::Present(info) => {
      info
        .is_file()
        .then_some(())
        .ok_or("expected a regular checkpoint file")?;
      let actual = checksum(path)?;
      Ok(Equality::from(actual == expected))
    }
  }
}

fn image_key(mut key: Value, id: &str) -> Result<Value> {
  let object = key.as_object_mut().ok_or("expected machine identity")?;
  object.insert(String::from("image"), json!(id));
  Ok(key)
}

fn restore(cache: &Path, key: Value, saved: SavedMachine) -> Result<Build> {
  let data = LocalFiles::run(filesystem::read(cache.join("ready.img")))?;
  let Ok(id) = digest(&data);
  let expected = image_key(key, &id)?;
  let valid = saved.matches(&expected, &cache.join("ready.vm"))?;

  match valid {
    Equality::Equal => Ok((data, saved.probe)),
    Equality::Unequal => Err(Failure::from(
      "incompatible checkpoint. Run without --reuse",
    )),
  }
}

fn reusable(cache: &Path, key: &Value, version: Option<u8>, id: &str) -> Result<Equality> {
  let saved = match SavedMachine::read(&cache.join("ready.json"), Machine::Disposable) {
    Ok(machine) => machine,
    Err(_missing_or_stale) => return Ok(Equality::Unequal),
  };

  match Equality::from(saved.probe == version) {
    Equality::Unequal => return Ok(Equality::Unequal),
    Equality::Equal => {}
  }

  let valid = saved.matches(key, &cache.join("ready.vm"))?;

  match valid {
    Equality::Unequal => Ok(Equality::Unequal),
    Equality::Equal => verify_file(&cache.join("ready.img"), id),
  }
}

pub(super) fn checkpoint(
  cache: &Path,
  work: &Path,
  key: Value,
  build: Option<Build>,
  save: impl FnOnce(&[u8], &Path) -> Result<()>,
) -> Result<Build> {
  let _lock = lock(&cache.join("cache.lock"))?;
  let manifest = cache.join("ready.json");
  let state = cache.join("ready.vm");
  let ready = match build {
    None => {
      let saved = SavedMachine::read(&manifest, Machine::Disposable)
        .map_err(|_missing| "no prepared VM. Run without --reuse")?;
      restore(cache, key, saved)?
    }
    Some((data, version)) => {
      let Ok(id) = digest(&data);
      let expected = image_key(key, &id)?;
      let valid = reusable(cache, &expected, version, &id)?;

      match valid {
        Equality::Equal => {}
        Equality::Unequal => temporary(cache, |stage| {
          let target = stage.join("ready.vm");
          save(&data, &target)?;
          let hash = checksum(&target)?;
          let info = json!({"key":expected,"probe":version,"sha256":hash});
          let staged = stage.join("ready.img");
          disk::stage(&staged, &data)?;
          let encoded = serde_json::to_vec(&info)?;
          LocalFiles::run(whole(&stage.join("ready.json"), &encoded))?;
          LocalFiles::run(filesystem::rename(staged, cache.join("ready.img")))?;
          LocalFiles::run(filesystem::rename(target, &state))?;
          LocalFiles::run(filesystem::rename(stage.join("ready.json"), &manifest))?;
          Ok(())
        })?,
      }

      (data, version)
    }
  };
  LocalFiles::run(filesystem::copy(state, work.join("ready.vm")))?;
  Ok(ready)
}

enum Boot {
  Cold,
  Launcher,
  Firmware {
    start: Instant,
    access: disk::Access,
  },
}

impl Session<'_> {
  fn prepare(&mut self, boot: &Boot) -> Result<()> {
    let prepared = match boot {
      Boot::Launcher => return Progress::Restoring.wait(&mut self.monitor, self.deadline),
      Boot::Cold => self.cold_boot(),
      Boot::Firmware {
        access: disk::Access::Accounts,
        ..
      } => self.sign_in(),
      Boot::Firmware {
        access: disk::Access::Anonymous,
        ..
      } => ready(&mut self.log, self.guest, self.deadline),
    };
    prepared?;

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(self.start);
    println!("Keyboard ready in {:.3}s", elapsed.as_secs_f64());
    Ok(())
  }

  fn cold_boot(&mut self) -> Result<()> {
    expect(&mut self.log, self.guest, "booted", self.deadline)?;
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(self.start);
    println!("Kernel entry in {:.3}s", elapsed.as_secs_f64());
    ready(&mut self.log, self.guest, self.deadline)
  }

  fn sign_in(&mut self) -> Result<()> {
    expect(
      &mut self.log,
      self.guest,
      "Sign in with your key and press Enter. Esc exits.",
      self.deadline,
    )?;
    expect(
      &mut self.log,
      self.guest,
      "Console keyboard ready",
      self.deadline,
    )
  }

  fn step(&mut self, (chord, expected): &(String, String)) -> Result<LiveClock> {
    self.log.seek(io::SeekFrom::End(0))?;
    let Ok(clock) = LiveClock::started();
    self
      .monitor
      .send_keys(&chord.split('+').collect::<Vec<_>>())?;
    let Ok(sent) = SystemMonotonicClock::observe();
    let deadline = sent
      .checked_add(Duration::from_secs(10))
      .ok_or("key deadline overflow")?;
    expect(
      &mut self.log,
      self.guest,
      expected,
      self.deadline.min(deadline),
    )?;
    Ok(clock)
  }

  fn play(&mut self, steps: &Steps, boot: &Boot) -> Result<()> {
    for (index, step) in steps.iter().enumerate() {
      let mut clock = self.step(step)?;

      match index {
        0 => {
          let Ok(()) = self.report_first(boot);
        }
        _ => {}
      }

      let Ok(elapsed) = clock.elapsed();
      let Ok(()) = clock.pause(Duration::from_millis(50).saturating_sub(elapsed));
    }

    self.finish(steps)
  }

  fn finish(&mut self, steps: &Steps) -> Result<()> {
    self.monitor.send_keys(&["esc"])?;
    let status = self.shutdown(Duration::from_secs(10))?;
    (status.code() == Some(65))
      .then_some(())
      .ok_or("unexpected guest exit")?;
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(self.start);
    println!(
      "Passed {} steps in {:.3}s",
      steps.len(),
      elapsed.as_secs_f64()
    );
    Ok(())
  }

  fn report_first(&self, boot: &Boot) -> std::result::Result<(), console_core_never::Never> {
    let label = match boot {
      Boot::Cold => "Cold",
      Boot::Launcher => "Restored",
      Boot::Firmware { .. } => "Prepared session",
    };
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(self.start);
    println!("{label} first response {:.3}s", elapsed.as_secs_f64());
    Ok(())
  }
}

fn exercise(work: &Path, mut cmd: Command, boot: Boot, steps: &Steps) -> Result<()> {
  let Ok(()) = headless(&mut cmd);
  let start = match boot {
    Boot::Firmware { start, .. } => start,
    Boot::Cold | Boot::Launcher => {
      let Ok(start) = SystemMonotonicClock::observe();
      start
    }
  };
  resolver::with_guest(cmd, |guest| {
    let mut session = Session::connect(guest, work, start)?;
    session.prepare(&boot)?;
    session.play(steps, &boot)
  })
}

pub(super) fn script(bytes: &[u8]) -> Result<Steps> {
  let steps: Steps = serde_json::from_slice(bytes)?;

  let invalid = "expected [key chord, exact guest line] pairs";
  (!steps.is_empty()).then_some(()).ok_or(invalid)?;

  for (key, line) in &steps {
    key
      .split('+')
      .all(|part| !part.is_empty())
      .then_some(())
      .ok_or(invalid)?;
    [key, line]
      .iter()
      .all(|text| {
        matches!(
          (text.is_empty(), text.contains(['\r', '\n'])),
          (false, false)
        )
      })
      .then_some(())
      .ok_or(invalid)?;
  }

  Ok(steps)
}

fn smoke(version: Option<u8>) -> std::result::Result<Steps, Never> {
  let mut steps = match version {
    Some(v) => vec![
      (String::from("p"), format!("Probe running v{v}")),
      (String::from("x"), String::from("Probe closed")),
    ],
    None => vec![(String::from("p"), String::from("Probe not installed"))],
  };
  steps.extend(
    [
      ("c", "Number format: decimal"),
      ("1", "Calculator input updated"),
      ("2", "Calculator input updated"),
      ("shift+equal", "Calculator input updated"),
      ("3", "Calculator input updated"),
      ("4", "Calculator input updated"),
      ("ret", "Calculator result displayed"),
      ("esc", "Console launcher"),
    ]
    .map(|(key, line)| (key.to_owned(), line.to_owned())),
  );
  Ok(steps)
}

#[derive(Clone, Copy)]
pub(super) enum Output {
  Window,
  Test,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Startup {
  Cold,
  Reuse,
  Prepare,
}

struct Launch<'a> {
  output: Output,
  startup: Startup,
  program: Option<&'a str>,
  config: Option<&'a str>,
  steps: Option<Steps>,
  mode: &'a str,
  repeat: u32,
}

enum Argument {
  Flag,
  Accelerator,
  Repeat,
  Module,
  Program,
  Script,
}

impl<'a> Launch<'a> {
  fn parse(output: Output, flags: &'a [String]) -> Result<Option<Self>> {
    let mut launch = Self {
      output,
      startup: Startup::Prepare,
      program: None,
      config: None,
      steps: None,
      mode: "auto",
      repeat: 1,
    };
    let mut pending = Argument::Flag;
    let (mut cold, mut reuse) = (false, false);

    for word in flags {
      let text = word.as_str();
      pending = match pending {
        Argument::Flag => match text {
          "--window" => {
            launch.output = Output::Window;
            Argument::Flag
          }
          "--reuse" => {
            reuse = true;
            Argument::Flag
          }
          "--cold" => {
            cold = true;
            Argument::Flag
          }
          "--accel" => Argument::Accelerator,
          "--repeat" => Argument::Repeat,
          "--config" => Argument::Module,
          "--elf" => Argument::Program,
          "--script" => Argument::Script,
          "-h" | "--help" => return Ok(None),
          _ => return Err(Failure::from(format!("unknown option {text}"))),
        },
        field @ (Argument::Accelerator
        | Argument::Repeat
        | Argument::Module
        | Argument::Program
        | Argument::Script) => {
          launch.assign(field, text)?;
          Argument::Flag
        }
      };
    }

    match pending {
      Argument::Flag => {}
      Argument::Accelerator => return Err(Failure::from("missing accelerator")),
      Argument::Repeat => return Err(Failure::from("missing repeat count")),
      Argument::Module => return Err(Failure::from("missing module")),
      Argument::Program => return Err(Failure::from("missing native test ELF")),
      Argument::Script => return Err(Failure::from("missing script")),
    }

    launch.startup = match (cold, reuse, launch.config) {
      (false, false, _) => Startup::Prepare,
      (true, false, _) => Startup::Cold,
      (false, true, None) => Startup::Reuse,
      (_, true, _) => return Err(Failure::from("incompatible test options")),
    };

    match (launch.output, launch.repeat, &launch.steps) {
      (Output::Window, 1, None) | (Output::Test, 1.., _) => Ok(Some(launch)),
      _ => Err(Failure::from("incompatible test options")),
    }
  }

  fn assign(&mut self, field: Argument, text: &'a str) -> Result<()> {
    match field {
      Argument::Flag => return Err(Failure::from("unexpected flag value")),
      Argument::Accelerator => self.mode = text,
      Argument::Repeat => {
        let count = text.parse()?;
        self.repeat = count;
      }
      Argument::Module => self.config = Some(text),
      Argument::Program => self.program = Some(text),
      Argument::Script => {
        let bytes = LocalFiles::run(filesystem::read(text))?;
        let instructions = script(&bytes)?;
        self.steps = Some(instructions);
      }
    }

    Ok(())
  }

  fn build(&self, cache: &Path, work: &Path, accel: &str) -> Result<Build> {
    let build = match self.startup {
      Startup::Cold => return provision(work, cache, self.config),
      Startup::Reuse => None,
      Startup::Prepare => {
        let built = provision(work, cache, self.config)?;
        Some(built)
      }
    };
    let command = guest(accel, work)?;
    let key = identity(&command)?;
    checkpoint(cache, work, key, build, |data, target| {
      capture(work, command, data, target)
    })
  }

  fn run(self, cache: &Path, work: &Path, accel: &str) -> Result<()> {
    let (mut data, version) = self.build(cache, work, accel)?;

    match self.program {
      Some(path) => elf::install(&mut data, Path::new(path))?,
      None => {}
    }

    let mut instructions = match self.steps {
      Some(steps) => steps,
      None => {
        let Ok(defaults) = smoke(version);
        defaults
      }
    };
    let Ok(signature) = elf::signature(&data);

    match signature {
      Equality::Equal => {
        instructions.insert(0, (String::from("1"), String::from("Native test exit 0")))
      }
      Equality::Unequal => {}
    }

    for _ in 0..self.repeat {
      reset(work, &data)?;
      let mut command = guest(accel, work)?;
      let boot = match self.startup {
        Startup::Cold => Boot::Cold,
        Startup::Prepare | Startup::Reuse => {
          command.args(["-incoming", "file:ready.vm"]);
          Boot::Launcher
        }
      };

      match self.output {
        Output::Window => {
          let display = backend()?;
          let viewer = match self.startup {
            Startup::Reuse => window::Viewer::Reuse,
            Startup::Cold | Startup::Prepare => window::Viewer::Build,
          };
          window(command, work, display, viewer)?;
        }
        Output::Test => exercise(work, command, boot, &instructions)?,
      }
    }

    Ok(())
  }
}

pub(super) fn disposable(output: Output, flags: &[String]) -> Result<()> {
  let options = Launch::parse(output, flags)?;
  let launch = match options {
    None => {
      println!(
        "ConsoleOS [--window | --script FILE] [--config MODULE] [--elf FILE] [--cold | --reuse] [--repeat N] [--accel auto|tcg|kvm]"
      );
      return Ok(());
    }
    Some(launch) => launch,
  };
  let accel = accelerator(launch.mode)?;
  println!("QEMU {accel}");
  let cache = Path::new(CACHE);
  LocalFiles::run(filesystem::create_private_folders(cache))?;
  scratch(|work| {
    let result = launch.run(cache, work, accel);

    match result {
      Ok(()) => Ok(()),
      Err(failure) => {
        let serial = work.join(SERIAL);

        match entry(&serial) {
          Ok(Entry::Present(_)) => {
            let Ok(()) = super::super::report(&serial);
          }
          Ok(Entry::Missing) => {}
          Err(fault) => eprintln!("could not inspect QEMU serial log: {fault}"),
        }

        Err(failure)
      }
    }
  })
}

#[cfg(test)]
mod launch_tests {
  use super::*;

  #[test]
  fn an_interactive_session_finishes_when_the_guest_exits() -> Result<()> {
    let Ok(command) = Program::True.command();
    resolver::with_guest(command, native_session)
  }

  #[test]
  fn rejects_conflicting_or_incomplete_arguments_before_starting_a_guest() -> Result<()> {
    for flags in [
      "--cold --reuse",
      "--reuse --config file",
      "--window --repeat 2",
      "--repeat 0",
      "--script",
      "--elf",
      "--config",
      "--accel",
      "--repeat",
    ] {
      let words: Vec<_> = flags.split_whitespace().map(String::from).collect();
      assert!(Launch::parse(Output::Test, &words).is_err(), "{flags}");
    }

    let flags = ["--reuse", "--repeat", "2"].map(String::from);
    let parsed = Launch::parse(Output::Test, &flags)?;
    let launch = parsed.ok_or("expected launch")?;
    assert_eq!(launch.startup, Startup::Reuse);
    assert_eq!(launch.repeat, 2);
    assert!(Launch::parse(Output::Window, &flags).is_err());
    Ok(())
  }
}

pub(super) fn startup(path: &Path) -> Result<()> {
  ensure_image(path)?;

  let accel = configured_accelerator()?;
  println!("Cold boot with QEMU {accel}. Image build excluded.");
  scratch(|work| {
    let blank = disk::template(path)?;
    disk::register(work, &blank)?;
    let template = work.join("consoleos.img");
    disk::publish(&template, &blank, &|_| {})?;
    let session = work.join(disk::SESSION);
    let Ok(start) = SystemMonotonicClock::observe();
    let fresh = disk::template(&template)?;
    disk::activate(work, fresh, None, disk::Action::Install, &|_| {})?;
    let Ok(anonymous) = SystemMonotonicClock::elapsed_since(start);
    println!("Anonymous install {:.3}s", anonymous.as_secs_f64());
    let private = work.join("accounts");
    LocalFiles::run(filesystem::create_private_directory(&private))?;
    let Ok(install_start) = SystemMonotonicClock::observe();
    disk::accounts(&private, &template, None, &|_| {})?;
    let Ok(install_time) = SystemMonotonicClock::elapsed_since(install_start);
    println!("Two-account install {:.3}s", install_time.as_secs_f64());
    let Ok(restart_start) = SystemMonotonicClock::observe();

    let verified = disk::read(&session)?;
    (verified == blank)
      .then_some(())
      .ok_or("installed bytes changed")?;

    let Ok(restart_time) = SystemMonotonicClock::elapsed_since(restart_start);
    println!(
      "Installed disk verification {:.3}s",
      restart_time.as_secs_f64()
    );
    let mut command = installed(&session, Serial::Log, accel)?;
    command.current_dir(work);
    LocalFiles::run(publish(&work.join(SERIAL), &[]))?;
    exercise(
      work,
      command,
      Boot::Cold,
      &vec![
        (String::from("c"), String::from("Number format: decimal")),
        (String::from("esc"), String::from("Console launcher")),
      ],
    )?;

    let after = LocalFiles::run(filesystem::read(&session))?;
    (after == blank)
      .then_some(())
      .ok_or("cold boot modified the session disk")?;

    Ok(())
  })
}
