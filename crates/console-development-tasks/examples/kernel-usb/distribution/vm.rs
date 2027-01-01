//! Installed sessions reload all disk state. Only disposable tests can
//! restore a launcher that has already mounted a disk. Disposable machines
//! use a stable CPU model and each launch gets its own firmware variable store.
//! The checkpoint key includes the guest acknowledgements expected by this runner.
use super::*;
use console_core_arguments::Presence;
use console_core_bounded_reads::{Line, LineEnding, ReadError};
use console_core_computer_concepts::Equality;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{LocalPrograms, Program};
use console_core_iteration::{Step, iterate};
use console_device_locations::{LocalPlaces, Locations};
use console_core_time::{DurationArithmetic, ElapsedTime};
use console_operating_system::descriptor_wait::{self, LocalPolling, Wake};
use console_operating_system::program_lifetime::LocalSignals;
use console_operating_system_descriptors::{Conditions, WatchSource};
use console_program_lifetime::LocalChildren;
use console_operating_system_waiting::{
  Schedule,
  clock::{Clock, LiveClock},
  until_some_handed_result,
};
use serde_json::value::RawValue;
use std::collections::BTreeMap;
use std::io::BufRead;
use std::ops::ControlFlow;

mod elf;
pub(super) mod firmware;

const CACHE: &str = "target/consoleos/vm";
const PANEL: &str = "VGA,id=internal,vgamem_mb=16,xres=1280,yres=800,xmax=1280,ymax=800";
pub(super) const SERIAL: &str = "serial.log";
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
    "iothread=storage,queue-size=8,num-queues=1,request-merging=off,bootindex=1"
  );
  let disk_name = disk.to_str().ok_or("invalid disk path")?;
  let path = disk_name.replace(',', ",,");
  let Ok(mut qemu) = Program::QemuX86_64.command();
  let cpu = match (&mode, accel) {
    (Machine::Installed, "kvm") => "host",
    _ => "qemu64",
  };
  qemu.args([
    "-machine",
    "q35",
    "-cpu",
    cpu,
    "-m",
    "256M",
    "-smp",
    "2,sockets=1,cores=2,threads=1",
  ]);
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
    "-object",
    "iothread,id=storage",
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

pub(super) fn headless(command: &mut Command) -> std::result::Result<(), Never> {
  command
    .args(["-display", "none", "-qmp", "stdio"])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped());
  Ok(())
}

fn emulator() -> Result<PathBuf> {
  let Ok(name) = Program::QemuX86_64.name();
  let path = LocalPrograms::run(console_device_external_programs::provide(name))?;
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
  let Ok(mut command) = console_device_external_programs::command_for(binary);
  command.args(["-display", "help"]);
  let output =
    console_operating_system_processes::Effect::run(capture_command(COMMAND_BUDGET), &mut command)?;

  output
    .status
    .success()
    .then_some(())
    .ok_or("QEMU display probe failed")?;
  let modes = String::from_utf8([output.stdout, output.stderr].concat())?;
  let record = serde_json::to_vec(&(stamp, &modes))?;
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    path, &record,
  ))?;
  Ok(modes)
}

pub(super) fn configured_accelerator() -> Result<&'static str> {
  let Ok(setting) = LocalPlaces.variable_text("CONSOLEOS_ACCEL");

  match setting.as_deref() {
    Some(requested) => accelerator(requested),
    None => accelerator("auto"),
  }
}

fn test_surface(command: &mut Command) -> Result<()> {
  let display = native_display()?;

  match display {
    Some(_backend) => {}
    None => {
      let _surface = window::surface(command)?;
    }
  }

  Ok(())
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
      let Ok(display) = LocalPlaces::run(console_device_locations::wayland_display());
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
  guest_status(guest)
}

pub(super) fn guest_status(guest: &mut BoundToParent) -> Result<()> {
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
      let Ok(()) = scheduling::interactive();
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

fn surface_argument(text: &str) -> std::result::Result<&str, Never> {
  const PREFIX: &str = "memory-backend-file,id=surface,size=4M,mem-path=/proc/self/fd/";
  let descriptor = text
    .strip_prefix(PREFIX)
    .and_then(|rest| rest.strip_suffix(",share=on"));
  let number = match descriptor {
    Some(value) => value,
    None => return Ok(text),
  };

  Ok(match number.parse::<u32>() {
    Ok(_) => "memory-backend-file,id=surface,size=4M,mem-path=/proc/self/fd/FD,share=on",
    Err(_invalid_descriptor) => text,
  })
}

#[doc = "Equivalent launches may inherit different descriptor numbers for the same surface."]
fn identity(cmd: &Command) -> Result<Value> {
  let binary = emulator()?;
  let args = std::iter::once(cmd.get_program())
    .chain(cmd.get_args())
    .map(|word| {
      let text = word.to_str().ok_or("invalid QEMU argument")?;
      let Ok(argument) = surface_argument(text);
      Ok::<_, &'static str>(argument)
    })
    .collect::<std::result::Result<Vec<_>, _>>()?;
  let firmware_code = ovmf(FirmwareImage::Code)?;
  let variables = ovmf(FirmwareImage::Variables)?;
  let code = checksum(firmware_code)?;
  let storage = checksum(variables)?;
  let emulator_id = checksum(&binary)?;
  let Ok(protocol) = smoke(Some(1));
  Ok(
    json!({"command":args,"emulator":emulator_id,"protocol":protocol, "testSlot":1, "layout":disk::LAYOUT,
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

pub(super) fn expect(
  log: &mut io::BufReader<File>,
  guest: &mut BoundToParent,
  message: &str,
  deadline: Instant,
) -> Result<()> {
  let Ok(now) = SystemMonotonicClock::observe();
  let Ok(schedule) =
    Schedule::asking_every(deadline.time_since_or_zero(now), Duration::from_millis(5));
  let Ok(mut clock) = LiveClock::started();
  let mut sources = (log, guest);
  let found = console_operating_system_waiting::Effect::run(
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

fn capture(work: &Path, cmd: Command, data: &mut [u8], target: &Path) -> Result<()> {
  save_machine(work, cmd, data, target, ready)
}

#[cfg(test)]
mod monitor_tests {
  use super::{
    Progress::{Migrating, Restoring},
    Response::{Complete, Pending, Resume},
    Result,
  };

  #[test]
  fn migration_and_restore_wait_for_their_own_completion_signals() -> Result<()> {
    assert_eq!(Migrating.received(r#"{"status":"active"}"#)?, Pending);
    assert_eq!(Migrating.received(r#"{"status":"completed"}"#)?, Complete);
    assert!(Migrating.received(r#"{"status":"cancelled"}"#).is_err());
    assert!(Migrating.received(r#"{"status":"failed"}"#).is_err());
    assert!(Migrating.received("{}").is_err());
    assert_eq!(Restoring.received(r#"{"running":false}"#)?, Pending);
    assert_eq!(Restoring.received(r#"{"running":true}"#)?, Complete);
    assert!(Restoring.received(r#"{"running":"yes"}"#).is_err());
    let paused = Restoring.received(r#"{"status":"paused","running":false}"#)?;
    assert_eq!(paused, Resume);
    Ok(())
  }
}

pub(super) fn restore_window(monitor: &mut Monitor) -> Result<()> {
  let Ok(start) = SystemMonotonicClock::observe();
  let deadline = start
    .checked_add(Duration::from_secs(90))
    .ok_or("restore deadline overflow")?;
  Progress::Restoring.wait(monitor, deadline)
}

#[derive(Debug, PartialEq, Eq)]
enum Response {
  Pending,
  Resume,
  Complete,
}

impl From<bool> for Response {
  fn from(running: bool) -> Self {
    match running {
      true => Self::Complete,
      false => Self::Pending,
    }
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

    let response = self.received(reply.get())?;

    match response {
      Response::Complete => Ok(Some(())),
      Response::Pending => Ok(None),
      Response::Resume => {
        monitor.execute("cont", json!({}))?;
        Ok(None)
      }
    }
  }

  fn received(&self, reply: &str) -> Result<Response> {
    let fields: BTreeMap<String, Box<RawValue>> = serde_json::from_str(reply)?;

    match self {
      Self::Migrating => migration_progress(&fields, reply),
      Self::Restoring => {
        let status = fields
          .get("status")
          .map(|field| serde_json::from_str::<String>(field.get()))
          .transpose()?;

        match status.as_deref() {
          Some("paused") => return Ok(Response::Resume),
          Some(_) | None => {}
        }

        let running = fields.get("running").ok_or("missing running status")?;
        let active: bool = serde_json::from_str(running.get())?;
        Ok(Response::from(active))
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
    let found = console_operating_system_waiting::Effect::run(
      until_some_handed_result(schedule, monitor, |active| self.probe(active)),
      &mut clock,
    )?;
    found.ok_or_else(|| Failure::from(timeout))
  }
}

fn migration_progress(fields: &BTreeMap<String, Box<RawValue>>, reply: &str) -> Result<Response> {
  let field = fields.get("status").ok_or("missing migration status")?;
  let status: String = serde_json::from_str(field.get())?;

  match status.as_str() {
    "completed" => Ok(Response::Complete),
    "failed" | "cancelled" => Err(Failure::from(format!("migration failed {reply}"))),
    _ => Ok(Response::Pending),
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
    let remaining = self.deadline.time_since_or_zero(now);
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

fn verify_checkpoint(work: &Path, data: &mut [u8], start: Instant) -> Result<()> {
  let observed = LocalFiles::run(filesystem::read(work.join(DISK)))?;
  let matches = disk::matches_transition(data, &observed, disk::Transition::FirstBoot)?;

  match matches {
    Equality::Unequal => {
      let offset = observed
        .iter()
        .zip(data.iter())
        .position(|(a, b)| a != b)
        .map(|position| {
          let Ok(bytes) = console_core_number_conversion::fixed_index(position);
          bytes
        });
      return Err(Failure::from(format!(
        "guest wrote to disk before checkpoint at {offset:?}"
      )));
    }
    Equality::Equal => data.copy_from_slice(&observed),
  }

  let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);
  println!("Captured clean machine in {:.3}s", elapsed.as_secs_f64());
  Ok(())
}

enum Migration {
  Live,
  Paused,
}

impl Migration {
  fn for_guest(command: &Command) -> std::result::Result<Self, Never> {
    let tcg = command.get_args().any(|arg| arg == "tcg");
    let shared = command
      .get_args()
      .flat_map(|arg| arg.to_str())
      .any(|arg| arg.starts_with("ivshmem-plain,"));

    Ok(match (tcg, shared) {
      (true, true) => Self::Paused,
      (false, _) | (true, false) => Self::Live,
    })
  }
}

#[doc = "Pause TCG at the clean boot boundary because live migration with ivshmem can abort during dirty-range tracking."]
fn save_machine(
  work: &Path,
  mut cmd: Command,
  data: &mut [u8],
  target: &Path,
  wait: fn(&mut io::BufReader<File>, &mut BoundToParent, Instant) -> Result<()>,
) -> Result<()> {
  reset(work, data)?;
  let Ok(migration) = Migration::for_guest(&cmd);
  let Ok(()) = headless(&mut cmd);
  let Ok(start) = SystemMonotonicClock::observe();
  resolver::with_guest(cmd, |guest| {
    let mut session = Session::connect(guest, work, start)?;
    wait(&mut session.log, session.guest, session.deadline)?;

    match migration {
      Migration::Paused => session.monitor.execute("stop", json!({}))?,
      Migration::Live => {}
    }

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
  let file = LocalFiles::run(filesystem::open_read_only(cache.join("ready.img")))?;
  let limit = console_core_bounded_reads::bytes(disk::LENGTH);
  let data = console_core_bounded_reads::run(file, limit)?;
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

fn reusable(
  cache: &Path,
  key: &Value,
  version: Option<u8>,
  input: &[u8],
) -> Result<Option<Vec<u8>>> {
  let saved = match SavedMachine::read(&cache.join("ready.json"), Machine::Disposable) {
    Ok(machine) => machine,
    Err(_missing_or_stale) => return Ok(None),
  };

  match Equality::from(saved.probe == version) {
    Equality::Unequal => return Ok(None),
    Equality::Equal => {}
  }

  let (captured, _) = match restore(cache, key.clone(), saved) {
    Ok(pair) => pair,
    Err(_missing_or_stale) => return Ok(None),
  };
  let same = disk::matches_transition(input, &captured, disk::Transition::DisposableRebuild)?;

  match same {
    Equality::Unequal => Ok(None),
    Equality::Equal => Ok(Some(captured)),
  }
}

pub(super) fn checkpoint(
  cache: &Path,
  work: &Path,
  key: Value,
  build: Option<Build>,
  save: impl FnOnce(&mut [u8], &Path) -> Result<()>,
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
    Some((mut data, version)) => {
      let valid = reusable(cache, &key, version, &data)?;

      match valid {
        Some(captured) => data = captured,
        None => temporary(cache, |stage| {
          let target = stage.join("ready.vm");
          save(&mut data, &target)?;
          let Ok(id) = digest(&data);
          let expected = image_key(key, &id)?;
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
      Boot::Firmware { access, .. } => self.restore_firmware(access),
    };
    prepared?;

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(self.start);
    println!("Keyboard ready in {:.3}s", elapsed.as_secs_f64());
    Ok(())
  }

  fn restore_firmware(&mut self, access: &disk::Access) -> Result<()> {
    Progress::Restoring.wait(&mut self.monitor, self.deadline)?;

    match access {
      disk::Access::Accounts => self.sign_in(),
      disk::Access::Anonymous => ready(&mut self.log, self.guest, self.deadline),
    }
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
      let Ok(()) = clock.pause(Duration::from_millis(50).within_limits_subtract(elapsed));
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

struct Guest<'a> {
  cache: &'a Path,
  work: &'a Path,
  accel: &'a str,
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

#[derive(Clone, Copy)]
enum Argument {
  Accelerator,
  Repeat,
  Module,
  Program,
  Script,
}

struct Options {
  cold: Presence,
  reuse: Presence,
  pending: Option<(Argument, &'static str)>,
}

impl Options {
  fn read<'a>(&mut self, launch: &mut Launch<'a>, text: &'a str) -> Result<ControlFlow<()>> {
    match self.pending.take() {
      Some((field, _)) => launch.assign(field, text)?,
      None => return self.flag(launch, text),
    }

    Ok(ControlFlow::Continue(()))
  }

  fn flag(&mut self, launch: &mut Launch<'_>, text: &str) -> Result<ControlFlow<()>> {
    match text {
      "--window" => launch.output = Output::Window,
      "--reuse" => self.reuse = Presence::Present,
      "--cold" => self.cold = Presence::Present,
      "-h" | "--help" => return Ok(ControlFlow::Break(())),
      _ => return self.parameter(text),
    }

    Ok(ControlFlow::Continue(()))
  }

  fn parameter(&mut self, text: &str) -> Result<ControlFlow<()>> {
    let parameters = [
      ("--accel", Argument::Accelerator, "missing accelerator"),
      ("--repeat", Argument::Repeat, "missing repeat count"),
      ("--config", Argument::Module, "missing module"),
      ("--elf", Argument::Program, "missing native test ELF"),
      ("--script", Argument::Script, "missing script"),
    ];
    let (_, field, missing) = parameters
      .into_iter()
      .find(|(name, _, _)| *name == text)
      .ok_or_else(|| Failure::from(format!("unknown option {text}")))?;
    self.pending = Some((field, missing));
    Ok(ControlFlow::Continue(()))
  }

  fn startup(self, config: Option<&str>) -> Result<Startup> {
    use Presence::{Absent, Present};

    match (self.cold, self.reuse, config) {
      (Absent, Absent, _) => Ok(Startup::Prepare),
      (Present, Absent, _) => Ok(Startup::Cold),
      (Absent, Present, None) => Ok(Startup::Reuse),
      (_, Present, _) => Err(Failure::from("incompatible test options")),
    }
  }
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
    let mut options = Options {
      cold: Presence::Absent,
      reuse: Presence::Absent,
      pending: None,
    };

    for word in flags {
      let action = options.read(&mut launch, word)?;

      match action {
        ControlFlow::Break(()) => return Ok(None),
        ControlFlow::Continue(()) => {}
      }
    }

    launch.validate(options).map(Some)
  }

  fn validate(mut self, options: Options) -> Result<Self> {
    match options.pending {
      Some((_, missing)) => return Err(Failure::from(missing)),
      None => {}
    }

    let startup = options.startup(self.config)?;
    self.startup = startup;

    match (self.output, self.repeat, &self.steps) {
      (Output::Window, 1, None) | (Output::Test, 1.., _) => Ok(self),
      _ => Err(Failure::from("incompatible test options")),
    }
  }

  fn assign(&mut self, field: Argument, text: &'a str) -> Result<()> {
    match field {
      Argument::Accelerator => self.mode = text,
      Argument::Repeat => return self.set_repeat(text),
      Argument::Module => self.config = Some(text),
      Argument::Program => self.program = Some(text),
      Argument::Script => return self.load_script(text),
    }

    Ok(())
  }

  fn set_repeat(&mut self, text: &str) -> Result<()> {
    let count = text.parse()?;
    self.repeat = count;
    Ok(())
  }

  fn load_script(&mut self, text: &str) -> Result<()> {
    let bytes = LocalFiles::run(filesystem::read(text))?;
    let instructions = script(&bytes)?;
    self.steps = Some(instructions);
    Ok(())
  }

  fn build(&self, machine: &Guest<'_>) -> Result<Build> {
    let Guest { work, cache, .. } = *machine;
    let build = match self.startup {
      Startup::Cold => return provision(work, cache, self.config),
      Startup::Reuse => None,
      Startup::Prepare => {
        let built = provision(work, cache, self.config)?;
        Some(built)
      }
    };
    Self::checkpoint_build(machine, build)
  }

  fn checkpoint_build(machine: &Guest<'_>, build: Option<Build>) -> Result<Build> {
    let Guest { work, cache, accel } = *machine;
    let mut command = guest(accel, work)?;
    test_surface(&mut command)?;
    let key = identity(&command)?;
    checkpoint(cache, work, key, build, |data, target| {
      capture(work, command, data, target)
    })
  }

  fn test_image(&self, machine: &Guest<'_>) -> Result<Build> {
    let (mut data, version) = self.build(machine)?;

    match self.program {
      Some(path) => elf::install(&mut data, Path::new(path))?,
      None => {}
    }

    Ok((data, version))
  }

  fn run(self, machine: Guest<'_>) -> Result<()> {
    let (data, version) = self.test_image(&machine)?;
    let Guest { work, accel, .. } = machine;
    let Ok(instructions) = Self::instructions(self.steps, version, &data);

    for _ in 0..self.repeat {
      reset(work, &data)?;
      let command = guest(accel, work)?;
      self
        .startup
        .execute(self.output, command, work, &instructions)?;
    }

    Ok(())
  }

  fn instructions(
    steps: Option<Steps>,
    version: Option<u8>,
    data: &[u8],
  ) -> std::result::Result<Steps, Never> {
    let mut instructions = match steps {
      Some(scripted) => scripted,
      None => {
        let Ok(defaults) = smoke(version);
        defaults
      }
    };
    let Ok(signature) = elf::signature(data);

    match signature {
      Equality::Equal => {
        instructions.insert(0, (String::from("1"), String::from("Native test exit 0")))
      }
      Equality::Unequal => {}
    }

    Ok(instructions)
  }
}

impl Startup {
  fn execute(
    self,
    output: Output,
    mut command: Command,
    work: &Path,
    instructions: &Steps,
  ) -> Result<()> {
    let boot = match self {
      Self::Cold => Boot::Cold,
      Self::Prepare | Self::Reuse => {
        command.args(["-incoming", "file:ready.vm"]);
        Boot::Launcher
      }
    };

    match output {
      Output::Window => self.display(command, work),
      Output::Test => {
        test_surface(&mut command)?;
        exercise(work, command, boot, instructions)
      }
    }
  }

  fn display(self, command: Command, work: &Path) -> Result<()> {
    let display = backend()?;
    let viewer = match self {
      Self::Reuse => window::Viewer::Reuse,
      Self::Cold | Self::Prepare => window::Viewer::Build,
    };
    window(command, work, display, viewer)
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
    launch.run(Guest { cache, work, accel }).inspect_err(|_| {
      let Ok(()) = report_serial(work);
    })
  })
}

fn report_serial(work: &Path) -> std::result::Result<(), Never> {
  let serial = work.join(SERIAL);

  match entry(&serial) {
    Ok(Entry::Present(_)) => {
      let Ok(()) = super::super::report(&serial);
    }
    Ok(Entry::Missing) => {}
    Err(fault) => eprintln!("could not inspect QEMU serial log: {fault}"),
  }

  Ok(())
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
  fn pending_values_take_precedence_over_help_and_startup_flags() -> Result<()> {
    let flags = ["--config", "--cold", "--elf", "--help"].map(String::from);
    let parsed = Launch::parse(Output::Test, &flags)?;
    let launch = parsed.ok_or("expected launch")?;
    assert_eq!(launch.startup, Startup::Prepare);
    assert_eq!(launch.config, Some("--cold"));
    assert_eq!(launch.program, Some("--help"));
    let help = ["--reuse", "--cold", "--help"].map(String::from);
    let request = Launch::parse(Output::Test, &help)?;
    assert!(request.is_none());
    Ok(())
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
      assert!(
        matches!(Launch::parse(Output::Test, &words), Err(_)),
        "{flags}"
      );
    }

    let flags = ["--reuse", "--repeat", "2"].map(String::from);
    let parsed = Launch::parse(Output::Test, &flags)?;
    let launch = parsed.ok_or("expected launch")?;
    assert_eq!(launch.startup, Startup::Reuse);
    assert_eq!(launch.repeat, 2);
    assert!(matches!(Launch::parse(Output::Window, &flags), Err(_)));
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
    let installation =
      disk::matches_transition(&blank, &verified, disk::Transition::Installation)?;
    (installation == Equality::Equal)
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
    let boot = disk::matches_transition(&verified, &after, disk::Transition::FirstBoot)?;
    (boot == Equality::Equal)
      .then_some(())
      .ok_or("cold boot modified the session disk")?;

    Ok(())
  })
}
