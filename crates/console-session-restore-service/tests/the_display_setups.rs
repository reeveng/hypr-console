//! Exercise the commands and the default watcher over the compositor socket.
//! The fixture finishes its last reply before its client is stopped.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::Duration;
use std::error::Error;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::thread;

use console_compositor::socket::{self, Socket};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_operating_system::unix_stream::{self, LocalSocket};
use console_program_lifetime::{Detached, Effect, LocalChildren, let_go};
use console_operating_system_waiting::{Schedule, clock::LiveClock};
use serde_json::{Value, json};

const SIGNATURE: &str = "display-test";
const SAVED_POSITION: i64 = -1920;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
  Extended,
  Mirrored,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Display {
  connector: &'static str,
  id: i64,
  x: i64,
  layout: Layout,
}

struct Desktop {
  external: Option<Display>,
  workspace_output: &'static str,
  applied: Vec<String>,
  client_reads: u32,
  clients: &'static str,
}

struct Monitor {
  display: Display,
  serial: &'static str,
  active: i64,
}

impl Monitor {
  fn json(self) -> Result<Value, Never> {
    let Display {
      connector,
      id,
      x,
      layout,
    } = self.display;
    let (mirror, workspace, name) = match layout {
      Layout::Extended => ("none", self.active, self.active.to_string()),
      Layout::Mirrored => ("0", -1, String::new()),
    };

    Ok(json!({
      "name": connector, "id": id, "make": "Fixture", "model": "Display",
      "serial": self.serial, "width": 1920, "height": 1080, "refreshRate": 60,
      "x": x, "y": 0, "scale": 1, "transform": 0, "mirrorOf": mirror,
      "activeWorkspace": { "id": workspace, "name": name },
      "focused": connector == "eDP-1"
    }))
  }
}

impl Desktop {
  fn reply(&mut self, question: &str) -> Result<String, Never> {
    match question {
      "j/monitors all" => self.monitors(),
      "j/workspaces" => Ok(
        json!([
          { "id": 2, "name": "2", "monitor": "eDP-1", "windows": 0 },
          { "id": 7, "name": "7", "monitor": self.workspace_output, "windows": 1 }
        ])
        .to_string(),
      ),
      "j/clients" => {
        self.client_reads = self.client_reads.within_limits_add(1);
        Ok(self.clients.to_owned())
      }
      "/dispatch hl.dsp.exit()" => {
        self.applied.push(question.to_owned());
        Ok("ok".to_owned())
      }
      message => self.eval(message),
    }
  }

  fn eval(&mut self, message: &str) -> Result<String, Never> {
    match message.split_once(' ') {
      Some(("/eval", script)) => {
        let Ok(()) = self.apply(script);
        self.applied.push(message.to_owned());
        Ok("ok".to_owned())
      }
      Some((_, _)) | None => Ok(format!("error: unexpected request {message}")),
    }
  }

  fn monitors(&self) -> Result<String, Never> {
    let Ok(panel) = (Monitor {
      display: Display {
        connector: "eDP-1",
        id: 0,
        x: 0,
        layout: Layout::Extended,
      },
      serial: "panel",
      active: 2,
    })
    .json();
    let mut monitors = vec![panel];

    match self.external {
      Some(display) => {
        let active = match self.workspace_output.cmp(display.connector) {
          std::cmp::Ordering::Equal => 7,
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => 4,
        };
        let Ok(dock) = (Monitor {
          display,
          serial: "external",
          active,
        })
        .json();
        monitors.push(dock);
      }
      None => {}
    }

    Ok(json!(monitors).to_string())
  }

  fn apply_monitor(&mut self, script: &str) -> Result<(), Never> {
    match (&mut self.external, script.contains("hl.monitor(")) {
      (Some(display), true) => match (
        script.contains(r#"mirror = "eDP-1""#),
        script.contains(r#"mirror = """#),
      ) {
        (true, true | false) => {
          display.layout = Layout::Mirrored;
          self.workspace_output = "eDP-1";
        }
        (false, true) => {
          display.layout = Layout::Extended;
          display.x = SAVED_POSITION;
        }
        (false, false) => {}
      },
      (Some(_), false) | (None, true | false) => {}
    }

    Ok(())
  }

  fn apply(&mut self, script: &str) -> Result<(), Never> {
    let Ok(()) = self.apply_monitor(script);

    match (self.external, script.contains("hl.dsp.workspace.move(")) {
      (Some(display), true) => self.workspace_output = display.connector,
      (Some(_), false) | (None, true | false) => {}
    }

    Ok(())
  }
}

fn serve(
  listener: &UnixListener,
  desktop: &Mutex<Desktop>,
  stop: &Receiver<()>,
) -> io::Result<()> {
  let delay = Duration::from_millis(10);

  iterate((), |()| {
    Ok(match stop.recv_timeout(delay) {
      Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => Step::Halt(Ok(())),
      Err(mpsc::RecvTimeoutError::Timeout) => {
        let Ok(next) = serve_next(listener, desktop);

        next
      }
    })
  })
  .map_err(io::Error::other)?
}

fn serve_next(
  listener: &UnixListener,
  desktop: &Mutex<Desktop>,
) -> Result<Step<(), io::Result<()>>, Never> {
  Ok(match answer_next(listener, desktop) {
    Ok(()) => Step::Again(()),
    Err(fault) => Step::Halt(Err(fault)),
  })
}

fn answer_next(listener: &UnixListener, desktop: &Mutex<Desktop>) -> io::Result<()> {
  match LocalSocket::run(unix_stream::accept(listener)) {
    Ok((mut connection, _)) => reply(&mut connection, desktop),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
      std::cmp::Ordering::Equal => Ok(()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

fn listen(instance: &Path) -> io::Result<UnixListener> {
  let listener = LocalSocket::run(unix_stream::bind(instance.join(Socket::Requests)))?;
  LocalSocket::run(unix_stream::listener_mode(
    &listener,
    unix_stream::Mode::Nonblocking,
  ))?;

  Ok(listener)
}

fn reply(connection: &mut UnixStream, desktop: &Mutex<Desktop>) -> io::Result<()> {
  use console_operating_system::unix_stream::{SystemMonotonicClock, Within};

  let timed = SystemMonotonicClock::run(Within::new(connection, Duration::from_secs(1)))?;
  let mut request = BufReader::with_capacity(4096, timed);
  let packet = request.fill_buf()?;
  let message = std::str::from_utf8(packet).map_err(io::Error::other)?;
  let response = {
    let mut locked_desktop = lock_desktop(desktop)?;
    let Ok(answer) = locked_desktop.reply(message);
    answer
  };

  request.into_inner().write_all(response.as_bytes())
}

fn resume_command(at: &Path) -> Result<Command, Never> {
  let Ok(mut command) =
    console_device_external_programs::command_for(env!("CARGO_BIN_EXE_console-resume"));
  let Ok(()) = console_device_locations::set_home(&mut command, at);
  command
    .env("CONSOLE_RESUME_PATH", at.join("sessions"))
    .env("XDG_CONFIG_HOME", at.join("config"))
    .env("XDG_RUNTIME_DIR", at)
    .env(console_compositor::session::SIGNATURE, SIGNATURE);

  Ok(command)
}

struct Watching(Detached);

impl Drop for Watching {
  fn drop(&mut self) {
    match LocalChildren::run(self.0.kill()) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("stopping the display watcher: {fault}");
      }
    }

    match LocalChildren::run(self.0.wait()) {
      Ok(_status) => {}
      Err(fault) => {
        console_core_logging::warn!("reaping the display watcher: {fault}");
      }
    }
  }
}

fn wait_for<T>(
  missing: &'static str,
  mut probe: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<T> {
  let Ok(patience) = Schedule::asking_every(Duration::from_secs(8), Duration::from_millis(20));
  let Ok(mut clock) = LiveClock::started();
  let found = console_operating_system_waiting::Effect::run(
    console_operating_system_waiting::until_some_handed_result(patience, &mut probe, |ask| ask()),
    &mut clock,
  )?;

  found.ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, missing))
}

fn eventually(ready: impl Fn() -> bool) -> io::Result<()> {
  wait_for("the display setup did not settle", || {
    Ok(ready().then_some(()))
  })
}

fn lock_desktop(desktop: &Mutex<Desktop>) -> io::Result<MutexGuard<'_, Desktop>> {
  wait_for("the fixture desktop stayed locked", || {
    match desktop.try_lock() {
      Ok(locked) => Ok(Some(locked)),
      Err(TryLockError::WouldBlock) => Ok(None),
      Err(TryLockError::Poisoned(_)) => Err(io::Error::other("desktop lock poisoned")),
    }
  })
}

#[cfg(test)]
fn checkpoint_displays_and_windows(at: &Path, desktop: &Mutex<Desktop>) -> io::Result<()> {
  let Ok(mut simulated) = resume_command(at);
  let said = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    simulated.args(["checkpoint", "--simulate", "ending"]),
  )?;
  assert!(said.status.success(), "{said:?}");
  let setups = at.join("sessions/ending/os.json");
  assert!(
    matches!(console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(&setups)), Err(fault) if fault.kind() == io::ErrorKind::NotFound)
  );

  let Ok(mut checkpoint) = resume_command(at);
  let saved = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    checkpoint
      .args(["checkpoint", "ending"])
      .env_remove("DBUS_SESSION_BUS_ADDRESS"),
  )?;
  assert!(saved.status.success(), "{saved:?}");
  let profiles = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(&setups),
  )?;
  let currents = lock_desktop(desktop)?;
  let configuration: Value = serde_json::from_slice(&profiles)?;
  assert_eq!(
    configuration.get("compositor").and_then(Value::as_str),
    Some("hyprland")
  );
  assert_eq!(
    configuration.get("version").and_then(Value::as_u64),
    Some(4)
  );
  assert_eq!(currents.client_reads, 1);
  drop(currents);

  // A locked setup still leaves a valid, older backup on disk.
  use console_operating_system_atomic_writes::{LocalFiles, filesystem, open_lock_file, run_shared};
  let guard = LocalFiles::run(open_lock_file(&at.join("sessions/ending/setups.lock")))?;
  run_shared(filesystem::try_lock(), &guard).map_err(io::Error::from)?;
  let Ok(mut retry) = resume_command(at);
  let failed = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    retry
      .args(["checkpoint", "ending"])
      .env_remove("DBUS_SESSION_BUS_ADDRESS"),
  )?;
  assert!(!failed.status.success(), "{failed:?}");
  assert!(String::from_utf8_lossy(&failed.stderr).contains("could not save the OS settings"));
  assert_eq!(LocalFiles::run(filesystem::read(&setups))?, profiles);

  Ok(())
}

#[cfg(test)]
fn recall_from_a_different_connector(at: &Path, desktop: &Mutex<Desktop>) -> io::Result<()> {
  let Ok(mut save) = resume_command(at);
  let saved = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    save.arg("save"),
  )?;
  assert!(saved.status.success(), "{saved:?}");

  {
    let mut current = lock_desktop(desktop)?;
    current.external = Some(Display {
      connector: "DP-3",
      id: 9,
      x: 1920,
      layout: Layout::Extended,
    });
    current.workspace_output = "eDP-1";
  }

  let Ok(mut recall) = resume_command(at);
  let recalled = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    recall.arg("recall"),
  )?;
  assert!(recalled.status.success(), "{recalled:?}");

  {
    let mut current = lock_desktop(desktop)?;
    assert_eq!(current.workspace_output, "DP-3");
    assert!(current.applied.iter().any(|script| {
      [r#"output = "DP-3""#, r#"position = "-1920x0""#]
        .into_iter()
        .all(|needle| script.contains(needle))
    }));
    assert!(
      current
        .applied
        .iter()
        .any(|script| { script.contains(r#"workspace = "7", monitor = "DP-3""#) })
    );
    current.external = None;
    current.workspace_output = "eDP-1";
    current.applied.clear();
  }

  Ok(())
}

fn prepare_legacy_layout(at: &Path) -> io::Result<()> {
  use console_operating_system_atomic_writes::{LocalFiles, filesystem, whole};
  use console_session_restore::session::configuration::{Backend, Configuration};

  let session = at.join("sessions/default");
  let current = session.join("os.json");
  let saved = LocalFiles::run(filesystem::read_text(&current))?;
  let document: Value = serde_json::from_str(&saved)?;
  let layouts = document.get("displays").ok_or(io::ErrorKind::InvalidData)?;
  let bytes = serde_json::to_vec(layouts)?;
  LocalFiles::run(whole(&session.join("setups.json"), &bytes)).map_err(io::Error::other)?;
  LocalFiles::run(filesystem::remove_file(current))?;

  let imported =
    Configuration::from_defaults(Backend::Console, &console_device_preferences::Profile::default())?;
  let merged =
    LocalFiles::run(imported.with_local_displays(&session)).map_err(io::Error::other)?;
  let encoded = merged.encoded()?;
  let carried: Value = serde_json::from_str(&encoded)?;
  assert_eq!(carried.get("displays"), Some(layouts));
  assert_eq!(merged.compositor, Backend::Console);
  Ok(())
}

fn start_watcher(at: &Path) -> io::Result<Watching> {
  let Ok(mut resume) = resume_command(at);
  resume
    .args(["default", "--save-interval", "1"])
    .stdout(Stdio::null());
  let child = let_go().run(&mut resume)?;

  Ok(Watching(child))
}

fn save_before_pause(at: &Path, settings: &Path) -> io::Result<()> {
  use console_operating_system_atomic_writes::{LocalFiles, filesystem, whole_with_folders};

  let defaults = at.join("config/console/defaults");
  save_fixture(
    &at.join("config/console/calculator/number-format"),
    b"CALC\x01S",
  )?;
  save_fixture(
    &at.join("config/console/color-theme"),
    b"Forest\ntext=abcdef\n",
  )?;
  save_fixture(
    &at.join(".config/console/buttons.toml"),
    b"[jobs]\nmenu=''\n'app.unshared.menu'='a'\n",
  )?;
  let Ok(state) = console_device_preferences::setup::state(at);
  LocalFiles::run(whole_with_folders(
    &state.join("choices.json"),
    br#"{"gtk":false,"zram":true,"servo":true}"#,
  ))
  .map_err(io::Error::other)?;
  LocalFiles::run(whole_with_folders(
    &defaults,
    b"clock=12\nbooks-text-size=34\nlock-screen-idle-delay=never\nscreen-dim-idle-delay-on-battery=35\ndictation=th\nmeasuring=off\nprivate=unshared\n",
  ))
  .map_err(io::Error::other)?;
  let Ok(mut pause) = resume_command(at);
  let result = console_program_lifetime::capture_output().run(pause.arg("prepare-pause"))?;
  assert!(result.status.success(), "{result:?}");

  let saved = LocalFiles::run(filesystem::read_text(settings))?;
  assert!(saved.contains(r#""clock":"12""#));
  let snapshot: Value = serde_json::from_str(&saved)?;

  for (path, expected) in [
    ("/calculator", "scientific"),
    ("/theme", "Forest\ntext=abcdef\n"),
    ("/shortcuts/menu/0", ""),
    ("/preferences/idle/screen-dim-idle-delay-on-battery", "35"),
    ("/preferences/books/books-text-size", "34"),
    ("/preferences/idle/lock-screen-idle-delay", "never"),
    ("/preferences/keyboard/dictation", "th"),
    ("/preferences/applications/measuring", "off"),
  ] {
    assert_eq!(
      snapshot.pointer(path).and_then(Value::as_str),
      Some(expected),
      "{path}"
    );
  }

  assert_eq!(snapshot.pointer("/setup/gtk"), Some(&Value::Bool(false)));
  assert_eq!(snapshot.pointer("/setup/zram"), Some(&Value::Bool(true)));
  assert_eq!(snapshot.pointer("/setup/servo"), Some(&Value::Bool(true)));
  assert!(!saved.contains("unshared"));

  let previous = LocalFiles::run(filesystem::metadata(settings))?.modified()?;
  let Ok(mut again) = resume_command(at);
  let result = console_program_lifetime::capture_output().run(again.arg("prepare-pause"))?;
  assert!(result.status.success(), "{result:?}");
  assert_eq!(
    LocalFiles::run(filesystem::metadata(settings))?.modified()?,
    previous
  );

  LocalFiles::run(whole_with_folders(&defaults, b"clock=24\n")).map_err(io::Error::other)?;
  eventually(|| {
    LocalFiles::run(filesystem::read_text(settings))
      .is_ok_and(|text| text.contains(r#""clock":"24""#))
  })
}

fn watch_from_an_undocked_login(setups: &Path, desktop: &Mutex<Desktop>) -> io::Result<()> {
  eventually(|| {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(setups),
    )
    .is_ok_and(|bytes| {
      serde_json::from_slice::<Value>(&bytes).is_ok_and(|config| {
        config
          .get("displays")
          .and_then(Value::as_array)
          .map(Vec::len)
          == Some(2)
      })
    })
  })?;

  {
    let mut current = lock_desktop(desktop)?;
    current.external = Some(Display {
      connector: "DP-3",
      id: 9,
      x: 1920,
      layout: Layout::Mirrored,
    });
  }

  eventually(|| {
    desktop.try_lock().is_ok_and(|current| {
      (current.external, current.workspace_output)
        == (
          Some(Display {
            connector: "DP-3",
            id: 9,
            x: SAVED_POSITION,
            layout: Layout::Extended,
          }),
          "DP-3",
        )
    })
  })
}

fn wait_for_edit_lock(at: &Path) -> io::Result<fs::File> {
  let editing = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::open_lock_file(&at.join("console-display.lock")),
  )?;

  wait_for("the fixture could not obtain the display lock", || {
    match console_core_state_machine::portable::Effect::run(
      console_operating_system_atomic_writes::filesystem::try_lock(),
      &mut &editing,
    ) {
      Ok(()) => Ok(Some(())),
      Err(fs::TryLockError::WouldBlock) => Ok(None),
      Err(fs::TryLockError::Error(fault)) => Err(fault),
    }
  })?;

  Ok(editing)
}

fn mirror_display(desktop: &Mutex<Desktop>) -> io::Result<u32> {
  let mut current = lock_desktop(desktop)?;
  let display = current
    .external
    .as_mut()
    .ok_or_else(|| io::Error::other("display is missing"))?;
  display.layout = Layout::Mirrored;
  current.workspace_output = "eDP-1";
  Ok(current.client_reads)
}

#[cfg(test)]
fn persist_an_edit_after_unlocking(
  instance: &Path,
  setups: &Path,
  desktop: &Mutex<Desktop>,
) -> io::Result<()> {
  let editing = wait_for_edit_lock(instance)?;
  let reads = mirror_display(desktop)?;

  eventually(|| {
    desktop
      .try_lock()
      .is_ok_and(|current| current.client_reads >= reads.within_limits_add(2))
  })?;
  let locked_setup = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(setups),
  )?;
  assert!(!locked_setup.contains(r#""mirror":{"#));
  drop(editing);

  recall_mirrored_display(setups, desktop)
}

fn recall_mirrored_display(setups: &Path, desktop: &Mutex<Desktop>) -> io::Result<()> {
  eventually(|| {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(setups),
    )
    .is_ok_and(|text| text.contains(r#""mirror":{"#))
  })?;

  {
    let mut current = lock_desktop(desktop)?;
    current.external = Some(Display {
      connector: "DP-4",
      id: 8,
      x: 1920,
      layout: Layout::Extended,
    });
    current.workspace_output = "DP-4";
  }

  eventually(|| {
    desktop.try_lock().is_ok_and(|current| {
      matches!(
        (current.external, current.workspace_output),
        (
          Some(Display {
            layout: Layout::Mirrored,
            ..
          }),
          "eDP-1"
        )
      )
    })
  })
}

fn in_session(
  name: &str,
  check: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), Box<dyn Error>> {
  let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh(name),
  )?;
  let at = root.join("run");
  console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::create_private(&at),
  )?;
  let instance = socket::instance_directory(&at, SIGNATURE)?;
  let checked = check(&at, &instance);
  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_folder_tree(root),
  )?;
  checked?;

  Ok(())
}

fn with_compositor(
  instance: &Path,
  desktop: &Mutex<Desktop>,
  exercise: impl FnOnce() -> io::Result<(Watching, io::Result<()>)>,
) -> io::Result<()> {
  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::create_folders(instance),
  )?;
  let listener = listen(instance)?;

  run_fixture(&listener, desktop, exercise)
}

fn run_fixture(
  listener: &UnixListener,
  desktop: &Mutex<Desktop>,
  exercise: impl FnOnce() -> io::Result<(Watching, io::Result<()>)>,
) -> io::Result<()> {
  thread::scope(|scope| {
    let (send, stop) = mpsc::sync_channel(0);
    let server = scope.spawn(move || serve(listener, desktop, &stop));
    let outcome = exercise();
    drop(send);
    eventually(|| server.is_finished())?;
    let served = console_program_lifetime::threads::join_scoped(server)
      .map_err(|fault| io::Error::other(fault.to_string()))?;
    served?;
    let (watcher, checked) = outcome?;
    drop(watcher);

    checked
  })
}

#[test]
fn native_recall_configures_the_live_output_and_checks_the_rounded_scale()
-> Result<(), Box<dyn Error>> {
  use console_operating_system::run_shared;
  use console_operating_system::unix_datagram::{self, LocalDatagrams, Timeouts};

  in_session("resume-native", |at, _| {
    save_fixture(
      &at.join("sessions/default/setups.json"),
      br#"[{"screens":[{
        "display":{"make":"","model":"","serial":"","connector":"card2:eDP-1"},
        "geometry":{"mode":[1920,1080],"refresh":59.94,"position":[-120,20],
                    "scale":1.247,"transform":1,"mirror":null},
        "active":null,"focused":true
      }],"workspaces":{}}]"#,
    )?;
    let control = at.join("desktop.control");
    let socket = LocalDatagrams::run(unix_datagram::bind(&control))?;
    let limits = Timeouts {
      receive: Duration::from_secs(2),
      send: Duration::from_secs(2),
    };
    run_shared(unix_datagram::timeouts(limits), &socket)?;

    thread::scope(|scope| {
      let server = scope.spawn(|| serve_native_recall(&socket));
      let Ok(mut command) = resume_command(at);
      command
        .env(console_compositor::native::CONTROL_ENV, control)
        .arg("recall");
      let result = console_program_lifetime::capture_output().run(&mut command)?;
      let served = console_program_lifetime::threads::join_scoped(server)
        .map_err(|fault| io::Error::other(fault.to_string()))?;
      assert_eq!(result.status.code(), Some(0), "{result:?}");
      served
    })
  })
}

#[cfg(test)]
fn serve_native_recall(socket: &std::os::unix::net::UnixDatagram) -> io::Result<()> {
  let query = json!({"action":"output_configurations"});
  let before = json!({"status":"output_configurations", "outputs":[{
    "id":37,"name":"card2:eDP-1","mode_width":1280,"mode_height":720,
    "refresh_millihertz":60000,"x":0,"y":0,"transform":0,"scale_percent":100,"focused":true
  }]});
  let change = json!({
    "action":"configure_output","output":37,"connector":"card2:eDP-1",
    "settings":{"mode":{"width":1920,"height":1080,"refresh_millihertz":59940},
                "x":-120,"y":20,"scale_percent":125,"transform":1}
  });
  let after = json!({"status":"output_configurations", "outputs":[{
    "id":37,"name":"card2:eDP-1","mode_width":1920,"mode_height":1080,
    "refresh_millihertz":59940,"x":-120,"y":20,"transform":1,"scale_percent":125,"focused":true
  }]});
  let shell = json!({"status":"shell","windows":[],"workspaces":[],
                     "outputs":[],"layers":[],"shortcuts":[]});

  for (request, reply) in [
    (&query, &before),
    (&change, &json!({"status":"applied"})),
    (&query, &after),
    (&query, &after),
    (&json!({"action":"shell"}), &shell),
  ] {
    native_reply(socket, request, reply)?;
  }

  Ok(())
}

#[cfg(test)]
fn native_reply(
  socket: &std::os::unix::net::UnixDatagram,
  request: &Value,
  reply: &Value,
) -> io::Result<()> {
  use console_operating_system::{run_shared, unix_datagram};

  let mut packet = [b' '; 4096];
  let receive = unix_datagram::receive_from(&mut packet);
  let (_, peer) = run_shared(receive, socket)?;
  let received: Value = serde_json::from_slice(&packet)?;
  assert_eq!(received, json!({"version":1,"request":request}));
  let answer = serde_json::to_vec(&json!({"version":1,"reply":reply}))?;
  run_shared(unix_datagram::send_to_address(&answer, &peer), socket)
}

#[test]
fn saved_displays_and_workspaces_are_recalled_manually_and_after_an_undocked_login()
-> Result<(), Box<dyn Error>> {
  in_session("resume-dock", |at, instance| {
    let desktop = Mutex::new(Desktop {
      external: Some(Display {
        connector: "DP-1",
        id: 1,
        x: SAVED_POSITION,
        layout: Layout::Extended,
      }),
      workspace_output: "DP-1",
      applied: Vec::new(),
      client_reads: 0,
      clients: "[]",
    });

    with_compositor(instance, &desktop, || {
      checkpoint_displays_and_windows(at, &desktop)?;
      recall_from_a_different_connector(at, &desktop)?;
      prepare_legacy_layout(at)?;
      let watcher = start_watcher(at)?;
      let setups = at.join("sessions/default/os.json");
      let checked = watch_from_an_undocked_login(&setups, &desktop)
        .and_then(|()| save_before_pause(at, &setups))
        .and_then(|()| persist_an_edit_after_unlocking(instance, &setups, &desktop));

      Ok((watcher, checked))
    })
  })
}

fn fail_then_repair(at: &Path, saved: &Path, mark: &Path) -> io::Result<()> {
  let Ok(mut failed) = resume_command(at);
  save_fixture(saved, b"broken")?;
  let failure = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    &mut failed,
  )?;
  let () = (!failure.status.success())
    .then_some(())
    .ok_or_else(|| io::Error::other("the invalid session was restored"))?;
  let mark_before_retry = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(mark),
  );
  let () = matches!(mark_before_retry, Err(fault) if fault.kind() == io::ErrorKind::NotFound)
    .then_some(())
    .ok_or_else(|| io::Error::other("a failed restore must leave the session unmarked"))?;
  save_fixture(
    saved,
    br#"[{"address":"0x1","title":"Shell","first_class":"foot","first_title":"foot",
    "workspace":2,"workspace_named":"2","monitor":0,"floating":false,"pinned":false,
    "fullscreen":0,"at":[0,0],"size":[800,600],"pid":10,"command":"foot"},
    {"address":"0x3","title":"Viewer","first_class":"viewer","first_title":"viewer",
    "workspace":2,"workspace_named":"2","monitor":0,"floating":false,"pinned":false,
    "fullscreen":0,"at":[0,0],"size":[800,600],"pid":11,"command":"viewer"}]"#,
  )?;

  Ok(())
}

#[test]
fn a_failed_login_restore_can_retry_and_leaves_existing_windows_open()
-> Result<(), Box<dyn Error>> {
  in_session("resume-retry", |at, instance| {
    let saved = at.join("sessions/default/clients.json");
    let mark = at.join("resume").join(SIGNATURE);
    fail_then_repair(at, &saved, &mark)?;
    let desktop = Mutex::new(Desktop {
      external: None,
      workspace_output: "eDP-1",
      applied: Vec::new(),
      client_reads: 0,
      clients: r#"[{"address":"0x2","title":"Shell","initialClass":"foot","initialTitle":"foot",
    "workspace":{"id":2,"name":"2"},"monitor":0,"floating":false,"pinned":false,
    "fullscreen":0,"at":[0,0],"size":[800,600],"pid":2147483647}]"#,
    });

    let Ok(mut retry) = resume_command(at);
    retry.args(["--load-time", "0"]);

    with_compositor(instance, &desktop, || {
      let watcher = retry_login(retry, &mark, &desktop)?;

      Ok((watcher, finish_logout(at, &saved, &desktop)))
    })
  })
}

fn save_fixture(at: &Path, contents: &[u8]) -> io::Result<()> {
  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::whole_with_folders(at, contents),
  )
  .map_err(io::Error::other)
}

fn restored_mark(mark: &Path) -> io::Result<Option<String>> {
  let stamp = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(mark),
  );

  match stamp {
    Ok(contents) => Ok(Some(contents)),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(None),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

fn retry_login(
  mut retry: Command,
  mark: &Path,
  desktop: &Mutex<Desktop>,
) -> io::Result<Watching> {
  let child = let_go().run(&mut retry)?;
  let watcher = Watching(child);
  let _restored = wait_for("the completed restore was not marked", || {
    restored_mark(mark)
  })?;
  let current = lock_desktop(desktop)?;

  verify_launch(&current.applied)?;

  Ok(watcher)
}

fn verify_launch(applied: &[String]) -> io::Result<()> {
  match applied {
    [script] => match script.find("viewer") {
      Some(_position) => Ok(()),
      None => Err(io::Error::other(format!(
        "unexpected startup command {script:?}"
      ))),
    },
    scripts => Err(io::Error::other(format!(
      "expected one launch, got {scripts:?}"
    ))),
  }
}

fn finish_logout(at: &Path, saved: &Path, desktop: &Mutex<Desktop>) -> io::Result<()> {
  let Ok(mut finish) = resume_command(at);
  let completed = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    finish
      .args(["finish", "logout"])
      .env_remove("DBUS_SESSION_BUS_ADDRESS"),
  )?;

  match completed.status.code() {
    Some(0) => {}
    Some(_) | None => return Err(io::Error::other(format!("logout failed {completed:?}"))),
  }

  verify_logout(saved, desktop)
}

fn verify_logout(saved: &Path, desktop: &Mutex<Desktop>) -> io::Result<()> {
  let checkpoint = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(saved),
  )?;
  let current = lock_desktop(desktop)?;

  match (
    checkpoint.find("\"address\":\"0x2\""),
    current.applied.last().map(String::as_str),
  ) {
    (Some(_position), Some("/dispatch hl.dsp.exit()")) => Ok(()),
    (_, last) => Err(io::Error::other(format!(
      "logout did not save and exit, last dispatch {last:?}"
    ))),
  }
}
