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

use console_core_atomic_writes::filesystem::TemporaryPath;
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_time::Duration;
use std::collections::BTreeSet;
use std::error::Error;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread::Builder;

use console_core_external_programs::{LocalPrograms, path_entries};
use console_core_never::Never;
use console_input_event_devices::{EventType, InputEvent};
use console_input_gamepad::capture::load_capture;
use console_input_gamepad::devices::Devices;
use console_input_gamepad::go::LegionGo;
use console_input_gamepad::router::every_profile;
use console_input_gamepad::uinput::Uinput;
use console_operating_system_linux::input::Device;
use console_operating_system_linux::input::{LocalInput, run_shared};
use console_operating_system_process_supervision_local::{BoundToParent, alongside};
use console_program_lifetime::threads;
use console_waiting::clock::TestClock;
use console_waiting::{Outcome, Ready, Schedule, until, until_handed, until_some};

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

  console_waiting::clock::LiveClock::run(until_some(patience, || {
    let Ok(every) = LocalInput::run(Device::every());

    Ok(
      every
        .into_iter()
        .filter(|device| !since.contains(&device.path))
        .find(|device| device.name.as_deref() == Some(name)),
    )
  }))
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "INSTEAD is a fixed list of executable names without path separators"
  )
)]
fn instead_of_the_desktop(here: &Path) -> Result<PathBuf, Failure> {
  let bin = here.join("bin");

  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(&bin))?;
  let recorder = bin.join("recorder");

  LocalFiles::run(console_core_atomic_writes::whole_with_permissions(
    &recorder,
    RECORDER.as_bytes(),
    std::fs::Permissions::from_mode(0o755),
  ))?;

  for name in INSTEAD {
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::symbolic_link(&recorder, bin.join(name)),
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
      Some(socket) => match console_operating_system_linux::unix_stream::LocalSocket::run(
        console_operating_system_linux::unix_stream::connect(socket.as_ref()),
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

  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    &instance,
  ))?;
  LocalFiles::run(console_core_atomic_writes::whole(&at, b""))?;
  let mut recording = LocalFiles::run(filesystem::open_append(
    &at,
    filesystem::AppendFile::Existing,
  ))?;
  let listener = console_operating_system_linux::unix_stream::LocalSocket::run(
    console_operating_system_linux::unix_stream::bind(&socket),
  )?;

  let compositor = threads::LocalThreads::run(threads::spawn(Builder::new(), move || {
    for asking in listener.incoming() {
      let mut stream = match asking {
        Ok(stream) => stream,
        Err(fault) => {
          eprintln!("the test compositor could not accept a connection: {fault}");

          return;
        }
      };
      let mut reading = BufReader::new(&stream);
      let line = match reading.fill_buf() {
        Ok([]) => return,
        Ok(bytes) => match std::str::from_utf8(bytes) {
          Ok(line) => line,
          Err(fault) => {
            eprintln!("the test compositor received invalid UTF-8: {fault}");

            continue;
          }
        },
        Err(fault) => {
          eprintln!("the test compositor could not read a request: {fault}");

          continue;
        }
      };
      let told = match line.strip_prefix('/') {
        Some(rest) => rest.replacen(' ', "\t", 1),
        None => line.replacen(' ', "\t", 1),
      };
      let reply = match told.as_str() {
        "j/devices" => r#"{"mice":[],"keyboards":[],"tablets":[],"touch":[]}"#,
        "j/layers" | "j/activewindow" => "{}",
        "j/binds" | "j/clients" | "j/workspaces" | "j/monitors" => "[]",
        request => {
          let mut words = request.split('\t');

          match (words.next(), words.next().and_then(|word| word.strip_prefix("hl.bind("))) {
            (Some("eval"), Some(_binding)) => {}
            _ => {
              let entry = format!("hyprctl\t{told}\n");

              match recording.write_all(entry.as_bytes()) {
                Ok(()) => {}
                Err(fault) => {
                  eprintln!("the test compositor could not record a request: {fault}");

                  continue;
                }
              }
            }
          }

          "ok"
        }
      };

      match stream.write_all(reply.as_bytes()) {
        Ok(()) => {}
        Err(fault) => eprintln!("the test compositor could not answer a request: {fault}"),
      }
    }
  }))?;
  let Ok(()) = threads::let_go(compositor);

  Ok(Recording {
    socket: Some(socket),
    at,
  })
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
    let Ok(root) = root();
    let location = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("controller-live"),
    )?;
    let Ok(here) = TemporaryPath::directory(location, |_, fault| {
      eprintln!("removing test directory: {fault}")
    });
    let ran_at = here.join("ran");
    let said_at = here.join("stderr");

    LocalFiles::run(console_core_atomic_writes::whole(&ran_at, b""))?;
    LocalFiles::run(console_core_atomic_writes::whole(&said_at, b""))?;
    let voice = LocalFiles::run(filesystem::open_append(
      &said_at,
      filesystem::AppendFile::Existing,
    ))?;
    let seen = load_capture()?;
    let world = load_capture()?;
    let uinput = Uinput::of(&seen)?;
    let Ok(devices) = Devices::new(world, uinput);
    let Ok(paths) = devices.paths();
    let profiles = console_input_gamepad::profile::LocalFiles::run(every_profile(&root))?;
    let go = LegionGo::new(
      profiles,
      devices,
      TestClock::default(),
      console_input_gamepad::router::NAME,
    )?;
    let asked = a_compositor_that_writes_down(&here)?;
    let Ok(was) = every_device();
    let Ok(search) = LocalPrograms::run(path_entries());
    let entries = search.ok_or("PATH is missing")?;
    let instead = instead_of_the_desktop(&here)?;
    let path = std::env::join_paths(std::iter::once(instead).chain(entries))?;
    let pad = path_for(&paths, "pad")?;
    let keys = path_for(&paths, "keyboard")?;
    let touchpad = path_for(&paths, "touchpad")?;
    let process = console_operating_system_linux::Effect::run(
      alongside(),
      {
        let Ok(prepared_command) =
          console_core_external_programs::command_for(env!("CARGO_BIN_EXE_controller-desktop"));
        prepared_command
      }
      .env("PATH", path)
      .env("CONSOLE_RAN", &ran_at)
      .env("XDG_RUNTIME_DIR", &here)
      .env(console_compositor::session::SIGNATURE, INSTANCE)
      .env("CONSOLE_PAD", pad)
      .env("CONSOLE_KEYS", keys)
      .env("CONSOLE_TOUCHPAD", touchpad)
      .stderr(Stdio::from(voice)),
    )?;
    let Ok(out) = wait_for(PUBLISHED, &was);

    match &out {
      Some(published) => run_shared(Device::grab(), published)?,
      None => {}
    }

    let running = Running {
      go,
      out,
      said_at,
      process: Some(process),
      ran_at,
      asked,
      _here: here,
    };
    let Ok(_) = running.reading();

    Ok(running)
  }

  fn reading(&self) -> Result<Outcome, Never> {
    let Ok(patience) = Schedule::of(PATIENCE);

    console_waiting::clock::LiveClock::run(until(patience, || {
      let Ok(said) = self.said();

      Ok(Ready::from(
        READS
          .iter()
          .all(|name| said.contains(&format!("reading the {name}"))),
      ))
    }))
  }

  pub fn ran(&self) -> Result<Vec<Vec<String>>, Failure> {
    let Ok(patience) = Schedule::of(PATIENCE);
    let Ok(_) = console_waiting::clock::LiveClock::run(until(patience, || {
      let answered = [&self.ran_at, &self.asked.at].into_iter().any(|at| {
        console_core_atomic_writes::LocalFiles::run(
          console_core_atomic_writes::filesystem::read_text(at),
        )
        .is_ok_and(|held| held.contains('\n'))
      });

      Ok(Ready::from(answered))
    }));

    self.commands()
  }

  pub fn events(&mut self, duration: Duration) -> Result<Vec<InputEvent>, Failure> {
    let out = match self.out.as_mut() {
      Some(out) => out,
      None => return Ok(Vec::new()),
    };

    run_shared(Device::nonblocking(), out)?;
    let mut every: Vec<InputEvent> = Vec::new();
    let mut failure = None;
    let Ok(window) = Schedule::asking_every(duration, Duration::from_millis(10));
    let Ok(_) = console_waiting::clock::LiveClock::run(until_handed(
      window,
      &mut (out, &mut every, &mut failure),
      |(out_2, every_2, fault_slot)| {
        match console_operating_system_linux::Effect::run(Device::read_events(), out_2) {
          Ok(arrived) => every_2.extend(
            arrived
              .into_iter()
              .filter(|event| event.kind != EventType::SYNCHRONIZATION),
          ),
          Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::WouldBlock) {
            ::core::cmp::Ordering::Equal => return Ok(Ready::NotYet),
            ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
              **fault_slot = Some(fault);

              return Ok(Ready::Yes);
            }
          },
        }

        Ok(Ready::NotYet)
      },
    ));

    match failure {
      Some(fault) => Err(Failure::from(fault)),
      None => Ok(every),
    }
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
        .filter(|event| event.kind == kind && event.code == code)
        .fold(0, |sum, event| sum.saturating_add(event.value)),
    )
  }

  pub fn commands(&self) -> Result<Vec<Vec<String>>, Failure> {
    let recorded = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(&self.ran_at),
    )?;
    let asked = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(&self.asked.at),
    )?;

    Ok(
      recorded
        .split_inclusive('\n')
        .chain(asked.split_inclusive('\n'))
        .filter_map(|line| line.strip_suffix('\n'))
        .filter(|line| !line.is_empty())
        .map(|line| line.split('\t').map(str::to_string).collect())
        .collect(),
    )
  }

  pub fn names(&self) -> Result<Vec<String>, Failure> {
    let ran = self.ran()?;

    Ok(
      ran
        .into_iter()
        .filter_map(|arguments| arguments.into_iter().next())
        .collect(),
    )
  }

  pub fn go(&mut self) -> Result<&mut LegionGo<Uinput, TestClock>, Never> {
    Ok(&mut self.go)
  }

  pub fn said(&self) -> Result<String, Never> {
    Ok(
      match console_core_atomic_writes::LocalFiles::run(
        console_core_atomic_writes::filesystem::read_text(&self.said_at),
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
  let _ = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::metadata("/etc/console-test-vm"),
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
