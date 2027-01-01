
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply};
use std::error::Error;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_time::Duration;
use console_night_light_client::NightShift;
use console_operating_system::descriptor_wait::{self, LocalPolling, Wake};
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_operating_system::run_shared;
use console_operating_system::unix_datagram::{self, LocalDatagrams};
use console_operating_system::unix_stream::{self, LocalSocket};
use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_descriptors::{Conditions, WatchSource};
use console_operating_system_waiting::{Schedule, clock::LiveClock, until_some_handed_result};
use console_operating_system_workers::for_each;
use console_program_lifetime::{Detached, Effect, LocalChildren, let_go};

type Failure = Box<dyn Error + Send + Sync>;
const LIMIT: Duration = Duration::from_secs(5);

fn binary() -> Result<PathBuf, Never> {
  Ok(match std::env::var_os("CONSOLE_WARM_TEST_BINARY") {
    Some(installed) => PathBuf::from(installed),
    None => PathBuf::from(env!("CARGO_BIN_EXE_console-warm")),
  })
}

fn preference(home: &Path, value: &str) -> io::Result<()> {
  let Ok(setting) = console_night_light_client::at(home);
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    &setting,
    value.as_bytes(),
  ))
  .map_err(io::Error::other)
}

fn command(binary: &Path, home: &Path) -> Result<Command, Never> {
  let Ok(mut command) = console_device_external_programs::command_for(binary);
  command
    .env("HOME", home)
    .env_remove("XDG_CONFIG_HOME")
    .env("XDG_RUNTIME_DIR", home)
    .env_remove(console_compositor::native::CONTROL_ENV)
    .env_remove("NOTIFY_SOCKET")
    .env_remove("WAYLAND_SOCKET")
    .env_remove("WAYLAND_DISPLAY");

  Ok(command)
}

fn custom_home(label: &str, mode: NightShift) -> Result<PathBuf, Failure> {
  let home = configured_home(label, mode)?;
  let Ok(defaults) = console_device_preferences::under(&home);
  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &defaults,
    b"night-light-schedule=5500 1801 75 40 4 20:10 06:45\n",
  ))?;
  Ok(home)
}

#[test]
fn curve_uses_the_saved_schedule_including_partial_steps() -> Result<(), Failure> {
  let home = custom_home("night-light-curve", NightShift::Scheduled)?;
  let Ok(executable) = binary();
  let Ok(mut curve) = command(&executable, &home);
  let output = console_program_lifetime::capture_output().run(curve.arg("curve"))?;
  assert_eq!(output.status.code(), Some(0));
  let text = String::from_utf8(output.stdout)?;
  assert_eq!(
    text.matches("time = 20:10\n    temperature = 5500").count(),
    1
  );
  assert_eq!(text.matches("time = 20:14\n").count(), 1);
  assert_eq!(
    text.matches("time = 21:25\n    temperature = 1801").count(),
    1
  );
  assert_eq!(text.matches("time = 06:09\n").count(), 1);
  assert_eq!(
    text.matches("time = 06:45\n    temperature = 5500").count(),
    1
  );
  assert_eq!(text.matches("profile {").count(), 30);
  Ok(())
}

#[test]
fn validates_options_and_skips_wayland_when_ordinary_is_selected() -> Result<(), Failure> {
  let home = ordinary_home()?;
  let Ok(executable) = binary();

  let disabled = switched_on(&executable, &home)?;
  assert!(!disabled.status.success());
  assert!(disabled.stdout.is_empty());
  assert!(disabled.stderr.is_empty());

  let Ok(mut ordinary) = command(&executable, &home);
  let status = console_program_lifetime::wait_for_exit().run(ordinary.arg("daemon"))?;
  assert!(status.success());

  let (invalid, complaint) = invalid_temperature(&executable, &home)?;
  assert!(!invalid.success());
  assert!(complaint.contains("--temperature expects"));

  let enabled = enable(&executable, &home)?;
  assert!(enabled.status.success());
  assert!(enabled.stdout.is_empty());
  assert!(enabled.stderr.is_empty());

  Ok(())
}

fn ordinary_home() -> Result<PathBuf, Failure> {
  let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("night-light-ordinary"),
  )?;
  preference(&home, "ordinary\n")?;

  Ok(home)
}

fn switched_on(executable: &Path, home: &Path) -> io::Result<Output> {
  let Ok(mut condition) = command(executable, home);

  console_program_lifetime::capture_output().run(condition.arg("switched-on"))
}

fn invalid_temperature(
  executable: &Path,
  home: &Path,
) -> Result<(std::process::ExitStatus, String), Failure> {
  let Ok(mut invalid_run) = command(executable, home);
  let invalid = console_program_lifetime::capture_output().run(invalid_run.args([
    "daemon",
    "--temperature",
    "bad",
  ]))?;
  let complaint = String::from_utf8(invalid.stderr)?;

  Ok((invalid.status, complaint))
}

fn enable(executable: &Path, home: &Path) -> Result<Output, Failure> {
  let Ok(written) = NightShift::On.written();
  preference(home, written)?;

  switched_on(executable, home).map_err(Failure::from)
}

#[derive(Clone, Copy)]
enum Control {
  Available,
  Busy,
}

#[test]
fn manages_output_hotplug_and_reports_an_existing_ctm_owner() -> Result<(), Failure> {
  let Ok(cores) = SystemProcessorBudget::run(cores());
  let Ok(executable) = binary();
  let results = cores.run(for_each(&[Control::Available, Control::Busy], |control| {
    exercise(&executable, *control)
  }))?;

  for result in results {
    result?;
  }

  Ok(())
}

struct Running(Detached);

impl Drop for Running {
  fn drop(&mut self) {
    let _exited = LocalChildren::run(self.0.kill());
    let _collected = LocalChildren::run(self.0.wait());
  }
}

struct TestConnection(UnixStream);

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

impl TestConnection {
  fn send(&mut self, object: u32, opcode: u16, bytes: &[u8]) -> io::Result<()> {
    let length = u16::try_from(bytes.len().within_limits_add(8)).map_err(io::Error::other)?;
    let tag = u32::from(length).within_limits_multiply(65_536) | u32::from(opcode);
    self.0.write_all(&object.to_ne_bytes())?;
    self.0.write_all(&tag.to_ne_bytes())?;
    self.0.write_all(bytes)
  }

  fn read_frame_bytes(&mut self, bytes: &mut [u8]) -> io::Result<()> {
    self.0.read_exact(bytes)
  }

  #[cfg(test)]
  fn header(&mut self) -> Result<(u32, u16, u16), Failure> {
    let mut object = [0; 4];
    let mut tag = [0; 4];
    self.read_frame_bytes(&mut object)?;
    self.read_frame_bytes(&mut tag)?;
    let header = u32::from_ne_bytes(tag);
    let opcode = u16::try_from(header & 0xffff)?;
    let framed = u16::try_from(header.within_limits_divide(65_536))?;

    Ok((u32::from_ne_bytes(object), opcode, framed))
  }

  fn receive(&mut self, expected: (u32, u16)) -> Result<Vec<u8>, Failure> {
    let (object, opcode, framed) = self.header()?;

    ((object, opcode) == expected)
      .then_some(())
      .ok_or_else(|| format!("expected {expected:?}, received ({object}, {opcode})"))?;

    let length = framed.checked_sub(8).ok_or("short Wayland message")?;
    let Ok(bytes) = index(u32::from(length));
    let mut payload = vec![0; bytes];
    self.read_frame_bytes(&mut payload)?;

    Ok(payload)
  }

  fn announce(&mut self, registry: u32, global: &Global) -> Result<(), Failure> {
    let Ok(text_bytes) = fitted::<_, u32>(global.interface.len());
    let length = text_bytes.within_limits_add(1);
    let mut payload = Vec::new();
    payload.extend_from_slice(&global.name.to_ne_bytes());
    payload.extend_from_slice(&length.to_ne_bytes());
    payload.extend_from_slice(global.interface.as_bytes());
    let Ok(aligned) = index(8_u32.within_limits_add(length.next_multiple_of(4)));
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

    let object = args
      .next_back()
      .ok_or("binding omitted the client object ID")?;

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
      assert!((81..95).contains(&green));
      assert!((46..63).contains(&blue));
    }

    let commit = self.receive((manager, 1))?;
    assert!(commit.is_empty());

    Ok(())
  }
}

#[cfg(test)]
fn home_for(control: Control) -> Result<PathBuf, Failure> {
  let (label, setting) = match control {
    Control::Available => ("night-light-available", NightShift::On),
    Control::Busy => ("night-light-busy", NightShift::Scheduled),
  };
  configured_home(label, setting)
}

fn configured_home(label: &str, setting: NightShift) -> Result<PathBuf, Failure> {
  let home = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh(label),
  )?;
  let Ok(written) = setting.written();
  preference(&home, written)?;

  Ok(home)
}

fn listen(
  home: &Path,
) -> Result<(UnixDatagram, std::os::unix::net::UnixListener, PathBuf), Failure> {
  let readiness_path = home.join("notify");
  let readiness = LocalDatagrams::run(unix_datagram::bind(&readiness_path))?;
  readiness.set_nonblocking(true)?;
  let listener = LocalSocket::run(unix_stream::bind(home.join("wayland-warm")))?;
  listener.set_nonblocking(true)?;

  Ok((readiness, listener, readiness_path))
}

fn start_daemon(
  binary_path: &Path,
  home: &Path,
  readiness_path: &Path,
  control: Option<&Path>,
) -> Result<Running, Failure> {
  let Ok(mut daemon) = command(binary_path, home);

  match control {
    Some(at) => {
      daemon.env(console_compositor::native::CONTROL_ENV, at);
    }
    None => {}
  }

  daemon
    .args(["daemon", "--gamma", "50"])
    .env("WAYLAND_DISPLAY", "wayland-warm")
    .env("NOTIFY_SOCKET", readiness_path)
    .stderr(Stdio::piped());
  let spawned = let_go().run(&mut daemon)?;

  Ok(Running(spawned))
}

fn accept_client(listener: &std::os::unix::net::UnixListener) -> Result<UnixStream, Failure> {
  let mut pending = [WatchSource::from((listener, Conditions::READABLE))];
  let can_accept = descriptor_wait::wait(&mut pending, Some(LIMIT)).run(&mut LocalPolling)?;

  (can_accept == Wake::Ready)
    .then_some(())
    .ok_or("Wayland client did not connect")?;

  let (stream, _) = LocalSocket::run(unix_stream::accept(listener))?;
  stream.set_read_timeout(Some(LIMIT))?;
  stream.set_write_timeout(Some(LIMIT))?;

  Ok(stream)
}

fn busy_refused(child: &mut Running, readiness: &UnixDatagram) -> Result<(), Failure> {
  refused(&mut child.0)?;

  still_waiting(readiness)
}

fn finish(
  control: Control,
  wire: &mut TestConnection,
  display_objects: DisplayObjects,
  readiness: &UnixDatagram,
  child: &mut Running,
) -> Result<(), Failure> {
  match control {
    Control::Available => hotplug(wire, display_objects, readiness),
    Control::Busy => busy_refused(child, readiness),
  }
}

fn exercise(binary_path: &Path, control: Control) -> Result<(), Failure> {
  let home = home_for(control)?;
  let (readiness, listener, readiness_path) = listen(&home)?;
  let mut child = start_daemon(binary_path, &home, &readiness_path, None)?;
  let stream = accept_client(&listener)?;
  let mut wire = TestConnection(stream);
  let display_objects = handshake(&mut wire, control)?;

  finish(control, &mut wire, display_objects, &readiness, &mut child)
}

#[test]
fn a_missing_native_reply_retries_the_same_gains_before_reporting_ready() -> Result<(), Failure> {
  let Ok(executable) = binary();
  let home = custom_home("night-light-native", NightShift::On)?;
  let (readiness, listener, readiness_path) = listen(&home)?;
  let at = home.join("control");
  let socket = native_socket(&at)?;
  let _child = start_daemon(&executable, &home, &readiness_path, Some(&at))?;
  let stream = accept_client(&listener)?;

  confirm_retry(TestConnection(stream), &socket, &readiness)
}

fn native_socket(at: &Path) -> io::Result<UnixDatagram> {
  let socket = LocalDatagrams::run(unix_datagram::bind(at))?;
  socket.set_read_timeout(Some(LIMIT))?;
  socket.set_write_timeout(Some(LIMIT))?;

  Ok(socket)
}

fn native_handshake(wire: &mut TestConnection) -> Result<(), Failure> {
  let registry = wire.client_id((1, 1))?;
  wire.announce(registry, &FIRST_OUTPUT)?;
  wire.sync()?;
  let _first = wire.bind(registry, &FIRST_OUTPUT)?;
  wire.sync()
}

#[cfg(test)]
fn confirm_retry(
  mut wire: TestConnection,
  socket: &UnixDatagram,
  readiness: &UnixDatagram,
) -> Result<(), Failure> {
  native_handshake(&mut wire)?;
  let mut first = [0; 256];
  let _unanswered = run_shared(unix_datagram::receive_from(&mut first), socket)?;
  let mut retry = [0; 256];
  let (_, peer) = run_shared(unix_datagram::receive_from(&mut retry), socket)?;
  let expected = br#"{"version":1,"request":{"action":"set_color_gains","gains":[128,63,0]}}"#;
  assert_eq!(first.first_chunk(), Some(expected));
  assert_eq!(first, retry);
  still_waiting(readiness)?;
  acknowledge_gains(&mut wire, socket, &peer)?;
  readiness_byte(readiness)
}

fn acknowledge_gains(
  wire: &mut TestConnection,
  socket: &UnixDatagram,
  peer: &std::os::unix::net::SocketAddr,
) -> Result<(), Failure> {
  let applied = br#"{"version":1,"reply":{"status":"applied"}}"#;
  run_shared(unix_datagram::send_to_address(applied, peer), socket)?;
  wire.sync()
}

struct DisplayObjects {
  registry: u32,
  manager: u32,
  first: u32,
}

fn announced(wire: &mut TestConnection) -> Result<u32, Failure> {
  let registry = wire.client_id((1, 1))?;
  wire.announce(registry, &MATRIX_MANAGER)?;
  wire.announce(registry, &FIRST_OUTPUT)?;
  wire.sync()?;

  Ok(registry)
}

fn bound(wire: &mut TestConnection, registry: u32) -> Result<(u32, u32), Failure> {
  let manager = wire.bind(registry, &MATRIX_MANAGER)?;
  let first = wire.bind(registry, &FIRST_OUTPUT)?;

  Ok((manager, first))
}

fn block_if_busy(
  wire: &mut TestConnection,
  manager: u32,
  control: Control,
) -> Result<(), Failure> {
  match control {
    Control::Available => Ok(()),
    Control::Busy => {
      wire.send(manager, 0, &[])?;

      Ok(())
    }
  }
}

fn handshake(wire: &mut TestConnection, control: Control) -> Result<DisplayObjects, Failure> {
  let registry = announced(wire)?;
  let (manager, first) = bound(wire, registry)?;
  block_if_busy(wire, manager, control)?;
  wire.sync()?;

  Ok(DisplayObjects {
    registry,
    manager,
    first,
  })
}

#[cfg(test)]
fn still_waiting(readiness: &UnixDatagram) -> Result<(), Failure> {
  let blocked = notification(readiness, Duration::ZERO)?;

  (blocked == Wake::TimedOut)
    .then_some(())
    .ok_or_else(|| Failure::from("unexpected readiness notification"))
}

fn readiness_byte(readiness: &UnixDatagram) -> Result<(), Failure> {
  let ready = notification(readiness, LIMIT)?;

  (ready == Wake::Ready)
    .then_some(())
    .ok_or("missing readiness notification")?;

  let mut message = [0; 32];
  let received =
    console_operating_system::run_shared(unix_datagram::receive(&mut message), readiness)
      .and_then(|length| u32::try_from(length).map_err(io::Error::other))?;

  match (received, message.first_chunk::<7>()) {
    (7, Some(b"READY=1")) => Ok(()),
    _ => Err(Failure::from(format!(
      "invalid readiness notification of length {received}: {message:?}"
    ))),
  }
}

fn second_output(wire: &mut TestConnection, display: DisplayObjects) -> Result<(), Failure> {
  wire.announce(display.registry, &NEXT_OUTPUT)?;
  let second = wire.bind(display.registry, &NEXT_OUTPUT)?;
  wire.matrix(display.manager, &[display.first, second])?;
  withdraw_first(wire, &display)?;

  wire.matrix(display.manager, &[second])
}

fn withdraw_first(wire: &mut TestConnection, display: &DisplayObjects) -> Result<(), Failure> {
  wire.send(display.registry, 1, &FIRST_OUTPUT.name.to_ne_bytes())?;
  let released = wire.receive((display.first, 0))?;

  released
    .is_empty()
    .then_some(())
    .ok_or_else(|| Failure::from("output release carried a payload"))
}

fn hotplug(
  wire: &mut TestConnection,
  display: DisplayObjects,
  readiness: &UnixDatagram,
) -> Result<(), Failure> {
  wire.matrix(display.manager, &[display.first])?;
  still_waiting(readiness)?;
  wire.sync()?;
  readiness_byte(readiness)?;

  second_output(wire, display)
}

#[cfg(test)]
fn notification(socket: &UnixDatagram, within: Duration) -> io::Result<Wake> {
  let mut pending = [WatchSource::from((socket, Conditions::READABLE))];

  descriptor_wait::wait(&mut pending, Some(within)).run(&mut LocalPolling)
}

#[cfg(test)]
fn refused(child: &mut Detached) -> Result<(), Failure> {
  let Ok(schedule) = Schedule::of(LIMIT);
  let Ok(mut clock) = LiveClock::started();
  let ended = console_operating_system_waiting::Effect::run(
    until_some_handed_result(schedule, child, |running| {
      LocalChildren::run(running.try_wait())
    }),
    &mut clock,
  )?;
  let status = ended.ok_or("console-warm did not exit after CTM was blocked")?;
  let mut stderr = String::new();
  let Ok(stderr_pipe) = child.take_stderr();
  let pipe = stderr_pipe.ok_or("console-warm stderr was not captured")?;
  let mut report = pipe.take(16_384);
  report.read_to_string(&mut stderr)?;
  assert!(!status.success(), "{stderr}");
  assert!(stderr.contains("another client controls"), "{stderr}");

  Ok(())
}
