#![cfg_attr(
  dylint_lib = "explicit037_no_native_byte_order",
  expect(
    explicit037_no_native_byte_order,
    reason = "the Wayland socket protocol uses host byte order, and both peers run on this machine"
  )
)]

use console_core_atomic_writes::LocalFiles;
use std::error::Error;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use console_concurrency::for_each;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_night_light::NightShift;
use console_waiting::{Schedule, clock::LiveClock, until_some_handed_result};
use rustix::event::{PollFd, PollFlags, Timespec, poll};

type Failure = Box<dyn Error + Send + Sync>;
const LIMIT: Duration = Duration::from_secs(5);

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "each independent test captures the binary that the VM or Cargo supplied before starting children"
  )
)]
fn binary() -> Result<PathBuf, Never> {
  Ok(match std::env::var_os("CONSOLE_WARM_TEST_BINARY") {
    Some(installed) => PathBuf::from(installed),
    None => PathBuf::from(env!("CARGO_BIN_EXE_console-warm")),
  })
}

fn preference(home: &Path, value: &str) -> io::Result<()> {
  let Ok(setting) = console_night_light::at(home);
  LocalFiles::run(console_core_atomic_writes::whole_with_folders(
    &setting,
    value.as_bytes(),
  ))
  .map_err(io::Error::other)
}

fn daemon(binary: &Path, home: &Path) -> Result<Command, Never> {
  let mut command = Command::new(binary);
  command
    .arg("daemon")
    .env("HOME", home)
    .env("XDG_RUNTIME_DIR", home)
    .env_remove("WAYLAND_SOCKET")
    .env_remove("WAYLAND_DISPLAY");

  Ok(command)
}

#[test]
fn validates_options_and_skips_wayland_when_ordinary_is_selected() -> Result<(), Failure> {
  let home = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("night-light-ordinary"),
  )?;
  preference(&home, "ordinary\n")?;

  let Ok(executable) = binary();
  let Ok(mut ordinary) = daemon(&executable, &home);
  let status = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    &mut ordinary,
  )?;
  assert!(status.success());
  let Ok(mut invalid_run) = daemon(&executable, &home);
  let invalid = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    invalid_run.args(["--temperature", "bad"]),
  )?;
  let complaint = String::from_utf8(invalid.stderr)?;
  assert!(!invalid.status.success());
  assert!(complaint.contains("--temperature expects"));

  Ok(())
}

#[derive(Clone, Copy)]
enum Control {
  Available,
  Busy,
}

#[test]
fn manages_output_hotplug_and_reports_an_existing_ctm_owner() -> Result<(), Failure> {
  let Ok(cores) = console_operating_system_linux::Effect::run(
    console_operating_system_linux::cpu::cores(),
    &mut console_operating_system_linux::cpu::LocalTopology,
  );
  let Ok(executable) = binary();
  let results = for_each(cores, &[Control::Available, Control::Busy], |control| {
    exercise(&executable, *control)
  })?;

  for result in results {
    result?;
  }

  Ok(())
}

struct Running(Child);

impl Drop for Running {
  fn drop(&mut self) {
    let _exited = self.0.kill();
    let _collected = console_program_lifetime::Children::wait(
      &mut console_program_lifetime::LocalChildren,
      &mut self.0,
    );
  }
}

struct Wire(UnixStream);

struct Global {
  name: u32,
  interface: &'static str,
  version: u32,
}

const MATRIX_MANAGER: Global = Global {
  name: 40,
  interface: "hyprland_ctm_control_manager_v1",
  version: 2,
};
const FIRST_OUTPUT: Global = Global {
  name: 41,
  interface: "wl_output",
  version: 3,
};
const NEXT_OUTPUT: Global = Global {
  name: 42,
  interface: "wl_output",
  version: 3,
};

impl Wire {
  fn send(&mut self, object: u32, opcode: u16, bytes: &[u8]) -> io::Result<()> {
    let length = u16::try_from(bytes.len().saturating_add(8)).map_err(io::Error::other)?;
    let tag = u32::from(length).saturating_mul(65_536) | u32::from(opcode);
    self.0.write_all(&object.to_ne_bytes())?;
    self.0.write_all(&tag.to_ne_bytes())?;
    self.0.write_all(bytes)
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "exercise sets the socket read timeout before handing the fixture a Wire"
    )
  )]
  #[cfg(test)]
  fn receive(&mut self, expected: (u32, u16)) -> Result<Vec<u8>, Failure> {
    let mut object = [0; 4];
    let mut tag = [0; 4];
    self.0.read_exact(&mut object)?;
    self.0.read_exact(&mut tag)?;
    let header = u32::from_ne_bytes(tag);
    let opcode = u16::try_from(header & 0xffff)?;
    assert_eq!((u32::from_ne_bytes(object), opcode), expected);
    let framed = u16::try_from(header.saturating_div(65_536))?;
    let length = framed.checked_sub(8).ok_or("short Wayland message")?;
    let Ok(bytes) = index(u32::from(length));
    #[cfg_attr(
      dylint_lib = "explicit088_no_arriving_length",
      expect(
        explicit088_no_arriving_length,
        reason = "the Wayland frame length is a 16-bit field, so this read requests at most 65527 bytes"
      )
    )]
    let mut payload = vec![0; bytes];
    self.0.read_exact(&mut payload)?;

    Ok(payload)
  }

  fn announce(&mut self, registry: u32, global: &Global) -> Result<(), Failure> {
    let Ok(text_bytes) = fitted::<_, u32>(global.interface.len());
    let length = text_bytes.saturating_add(1);
    let mut payload = Vec::new();
    payload.extend_from_slice(&global.name.to_ne_bytes());
    payload.extend_from_slice(&length.to_ne_bytes());
    payload.extend_from_slice(global.interface.as_bytes());
    let Ok(aligned) = index(8_u32.saturating_add(length.next_multiple_of(4)));
    #[cfg_attr(
      dylint_lib = "explicit088_no_arriving_length",
      expect(
        explicit088_no_arriving_length,
        reason = "Global is private to this fixture and every interface name is a literal in one of its three declarations"
      )
    )]
    payload.resize(aligned, 0);
    payload.extend_from_slice(&global.version.to_ne_bytes());
    self.send(registry, 0, &payload)?;

    Ok(())
  }

  #[cfg(test)]
  fn bind(&mut self, registry: u32, global: &Global) -> Result<u32, Failure> {
    let data = self.receive((registry, 0))?;
    let mut args = data
      .as_chunks::<4>()
      .0
      .iter()
      .copied()
      .map(u32::from_ne_bytes);
    assert_eq!(args.next(), Some(global.name));

    let object = args.last().ok_or("binding omitted the client object ID")?;

    Ok(object)
  }

  fn client_id(&mut self, expected: (u32, u16)) -> Result<u32, Failure> {
    let data = self.receive(expected)?;
    let id = data.as_slice().try_into()?;

    Ok(u32::from_ne_bytes(id))
  }

  fn sync(&mut self) -> Result<(), Failure> {
    let callback = self.client_id((1, 0))?;
    self.send(callback, 0, &0_u32.to_ne_bytes())?;
    self.send(1, 1, &callback.to_ne_bytes())?;

    Ok(())
  }

  #[cfg(test)]
  fn matrix(&mut self, manager: u32, outputs: &[u32]) -> Result<(), Failure> {
    for output in outputs {
      let data = self.receive((manager, 0))?;
      let matrix: [[u8; 4]; 10] = data.as_chunks::<4>().0.try_into()?;
      assert_eq!(data.len(), 40);
      let [target, red, rg, rb, gr, green, gb, br, bg, blue] = matrix.map(u32::from_ne_bytes);
      assert_eq!(target, *output);
      assert_eq!([rg, rb, gr, gb, br, bg], [0; 6]);
      assert_eq!(red, 128);
      assert!((81..95).contains(&green) && (46..63).contains(&blue));
    }

    let commit = self.receive((manager, 1))?;
    assert!(commit.is_empty());

    Ok(())
  }
}

#[cfg(test)]
fn exercise(binary_path: &Path, control: Control) -> Result<(), Failure> {
  let (label, setting) = match control {
    Control::Available => ("night-light-available", NightShift::On),
    Control::Busy => ("night-light-busy", NightShift::Scheduled),
  };
  let home = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh(label),
  )?;
  let Ok(written) = setting.written();
  preference(&home, written)?;
  let listener = UnixListener::bind(home.join("wayland-warm"))?;
  listener.set_nonblocking(true)?;
  let Ok(mut command) = daemon(binary_path, &home);
  let spawned = command
    .args(["--gamma", "50"])
    .env("WAYLAND_DISPLAY", "wayland-warm")
    .stderr(Stdio::piped())
    .spawn()?;
  let mut child = Running(spawned);
  let mut ready = [PollFd::new(&listener, PollFlags::IN)];
  let can_accept = poll(
    &mut ready,
    Some(&Timespec {
      tv_sec: 5,
      tv_nsec: 0,
    }),
  )
  .map(|count| count == 1)?;
  assert!(can_accept);
  let (stream, _) = listener.accept()?;
  stream.set_read_timeout(Some(LIMIT))?;
  stream.set_write_timeout(Some(LIMIT))?;
  let mut wire = Wire(stream);
  let display_objects = handshake(&mut wire, control)?;

  match control {
    Control::Available => hotplug(&mut wire, display_objects),
    Control::Busy => refused(&mut child.0),
  }
}

struct DisplayObjects {
  registry: u32,
  manager: u32,
  first: u32,
}

fn handshake(wire: &mut Wire, control: Control) -> Result<DisplayObjects, Failure> {
  let registry = wire.client_id((1, 1))?;
  wire.announce(registry, &MATRIX_MANAGER)?;
  wire.announce(registry, &FIRST_OUTPUT)?;
  wire.sync()?;
  let manager = wire.bind(registry, &MATRIX_MANAGER)?;
  let first = wire.bind(registry, &FIRST_OUTPUT)?;

  match control {
    Control::Available => {}
    Control::Busy => wire.send(manager, 0, &[])?,
  }

  wire.sync()?;

  Ok(DisplayObjects {
    registry,
    manager,
    first,
  })
}

#[cfg(test)]
fn hotplug(
  wire: &mut Wire,
  DisplayObjects {
    registry,
    manager,
    first,
  }: DisplayObjects,
) -> Result<(), Failure> {
  wire.matrix(manager, &[first])?;
  wire.sync()?;
  wire.announce(registry, &NEXT_OUTPUT)?;
  let second = wire.bind(registry, &NEXT_OUTPUT)?;
  wire.matrix(manager, &[first, second])?;
  wire.send(registry, 1, &FIRST_OUTPUT.name.to_ne_bytes())?;
  let released = wire.receive((first, 0))?;
  assert!(released.is_empty());
  wire.matrix(manager, &[second])
}

#[cfg(test)]
fn refused(child: &mut Child) -> Result<(), Failure> {
  let Ok(schedule) = Schedule::of(LIMIT);
  let Ok(mut clock) = LiveClock::started();
  let ended = console_waiting::Effect::run(
    until_some_handed_result(schedule, child, Child::try_wait),
    &mut clock,
  )?;
  let status = ended.ok_or("console-warm did not exit after CTM was blocked")?;
  let mut stderr = String::new();
  let pipe = child
    .stderr
    .take()
    .ok_or("console-warm stderr was not captured")?;
  let mut report = pipe.take(16_384);
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the fixture waits for the only writer of this pipe to exit before reading its bounded diagnostic"
    )
  )]
  report.read_to_string(&mut stderr)?;
  assert!(
    !status.success() && stderr.contains("another client controls"),
    "{stderr}"
  );

  Ok(())
}
