//! The daemon as a program, against devices the kernel really made.
//!
//! The fast tier runs the loop in this process against a world that is not this
//! machine's. It answers what the daemon decides. It cannot answer whether the
//! devices the emulator builds are the ones the daemon goes looking for, because
//! in that tier the daemon is handed them.
//!
//! This is the other half, and it is the whole path: uinput devices built from
//! the capture of the real four, the daemon started as its own program with
//! nothing told to it, and what comes out read back off a device the kernel
//! published.
//!
//! Nothing reaches the desktop you are sitting at. The daemon's output device is
//! grabbed the moment it appears, and a grabbed device delivers to the one that
//! grabbed it and to nothing else.

use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_time::Duration;
use std::collections::BTreeSet;
use std::error::Error;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread::Builder;

use console_device_external_programs::{LocalPrograms, path_entries};
use console_core_never::Never;
use console_input_event_devices::{EventType, InputEvent};
use console_input_gamepad::capture::load_capture;
use console_input_gamepad::devices::Devices;
use console_input_gamepad::go::LegionGo;
use console_input_gamepad::router::every_profile;
use console_input_gamepad::uinput::Uinput;
use console_operating_system::input::Device;
use console_operating_system::input::{LocalInput, run_shared};
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_program_lifetime::threads;
use console_operating_system_waiting::clock::TestClock;
use console_operating_system_waiting::{Outcome, Ready, Schedule, until, until_handed, until_some};

pub type Failure = Box<dyn Error>;

pub const READS: [&str; 3] = ["keyboard", "pad", "touchpad"];

const PUBLISHED: &str = "controller-desktop";

const INSTEAD: [&str; 8] = [
  "controller-profile",
  "session-game",
  "hyprctl",
  "launcher",
  "console-brightness",
  "console-buttons",
  "console-screenshot",
  "settings-panel",
];

const INSTANCE: &str = "console-live";

const RECORDER: &str = "#!/bin/sh\n\
    {\n\
    \x20   printf '%s' \"${0##*/}\"\n\
    \x20   for argument in \"$@\"; do printf '\\t%s' \"$argument\"; done\n\
    \x20   printf '\\n'\n\
    } >> \"$CONSOLE_RAN\"\n";

const PATIENCE: Duration = Duration::from_secs(5);

use super::workspace::root;

fn every_device() -> Result<BTreeSet<PathBuf>, Never> {
  let Ok(every) = LocalInput::run(Device::every());

  Ok(every.into_iter().map(|device| device.path).collect())
}

fn wait_for(name: &str, since: &BTreeSet<PathBuf>) -> Result<Option<Device>, Never> {
  let Ok(patience) = Schedule::of(PATIENCE);

  console_operating_system_waiting::clock::LiveClock::run(until_some(patience, || {
    let Ok(every) = LocalInput::run(Device::every());

    Ok(
      every
        .into_iter()
        .find_map(|device| match since.get(&device.path) {
          Some(_) => None,
          None => (device.name.as_deref() == Some(name)).then_some(device),
        }),
    )
  }))
}

fn instead_of_the_desktop(here: &Path) -> Result<PathBuf, Failure> {
  let bin = here.join("bin");

  LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(&bin))?;
  let recorder = bin.join("recorder");

  LocalFiles::run(console_operating_system_atomic_writes::whole_with_permissions(
    &recorder,
    RECORDER.as_bytes(),
    std::fs::Permissions::from_mode(0o755),
  ))?;

  for name in INSTEAD {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::symbolic_link(&recorder, bin.join(name)),
    )?;
  }

  Ok(bin)
}

fn path_for(
  paths: &std::collections::BTreeMap<String, String>,
  role: &str,
) -> Result<String, Failure> {
  let path = paths
    .get(role)
    .ok_or_else(|| format!("the emulator made no {role}"))?;

  Ok(path.clone())
}

struct Recording {
  socket: Option<PathBuf>,
  at: PathBuf,
}

impl Recording {
  fn stop(&mut self) -> Result<(), Never> {
    match self.socket.take() {
      Some(socket) => match console_operating_system::unix_stream::LocalSocket::run(
        console_operating_system::unix_stream::connect(socket.as_ref()),
      ) {
        Ok(wake) => drop(wake),
        Err(fault) => eprintln!("the test compositor did not receive its stop signal: {fault}"),
      },
      None => {}
    }

    Ok(())
  }
}

impl Drop for Recording {
  fn drop(&mut self) {
    let Ok(()) = self.stop();
  }
}

fn a_compositor_that_writes_down(here: &Path) -> Result<Recording, Failure> {
  let instance = here.join("hypr").join(INSTANCE);
  let socket = instance.join(console_compositor::socket::Socket::Requests);
  let at = here.join("dispatches");

  LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
    &instance,
  ))?;
  LocalFiles::run(console_operating_system_atomic_writes::whole(&at, b""))?;
  let mut recording = LocalFiles::run(filesystem::open_append(
    &at,
    filesystem::AppendFile::Existing,
  ))?;
  let listener = console_operating_system::unix_stream::LocalSocket::run(
    console_operating_system::unix_stream::bind(&socket),
  )?;

  let compositor = threads::LocalThreads::run(threads::spawn(Builder::new(), move || {
    let Ok(()) = serve_asks(listener, &mut recording);
  }))?;
  let Ok(()) = threads::let_go(compositor);

  Ok(Recording {
    socket: Some(socket),
    at,
  })
}

fn serve_asks(
  listener: std::os::unix::net::UnixListener,
  recording: &mut std::fs::File,
) -> Result<(), Never> {
  for asking in listener.incoming() {
    let Ok(keep) = answer_ask(asking, recording);

    match keep {
      Keep::Going => {}
      Keep::Stop => return Ok(()),
    }
  }

  Ok(())
}

enum Keep {
  Going,
  Stop,
}

fn answer_ask(
  asking: std::io::Result<std::os::unix::net::UnixStream>,
  recording: &mut std::fs::File,
) -> Result<Keep, Never> {
  let mut stream = match asking {
    Ok(stream) => stream,
    Err(fault) => {
      eprintln!("the test compositor could not accept a connection: {fault}");

      return Ok(Keep::Stop);
    }
  };
  let Ok(ask) = read_ask(&stream);

  match ask {
    Ask::Line(line) => {
      let Ok(()) = reply_ask(&mut stream, recording, &line);

      Ok(Keep::Going)
    }
    Ask::Skip => Ok(Keep::Going),
    Ask::Stop => Ok(Keep::Stop),
  }
}

enum Ask {
  Line(String),
  Skip,
  Stop,
}

fn read_ask(stream: &std::os::unix::net::UnixStream) -> Result<Ask, Never> {
  let mut reading = BufReader::new(stream);

  Ok(match reading.fill_buf() {
    Ok([]) => Ask::Stop,
    Ok(bytes) => match std::str::from_utf8(bytes) {
      Ok(line) => Ask::Line(line.to_string()),
      Err(fault) => {
        eprintln!("the test compositor received invalid UTF-8: {fault}");

        Ask::Skip
      }
    },
    Err(fault) => {
      eprintln!("the test compositor could not read a request: {fault}");

      Ask::Skip
    }
  })
}

fn reply_ask(
  stream: &mut std::os::unix::net::UnixStream,
  recording: &mut std::fs::File,
  line: &str,
) -> Result<(), Never> {
  let told = match line.strip_prefix('/') {
    Some(rest) => rest.replacen(' ', "\t", 1),
    None => line.replacen(' ', "\t", 1),
  };
  let Ok(reply) = reply_for(&told, recording);

  match stream.write_all(reply.as_bytes()) {
    Ok(()) => Ok(()),
    Err(fault) => {
      eprintln!("the test compositor could not answer a request: {fault}");

      Ok(())
    }
  }
}

fn reply_for(told: &str, recording: &mut std::fs::File) -> Result<&'static str, Never> {
  Ok(match told {
    "j/devices" => r#"{"mice":[],"keyboards":[],"tablets":[],"touch":[]}"#,
    "j/layers" | "j/activewindow" => "{}",
    "j/binds" | "j/clients" | "j/workspaces" | "j/monitors" => "[]",
    request => {
      let Ok(()) = maybe_record(request, recording);

      "ok"
    }
  })
}

fn maybe_record(request: &str, recording: &mut std::fs::File) -> Result<(), Never> {
  let mut words = request.split('\t');

  match (
    words.next(),
    words.next().and_then(|word| word.strip_prefix("hl.bind(")),
  ) {
    (Some("eval"), Some(_binding)) => Ok(()),
    _ => write_record(request, recording),
  }
}

fn write_record(told: &str, recording: &mut std::fs::File) -> Result<(), Never> {
  let entry = format!("hyprctl\t{told}\n");

  match recording.write_all(entry.as_bytes()) {
    Ok(()) => Ok(()),
    Err(fault) => {
      eprintln!("the test compositor could not record a request: {fault}");

      Ok(())
    }
  }
}

struct Start {
  here: TemporaryPath,
  ran_at: PathBuf,
  said_at: PathBuf,
  voice: std::fs::File,
  paths: std::collections::BTreeMap<String, String>,
  go: LegionGo<Uinput, TestClock>,
  asked: Recording,
}

fn prepared() -> Result<Start, Failure> {
  let Ok(root) = root();
  let location = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::private("controller-live"),
  )?;
  let Ok(here) = TemporaryPath::directory(location, |_, fault| {
    eprintln!("removing test directory: {fault}")
  });
  let ran_at = here.join("ran");
  let said_at = here.join("stderr");

  let voice = written_logs(&ran_at, &said_at)?;
  let (go, paths) = emulated(&root)?;
  let asked = a_compositor_that_writes_down(&here)?;

  Ok(Start {
    here,
    ran_at,
    said_at,
    voice,
    paths,
    go,
    asked,
  })
}

fn written_logs(ran_at: &Path, said_at: &Path) -> Result<std::fs::File, Failure> {
  LocalFiles::run(console_operating_system_atomic_writes::whole(ran_at, b""))?;
  LocalFiles::run(console_operating_system_atomic_writes::whole(said_at, b""))?;

  let voice = LocalFiles::run(filesystem::open_append(
    said_at,
    filesystem::AppendFile::Existing,
  ))?;

  Ok(voice)
}

fn emulated(
  root: &Path,
) -> Result<
  (
    LegionGo<Uinput, TestClock>,
    std::collections::BTreeMap<String, String>,
  ),
  Failure,
> {
  let seen = load_capture()?;
  let world = load_capture()?;
  let uinput = Uinput::of(&seen)?;
  let Ok(devices) = Devices::new(world, uinput);
  let Ok(paths) = devices.paths();
  let profiles = console_input_gamepad::profile::LocalFiles::run(every_profile(root))?;
  let go = LegionGo::new(
    profiles,
    devices,
    TestClock::default(),
    console_input_gamepad::router::NAME,
  )?;

  Ok((go, paths))
}

fn start_desktop(start: Start) -> Result<Running, Failure> {
  let Ok(was) = every_device();
  let process = launched(&start)?;
  let Ok(out) = wait_for(PUBLISHED, &was);

  match &out {
    Some(published) => run_shared(Device::grab(), published)?,
    None => {}
  }

  let running = Running {
    go: start.go,
    out,
    said_at: start.said_at,
    process: Some(process),
    ran_at: start.ran_at,
    asked: start.asked,
    _here: start.here,
  };
  let Ok(_) = running.reading();

  Ok(running)
}

fn launched(start: &Start) -> Result<BoundToParent, Failure> {
  let path = search_path(&start.here)?;
  let named = named_devices(&start.paths)?;
  let voice = start.voice.try_clone()?;

  spawn_desktop(start, path, named, voice)
}

fn search_path(here: &Path) -> Result<std::ffi::OsString, Failure> {
  let Ok(search) = LocalPrograms::run(path_entries());
  let entries = search.ok_or("PATH is missing")?;
  let instead = instead_of_the_desktop(here)?;

  let path = std::env::join_paths(std::iter::once(instead).chain(entries))?;
  Ok(path)
}

fn spawn_desktop(
  start: &Start,
  path: std::ffi::OsString,
  named: (String, String, String),
  voice: std::fs::File,
) -> Result<BoundToParent, Failure> {
  let process = console_operating_system::Effect::run(
    alongside(),
    {
      let Ok(prepared_command) =
        console_device_external_programs::command_for(env!("CARGO_BIN_EXE_controller-desktop"));
      prepared_command
    }
    .env("PATH", path)
    .env("CONSOLE_RAN", &start.ran_at)
    .env("XDG_RUNTIME_DIR", &start.here)
    .env(console_compositor::session::SIGNATURE, INSTANCE)
    .env("CONSOLE_PAD", named.0)
    .env("CONSOLE_KEYS", named.1)
    .env("CONSOLE_TOUCHPAD", named.2)
    .stderr(Stdio::from(voice)),
  )?;

  Ok(process)
}

fn named_devices(
  paths: &std::collections::BTreeMap<String, String>,
) -> Result<(String, String, String), Failure> {
  let pad = path_for(paths, "pad")?;
  let keys = path_for(paths, "keyboard")?;
  let touchpad = path_for(paths, "touchpad")?;

  Ok((pad, keys, touchpad))
}

fn gathered(out: &mut Device, duration: Duration) -> Result<Vec<InputEvent>, Failure> {
  run_shared(Device::nonblocking(), out)?;
  let mut every: Vec<InputEvent> = Vec::new();
  let mut failure = None;
  let Ok(window) = Schedule::asking_every(duration, Duration::from_millis(10));
  let Ok(_) = console_operating_system_waiting::clock::LiveClock::run(until_handed(
    window,
    &mut (out, &mut every, &mut failure),
    |(out_2, every_2, fault_slot)| read_once(out_2, every_2, fault_slot),
  ));

  match failure {
    Some(fault) => Err(Failure::from(fault)),
    None => Ok(every),
  }
}

fn read_once(
  out: &mut Device,
  every: &mut Vec<InputEvent>,
  fault_slot: &mut Option<std::io::Error>,
) -> Result<Ready, Never> {
  match console_operating_system::Effect::run(Device::read_events(), out) {
    Ok(arrived) => {
      every.extend(arrived.into_iter().flat_map(|event| match event.kind {
        EventType::SYNCHRONIZATION => None,
        EventType(_) => Some(event),
      }));

      Ok(Ready::NotYet)
    }
    Err(fault) => read_fault(fault, fault_slot),
  }
}

fn read_fault(
  fault: std::io::Error,
  fault_slot: &mut Option<std::io::Error>,
) -> Result<Ready, Never> {
  match fault.kind().cmp(&std::io::ErrorKind::WouldBlock) {
    ::core::cmp::Ordering::Equal => Ok(Ready::NotYet),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
      *fault_slot = Some(fault);

      Ok(Ready::Yes)
    }
  }
}

pub struct Running {
  go: LegionGo<Uinput, TestClock>,
  out: Option<Device>,
  said_at: PathBuf,
  process: Option<BoundToParent>,
  ran_at: PathBuf,
  asked: Recording,
  _here: TemporaryPath,
}

impl Running {
  pub fn new() -> Result<Self, Failure> {
    let start = prepared()?;

    start_desktop(start)
  }

  fn reading(&self) -> Result<Outcome, Never> {
    let Ok(patience) = Schedule::of(PATIENCE);

    console_operating_system_waiting::clock::LiveClock::run(until(patience, || {
      let Ok(said) = self.said();

      for name in READS {
        match said.find(&format!("reading the {name}")) {
          None => return Ok(Ready::NotYet),
          Some(_) => {}
        }
      }

      Ok(Ready::Yes)
    }))
  }

  pub fn ran(&self) -> Result<Vec<Vec<String>>, Failure> {
    let Ok(patience) = Schedule::of(PATIENCE);
    let Ok(_) = console_operating_system_waiting::clock::LiveClock::run(until(patience, || {
      for at in [&self.ran_at, &self.asked.at] {
        let held = match LocalFiles::run(filesystem::read_text(at)) {
          Ok(held) => held,
          Err(_unavailable) => continue,
        };

        match held.split_once('\n') {
          Some(_) => return Ok(Ready::Yes),
          None => {}
        }
      }

      Ok(Ready::NotYet)
    }));

    self.commands()
  }

  pub fn events(&mut self, duration: Duration) -> Result<Vec<InputEvent>, Failure> {
    let out = match self.out.as_mut() {
      Some(out) => out,
      None => return Ok(Vec::new()),
    };

    gathered(out, duration)
  }

  pub fn total(
    &mut self,
    (kind, code): (EventType, u16),
    duration: Duration,
  ) -> Result<i32, Failure> {
    let events = self.events(duration)?;

    Ok(
      events
        .iter()
        .flat_map(|event| ((event.kind, event.code) == (kind, code)).then_some(event.value))
        .fold(0, |sum, value| sum.within_limits_add(value)),
    )
  }

  pub fn commands(&self) -> Result<Vec<Vec<String>>, Failure> {
    let recorded = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&self.ran_at),
    )?;
    let asked = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&self.asked.at),
    )?;

    Ok(
      recorded
        .split_inclusive('\n')
        .chain(asked.split_inclusive('\n'))
        .flat_map(|line| line.strip_suffix('\n'))
        .flat_map(|line| match line {
          "" => None,
          _command => Some(line.split('\t').map(str::to_string).collect()),
        })
        .collect(),
    )
  }

  pub fn names(&self) -> Result<Vec<String>, Failure> {
    let ran = self.ran()?;

    Ok(
      ran
        .into_iter()
        .flat_map(|arguments| arguments.into_iter().next())
        .collect(),
    )
  }

  pub fn go(&mut self) -> Result<&mut LegionGo<Uinput, TestClock>, Never> {
    Ok(&mut self.go)
  }

  pub fn said(&self) -> Result<String, Never> {
    Ok(
      match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::read_text(&self.said_at),
      ) {
        Ok(said) => said,
        Err(_diagnostic_is_unreadable) => String::new(),
      },
    )
  }
}

impl Drop for Running {
  fn drop(&mut self) {
    match self.out.as_mut() {
      Some(out) => match run_shared(Device::ungrab(), out) {
        Ok(()) => {}
        Err(fault) => eprintln!("the test output device could not be ungrabbed: {fault}"),
      },
      None => {}
    }

    drop(self.process.take());
    let Ok(()) = self.go.close();
    let Ok(()) = self.asked.stop();
  }
}

#[cfg(test)]
pub fn required() -> Result<Running, Failure> {
  let _ = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::metadata("/etc/console-test-vm"),
  )
  .map_err(|fault| {
    std::io::Error::new(
      fault.kind(),
      "virtual input requires a test VM. Run just test e2e-live",
    )
  })?;
  let running = Running::new()?;
  let Ok(said) = running.said();

  assert!(
    running.out.is_some(),
    "the daemon never published a device: {said}"
  );

  Ok(running)
}
