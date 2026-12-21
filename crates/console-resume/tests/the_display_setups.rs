//! Exercise the commands and the default watcher over the compositor socket.
//! The fixture finishes its last reply before its client is stopped.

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
use console_operating_system_linux::unix_stream::{self, LocalSocket};
use console_program_lifetime::{Detached, Effect, LocalChildren, let_go};
use console_waiting::{Schedule, clock::LiveClock};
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
        self.client_reads = self.client_reads.saturating_add(1);
        Ok(self.clients.to_owned())
      }
      "/dispatch hl.dsp.exit()" => {
        self.applied.push(question.to_owned());
        Ok("ok".to_owned())
      }
      message => match message.split_once(' ') {
        Some(("/eval", script)) => {
          let Ok(()) = self.apply(script);
          self.applied.push(message.to_owned());
          Ok("ok".to_owned())
        }
        Some((_, _)) | None => Ok(format!("error: unexpected request {message}")),
      },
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

  fn apply(&mut self, script: &str) -> Result<(), Never> {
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
        match LocalSocket::run(unix_stream::accept(listener)) {
          Ok((mut connection, _)) => match reply(&mut connection, desktop) {
            Ok(()) => Step::Again(()),
            Err(fault) => Step::Halt(Err(fault)),
          },
          Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
            std::cmp::Ordering::Equal => Step::Again(()),
            std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Step::Halt(Err(fault)),
          },
        }
      }
    })
  })
  .map_err(io::Error::other)?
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
  use console_operating_system_linux::unix_stream::{SystemMonotonicClock, Within};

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
    console_core_external_programs::command_for(env!("CARGO_BIN_EXE_console-resume"));
  command
    .env("CONSOLE_RESUME_PATH", at.join("sessions"))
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
  let found = console_waiting::Effect::run(
    console_waiting::until_some_handed_result(patience, &mut probe, |ask| ask()),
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
  let setups = at.join("sessions/ending/setups.json");
  assert!(
    matches!(console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::filesystem::read(&setups)), Err(fault) if fault.kind() == io::ErrorKind::NotFound)
  );

  let Ok(mut checkpoint) = resume_command(at);
  let saved = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    checkpoint
      .args(["checkpoint", "ending"])
      .env_remove("DBUS_SESSION_BUS_ADDRESS"),
  )?;
  assert!(saved.status.success(), "{saved:?}");
  let profiles = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read(setups),
  )?;
  let currents = lock_desktop(desktop)?;
  assert!(!profiles.is_empty());
  assert_eq!(currents.client_reads, 1);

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
      script.contains(r#"output = "DP-3""#) && script.contains(r#"position = "-1920x0""#)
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

fn start_watcher(at: &Path) -> io::Result<Watching> {
  let Ok(mut resume) = resume_command(at);
  resume
    .args(["default", "--save-interval", "1"])
    .stdout(Stdio::null());
  let child = let_go().run(&mut resume)?;

  Ok(Watching(child))
}

fn watch_from_an_undocked_login(setups: &Path, desktop: &Mutex<Desktop>) -> io::Result<()> {
  eventually(|| {
    console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::filesystem::read(
      setups,
    ))
    .is_ok_and(|bytes| {
      serde_json::from_slice::<Vec<Value>>(&bytes).is_ok_and(|profiles| profiles.len() == 2)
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
      current.external
        == Some(Display {
          connector: "DP-3",
          id: 9,
          x: SAVED_POSITION,
          layout: Layout::Extended,
        })
        && current.workspace_output == "DP-3"
    })
  })
}

fn wait_for_edit_lock(at: &Path) -> io::Result<fs::File> {
  let editing = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::open_lock_file(&at.join("console-display.lock")),
  )?;

  wait_for("the fixture could not obtain the display lock", || {
    match console_core_state_machine::portable::Effect::run(
      console_core_atomic_writes::filesystem::try_lock(),
      &mut &editing,
    ) {
      Ok(()) => Ok(Some(())),
      Err(fs::TryLockError::WouldBlock) => Ok(None),
      Err(fs::TryLockError::Error(fault)) => Err(fault),
    }
  })?;

  Ok(editing)
}

#[cfg(test)]
fn persist_an_edit_after_unlocking(
  instance: &Path,
  setups: &Path,
  desktop: &Mutex<Desktop>,
) -> io::Result<()> {
  let editing = wait_for_edit_lock(instance)?;
  let reads = {
    let mut current = lock_desktop(desktop)?;
    let display = current
      .external
      .as_mut()
      .ok_or_else(|| io::Error::other("display is missing"))?;
    display.layout = Layout::Mirrored;
    current.workspace_output = "eDP-1";
    current.client_reads
  };

  eventually(|| {
    desktop
      .try_lock()
      .is_ok_and(|current| current.client_reads >= reads.saturating_add(2))
  })?;
  let locked_setup = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(setups),
  )?;
  assert!(!locked_setup.contains(r#""mirror":{"#));
  drop(editing);

  eventually(|| {
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(setups),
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
      current
        .external
        .is_some_and(|display| display.layout == Layout::Mirrored)
        && current.workspace_output == "eDP-1"
    })
  })
}

#[test]
fn saved_displays_and_workspaces_are_recalled_manually_and_after_an_undocked_login()
-> Result<(), Box<dyn Error>> {
  let at = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("resume-dock"),
  )?;
  let instance = socket::instance_directory(&at, SIGNATURE)?;
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_folders(&instance),
  )?;
  let listener = listen(&instance)?;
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

  thread::scope(|scope| -> Result<(), Box<dyn Error>> {
    let (send, stop) = mpsc::sync_channel(0);
    let socket = &listener;
    let state = &desktop;
    let server = scope.spawn(move || serve(socket, state, &stop));
    let started = checkpoint_displays_and_windows(&at, &desktop)
      .and_then(|()| recall_from_a_different_connector(&at, &desktop))
      .and_then(|()| start_watcher(&at));
    let (checked, watcher) = match started {
      Ok(watching) => {
        let setups = at.join("sessions/default/setups.json");
        let checked = watch_from_an_undocked_login(&setups, &desktop)
          .and_then(|()| persist_an_edit_after_unlocking(&instance, &setups, &desktop));
        (checked, Some(watching))
      }
      Err(fault) => (Err(fault), None),
    };

    drop(send);
    eventually(|| server.is_finished())?;
    let served = console_program_lifetime::threads::join_scoped(server)
      .map_err(|fault| io::Error::other(fault.to_string()))?;
    served?;
    drop(watcher);
    checked?;
    Ok(())
  })?;
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_folder_tree(at),
  )?;

  Ok(())
}

#[test]
fn a_failed_login_restore_can_retry_and_leaves_existing_windows_open()
-> Result<(), Box<dyn Error>> {
  let at = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::fresh("resume-retry"),
  )?;
  let instance = socket::instance_directory(&at, SIGNATURE)?;
  let saved = at.join("sessions/default/clients.json");
  let mark = at.join("resume").join(SIGNATURE);
  let Ok(mut failed) = resume_command(&at);
  save_fixture(&saved, b"broken")?;
  let failure = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    &mut failed,
  )?;
  assert!(!failure.status.success());
  let mark_before_retry = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(&mark),
  );
  assert!(matches!(mark_before_retry, Err(fault) if fault.kind() == io::ErrorKind::NotFound));
  save_fixture(
    &saved,
    br#"[{"address":"0x1","title":"Shell","first_class":"foot","first_title":"foot",
    "workspace":2,"workspace_named":"2","monitor":0,"floating":false,"pinned":false,
    "fullscreen":0,"at":[0,0],"size":[800,600],"pid":10,"command":"foot"},
    {"address":"0x3","title":"Viewer","first_class":"viewer","first_title":"viewer",
    "workspace":2,"workspace_named":"2","monitor":0,"floating":false,"pinned":false,
    "fullscreen":0,"at":[0,0],"size":[800,600],"pid":11,"command":"viewer"}]"#,
  )?;
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_folders(&instance),
  )?;
  let listener = listen(&instance)?;
  let desktop = Mutex::new(Desktop {
    external: None,
    workspace_output: "eDP-1",
    applied: Vec::new(),
    client_reads: 0,
    clients: r#"[{"address":"0x2","title":"Shell","initialClass":"foot","initialTitle":"foot",
    "workspace":{"id":2,"name":"2"},"monitor":0,"floating":false,"pinned":false,
    "fullscreen":0,"at":[0,0],"size":[800,600],"pid":2147483647}]"#,
  });
  let Ok(mut retry) = resume_command(&at);
  retry.args(["--load-time", "0"]);

  thread::scope(|scope| -> Result<(), Box<dyn Error>> {
    let (send, stop) = mpsc::sync_channel(0);
    let socket = &listener;
    let state = &desktop;
    let server = scope.spawn(move || serve(socket, state, &stop));
    let watcher_until_server_stops = retry_login(retry, &mark, &desktop).and_then(|watcher| {
      finish_logout(&at, &saved, &desktop)?;

      Ok(watcher)
    });

    drop(send);
    eventually(|| server.is_finished())?;
    let served = console_program_lifetime::threads::join_scoped(server)
      .map_err(|fault| io::Error::other(fault.to_string()))?;
    served?;
    let watcher = watcher_until_server_stops?;
    drop(watcher);

    Ok(())
  })?;
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_folder_tree(at),
  )?;

  Ok(())
}

fn save_fixture(at: &Path, contents: &[u8]) -> io::Result<()> {
  console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole_with_folders(
    at, contents,
  ))
  .map_err(io::Error::other)
}

fn retry_login(
  mut retry: Command,
  mark: &Path,
  desktop: &Mutex<Desktop>,
) -> io::Result<Watching> {
  let child = let_go().run(&mut retry)?;
  let watcher = Watching(child);
  let _restored = wait_for("the completed restore was not marked", || {
    let stamp = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(mark),
    );

    match stamp {
      Ok(contents) => Ok(Some(contents)),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => Ok(None),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
      },
    }
  })?;
  let current = lock_desktop(desktop)?;

  match current.applied.as_slice() {
    [script] => match script.find("viewer") {
      Some(_position) => Ok(watcher),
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

  let checkpoint = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(saved),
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
