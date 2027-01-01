//! The device's own desktop, nested on this machine, and looked at.
//!
//! What this can answer that nothing else can is what color the screen is. A
//! service being active proves nothing about whether it is doing its job: the
//! wallpaper on the device did not paint for days because hyprpaper read a
//! config format it no longer understood, painted nothing, and reported
//! success. Nothing was in a failed state. The screen was the wrong color.
//!
//! It presses with the pointer. A finger needs /dev/uinput, and uinput is this
//! machine's -- a touchscreen made here puts its finger on the laptop, not
//! inside the picture, because the nested compositor is a client of this one
//! and hears only what this one forwards. The pointer has a way in that a
//! finger does not: `console-point` asks the nested compositor for a pointer of
//! its own, over the socket, and that pointer is inside the picture. So
//! everything the pointer does -- hovering, clicking, the wheel -- can be
//! pressed here, and a finger is still the device's tier.
//!
//! What it can answer besides the color is which windows the nested compositor
//! had at the moment the picture was taken. A screen says a window is somewhere;
//! whether a session was put back is a question about which windows exist, and
//! the device's stage has been able to ask that since it was written. This one
//! could only look. So the same run writes what `hyprctl clients` said beside
//! the picture and [`Desktop::windows`] reads it back -- one session answering
//! both questions, rather than two sessions disagreeing about what was up.
//!
//! Which is not a small thing to have gained. Before it, the only pressing
//! anywhere was on someone's actual handheld: a check for what the pointer
//! does could be written only for a machine that has to be plugged in, awake
//! and reachable, so mostly it was not written at all.
//!
//! The same run writes what `hyprctl monitors` said, for the same reason, and
//! [`Desktop::color`] divides by that rather than by the scale the device's
//! own config declares. This screen is the device's mode at whatever scale
//! leaves room on the machine running it, so the two numbers part company the
//! moment the window is cut down -- and a place worked out from the wrong one
//! is a row somewhere else on the screen, which reads exactly like a surface
//! that does not paint.
//!
//! [`Desktop::filling`] is the one thing here that puts something into the
//! session rather than taking something out of it. The strip under the bar
//! reads how far along a long thing is out of a file under `/run`, which is a
//! path the staging cannot rewrite and a directory no one may make on a laptop,
//! so the file is written here and the session is told where it is. It goes
//! where the picture goes and leaves with it.
//!
//! [`Desktop::timings`] is what the session wrote down about its own waits.
//! Every program in it writes to `waited.jsonl` under the staged home, which
//! goes when the session does, so [`Desktop::keeping_timings`] is a last press
//! that copies the store out beside the picture before it is taken.
//!
//! [`Desktop::notifying`] is the same idea and a firmer version of it. A
//! notification daemon is a program that takes a name on the session bus, and
//! the session bus a check inherits is the one this laptop's own desktop is
//! using: a daemon started in the nested session would take
//! `org.freedesktop.Notifications` away from whatever is holding it out here,
//! and the run would end with the machine it ran on unable to say anything. So
//! the nested session is given a bus of its own -- a `dbus-daemon` on a socket
//! beside the picture, dying with the check that started it -- and a notifications
//! file of its own beside it. A check may take away what it made and may not
//! take away what it found, and a bus name is the largest thing on this machine
//! that could be taken.

use console_operating_system_atomic_writes::LocalFiles;
use console_device_internal_programs::LocalInternalPrograms;
use console_device_locations::LocalPlaces;
use console_core_time::Duration;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use console_compositor::{Window, Workspace};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::LocalPrograms;
use console_device_external_programs::Program;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_notifications_client::requests;
use console_notifications_client::updating::{self, Progress};
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system_waiting::{Outcome, Ready, Schedule, until};

use crate::picture::{Capture, Picture, where_};
use crate::{Error, RuntimeName, missing_is_removed, remove_scratch};

const NESTING: &str = "console-desktop";

const POINTER: &str = "console-point";

pub const PATIENCE: u64 = 180;

fn run_nesting(nesting: &mut std::process::Command) -> Result<std::process::Output, Error> {
  console_program_lifetime::Effect::run(console_program_lifetime::capture_output(), nesting)
    .map_err(Error::Machine)
}

fn write_press_argv(
  nesting: &mut std::process::Command,
  arguments: &[String],
  here: &Path,
) -> Result<(), Error> {
  missing_is_removed(console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_file(here.join(TIMINGS)),
  ))
  .map_err(Error::Machine)?;
  let encoded = serde_json::to_string(arguments)
    .map_err(|fault| Error::Machine(std::io::Error::other(fault)))?;
  nesting.args(["--press-argv", &encoded]);

  Ok(())
}

fn press_failed(stderr: &[u8]) -> Result<(), Error> {
  let message = String::from_utf8(stderr.to_vec())
    .map_err(|fault| Error::Machine(std::io::Error::other(fault)))?;

  Err(Error::Machine(std::io::Error::other(message)))
}

fn pressing_hand() -> Result<(), Error> {
  let Ok(at) =
    LocalInternalPrograms::run(console_device_internal_programs::beside_this_program(POINTER));

  let built = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::metadata(&at),
  )
  .is_ok_and(|metadata| metadata.is_file());

  match Installed::from(built) {
    Installed::Yes => Ok(()),
    Installed::No => Err(Error::NoPointer(at)),
  }
}

const SEEN: &str = "clients.json";

const TIMINGS: &str = "waited.jsonl";

const SCREEN: &str = "monitors.json";

const FILLING: &str = "updating";

const BUS: &str = "bus";

const SESSION: &str = "session.conf";

const ADDRESS: &str = "DBUS_SESSION_BUS_ADDRESS";

const LISTENING: Duration = Duration::from_secs(10);

const CONFIGURATION: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>@address@</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

pub struct Desktop {
  open_these: Vec<String>,
  press_these: Vec<String>,
  press_argv: Option<Vec<String>>,
  not_before: Option<PathBuf>,
  filling: Option<Progress>,
  talking: NotificationBus,
  here: PathBuf,
  capture: Capture,
}

enum NotificationBus {
  Stopped,
  Running { _process: BoundToParent },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installed {
  Yes,
  No,
}

impl From<bool> for Installed {
  fn from(installed: bool) -> Self {
    match installed {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

impl Default for Desktop {
  fn default() -> Self {
    let Ok(desktop) = Desktop::new();

    desktop
  }
}

enum Listen {
  Ready,
  Running,
}

impl Desktop {
  pub fn new() -> Result<Self, Never> {
    let Ok(runtime) = LocalPlaces::run(console_device_locations::runtime_or_user());
    let name = RuntimeName::desktop(std::process::id())?;
    let here = runtime.join(name);

    Ok(Desktop {
      open_these: Vec::new(),
      press_these: Vec::new(),
      press_argv: None,
      not_before: None,
      filling: None,
      talking: NotificationBus::Stopped,
      here,
      capture: Capture::Pending,
    })
  }

  pub fn fresh(&mut self) -> Result<(), Never> {
    self.open_these.clear();
    self.press_these.clear();
    self.press_argv = None;
    self.not_before = None;
    self.filling = None;
    self.talking = NotificationBus::Stopped;
    self.capture = Capture::Pending;

    Ok(())
  }

  pub fn notifications(&self) -> Result<PathBuf, Never> {
    Ok(self.here.join(requests::KEPT))
  }

  pub fn notifying(&mut self) -> Result<(), Error> {
    let state = self.listen_state()?;

    match state {
      Listen::Running => Ok(()),
      Listen::Ready => self.start_bus(),
    }
  }

  fn listen_state(&self) -> Result<Listen, Error> {
    match self.capture {
      Capture::Success(_) => Err(Error::AlreadyTaken("start the bus")),
      Capture::Pending => match self.talking {
        NotificationBus::Running { .. } => Ok(Listen::Running),
        NotificationBus::Stopped => Ok(Listen::Ready),
      },
    }
  }

  fn start_bus(&mut self) -> Result<(), Error> {
    let socket = self.prepared_socket()?;
    let talking = self.started_daemon()?;

    self.heard_bus(socket, talking)
  }

  fn prepared_socket(&self) -> Result<PathBuf, Error> {
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
      &self.here,
    ))
    .map_err(Error::Machine)?;
    let socket = self.here.join(BUS);

    missing_is_removed(console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(&socket),
    ))
    .map_err(Error::Machine)?;
    let address = format!("unix:path={}", socket.display());
    let at = self.here.join(SESSION);

    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &at,
      CONFIGURATION.replace("@address@", &address).as_bytes(),
    ))
    .map_err(Error::Unwritten)?;

    Ok(socket)
  }

  fn started_daemon(&self) -> Result<BoundToParent, Error> {
    let at = self.here.join(SESSION);
    let Ok(mut asking) = Program::DbusDaemon.command();

    asking
      .arg(format!("--config-file={}", at.display()))
      .arg("--nofork");
    asking.stdout(Stdio::null()).stderr(Stdio::null());

    console_operating_system::Effect::run(alongside(), &mut asking).map_err(Error::Machine)
  }

  fn heard_bus(&mut self, socket: PathBuf, talking: BoundToParent) -> Result<(), Error> {
    let Ok(patience) = Schedule::of(LISTENING);
    let Ok(listening) = console_operating_system_waiting::clock::LiveClock::run(until(patience, || {
      let listening = console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::link_metadata(&socket),
      )
      .is_ok_and(|entry| entry.file_type().is_socket());

      Ok(Ready::from(listening))
    }));

    match listening {
      Outcome::Happened => {
        self.talking = NotificationBus::Running { _process: talking };

        Ok(())
      }
      Outcome::RanOut => Err(Error::NoBus(socket)),
    }
  }

  pub fn filling(&mut self, far: &Progress) -> Result<(), Error> {
    match self.capture {
      Capture::Success(_) => Err(Error::AlreadyTaken("fill the strip")),
      Capture::Pending => {
        self.filling = Some(far.clone());

        Ok(())
      }
    }
  }

  pub fn not_before(&mut self, at: &Path) -> Result<(), Error> {
    match self.capture {
      Capture::Success(_) => Err(Error::AlreadyTaken("say this")),
      Capture::Pending => {
        self.not_before = Some(at.to_path_buf());

        Ok(())
      }
    }
  }

  pub fn open(&mut self, command: &str) -> Result<(), Error> {
    match self.capture {
      Capture::Success(_) => return Err(Error::AlreadyTaken("open")),
      Capture::Pending => {}
    }

    self.open_these.push(command.to_string());
    Ok(())
  }

  pub fn inside(&mut self, command: &str) -> Result<(), Error> {
    self.press(command.to_string())
  }

  pub fn panel_cycles(
    &mut self,
    count: u32,
    program: &str,
    arguments: &[&str],
  ) -> Result<(), Error> {
    let Ok(driver) =
      LocalInternalPrograms::run(console_device_internal_programs::beside_this_program(NESTING));
    let saved = self.here.join(TIMINGS);
    let count_2 = count.to_string();

    match (&self.capture, &self.press_argv) {
      (Capture::Pending, None) => {}
      _ => return Err(Error::AlreadyTaken("run panel cycles")),
    }

    let mut words = vec![
      driver.display().to_string(),
      "panel-cycles".to_owned(),
      count_2,
      saved.display().to_string(),
      program.to_owned(),
    ];
    words.extend(arguments.iter().map(|word| (*word).to_owned()));
    self.press_argv = Some(words);

    Ok(())
  }

  pub fn keeping_timings(&mut self) -> Result<(), Error> {
    let kept = self.here.join(TIMINGS);

    self.press(format!(
      "cp \"$XDG_STATE_HOME/console/waited.jsonl\" {}",
      kept.display()
    ))
  }

  pub fn timings(&mut self) -> Result<Vec<console_program_response_times::line::Entry>, Error> {
    self.picture()?;

    let at = self.here.join(TIMINGS);
    let said = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&at),
    )
    .map_err(|fault| Error::Read(at.clone(), fault))?;

    Ok(
      said
        .lines()
        .flat_map(|line| match console_program_response_times::line::read(line) {
          Ok(entry) => entry,
          Err(never) => match never {},
        })
        .collect(),
    )
  }

  pub fn point(&mut self, at: (u32, u32)) -> Result<(), Error> {
    self.pointing(None, at, "")
  }

  pub fn click(&mut self, at: (u32, u32)) -> Result<(), Error> {
    self.pointing(None, at, " --click")
  }

  pub fn scroll(&mut self, at: (u32, u32), notches: i32) -> Result<(), Error> {
    self.pointing(None, at, &format!(" --scroll {notches}"))
  }

  pub fn point_in(&mut self, namespace: &str, at: (u32, u32)) -> Result<(), Error> {
    self.pointing(Some(namespace), at, "")
  }

  pub fn click_in(&mut self, namespace: &str, at: (u32, u32)) -> Result<(), Error> {
    self.pointing(Some(namespace), at, " --click")
  }

  pub fn drag_in(
    &mut self,
    namespace: &str,
    from: (u32, u32),
    through: &[(u32, u32)],
  ) -> Result<(), Error> {
    let places: Vec<String> = through
      .iter()
      .map(|(across, down)| format!("{across} {down}"))
      .collect();

    self.pointing(
      Some(namespace),
      from,
      &format!(" --drag {}", places.join(" ")),
    )
  }

  pub fn scroll_in(
    &mut self,
    namespace: &str,
    at: (u32, u32),
    notches: i32,
  ) -> Result<(), Error> {
    self.pointing(Some(namespace), at, &format!(" --scroll {notches}"))
  }

  fn pointing(&mut self, inside: Option<&str>, at: (u32, u32), doing: &str) -> Result<(), Error> {
    let within = match inside {
      Some(namespace) => format!("--in {namespace} "),
      None => String::new(),
    };

    self.press(format!("console-point {within}{} {}{doing}", at.0, at.1))
  }

  fn press(&mut self, command: String) -> Result<(), Error> {
    match self.capture {
      Capture::Success(_) => Err(Error::AlreadyTaken("press")),
      Capture::Pending => {
        self.press_these.push(command);

        Ok(())
      }
    }
  }

  fn pressing(&self) -> Result<Option<String>, Never> {
    Ok(match self.press_these.len() {
      0 => None,
      1.. => Some(self.press_these.join("; ")),
    })
  }

  fn picture(&mut self) -> Result<&Picture, Error> {
    match self.capture {
      Capture::Pending => {
        self.take_picture()?;
      }
      Capture::Success(_) => {}
    }

    match &self.capture {
      Capture::Success(picture) => Ok(picture),
      Capture::Pending => Err(Error::NestedPictureGone),
    }
  }

  fn take_picture(&mut self) -> Result<(), Error> {
    self.prepare_shot()?;
    let shot = self.here.join("screen.png");
    let mut nesting = self.shot_command(&shot)?;
    self.decorate_nesting(&mut nesting)?;
    let said = run_nesting(&mut nesting)?;

    self.store_shot(&shot, said)
  }

  fn prepare_shot(&self) -> Result<(), Error> {
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
      &self.here,
    ))
    .map_err(Error::Machine)?;
    missing_is_removed(console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(self.here.join(SEEN)),
    ))
    .map_err(Error::Machine)?;
    missing_is_removed(console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(self.here.join(SCREEN)),
    ))
    .map_err(Error::Machine)?;

    Ok(())
  }

  fn shot_command(&self, shot: &Path) -> Result<std::process::Command, Error> {
    let Ok(program) =
      LocalInternalPrograms::run(console_device_internal_programs::beside_this_program(NESTING));
    let Ok(mut nesting) = console_device_external_programs::command_for(program);
    nesting.arg("shot").arg(shot);
    nesting.arg("--clients").arg(self.here.join(SEEN));
    nesting.arg("--monitors").arg(self.here.join(SCREEN));

    Ok(nesting)
  }

  fn decorate_nesting(&mut self, nesting: &mut std::process::Command) -> Result<(), Error> {
    self.write_filling(nesting)?;
    let Ok(()) = self.attach_bus(nesting);
    let Ok(()) = self.attach_until(nesting);
    let Ok(()) = self.open_commands(nesting);
    self.attach_press(nesting)?;

    self.attach_press_argv(nesting)
  }

  fn write_filling(&self, nesting: &mut std::process::Command) -> Result<(), Error> {
    match &self.filling {
      Some(far) => self.write_far(nesting, far),
      None => Ok(()),
    }
  }

  fn write_far(&self, nesting: &mut std::process::Command, far: &Progress) -> Result<(), Error> {
    let at = self.here.join(FILLING);
    let Ok(written) = updating::serialize(far);

    LocalFiles::run(console_operating_system_atomic_writes::whole(&at, written.as_bytes()))
      .map_err(Error::Unwritten)?;
    nesting.env(updating::WHERE, &at);

    Ok(())
  }

  fn attach_bus(&self, nesting: &mut std::process::Command) -> Result<(), Never> {
    match self.talking {
      NotificationBus::Running { .. } => {
        nesting.env(
          ADDRESS,
          format!("unix:path={}", self.here.join(BUS).display()),
        );
        nesting.env(requests::WHERE, self.here.join(requests::KEPT));
      }
      NotificationBus::Stopped => {}
    }

    Ok(())
  }

  fn attach_until(&self, nesting: &mut std::process::Command) -> Result<(), Never> {
    match &self.not_before {
      Some(at) => {
        nesting.arg("--until").arg(at);
      }
      None => {}
    }

    Ok(())
  }

  fn open_commands(&self, nesting: &mut std::process::Command) -> Result<(), Never> {
    for command in &self.open_these {
      nesting.args(["--open", command]);
    }

    Ok(())
  }

  fn attach_press(&mut self, nesting: &mut std::process::Command) -> Result<(), Error> {
    let Ok(pressing) = self.pressing();

    match pressing {
      Some(script) => {
        pressing_hand()?;
        nesting.args(["--press", &script]);
      }
      None => {}
    }

    Ok(())
  }

  fn attach_press_argv(&mut self, nesting: &mut std::process::Command) -> Result<(), Error> {
    let arguments = self.press_argv.clone();

    match arguments {
      Some(arguments_2) => write_press_argv(nesting, &arguments_2, &self.here),
      None => Ok(()),
    }
  }

  fn store_shot(&mut self, shot: &Path, said: std::process::Output) -> Result<(), Error> {
    self.refuse_press(&said)?;
    let picture = read_photo(shot, &said.stderr)?;

    self.capture = Capture::Success(picture);

    Ok(())
  }

  fn refuse_press(&self, said: &std::process::Output) -> Result<(), Error> {
    match (self.press_argv.is_some(), said.status.success()) {
      (true, false) => press_failed(&said.stderr),
      (true, true) | (false, _) => Ok(()),
    }
  }

  pub fn installed(&self, program: &str) -> Result<Installed, Never> {
    let Ok(found) = LocalPrograms::run(console_device_external_programs::installed(program));

    Ok(match found {
      console_device_external_programs::Installed::Yes => Installed::Yes,
      console_device_external_programs::Installed::No => Installed::No,
    })
  }

  pub fn color(&mut self, at: Point<f64>) -> Result<String, Error> {
    let logical = self.logical()?;
    let picture = self.picture()?;

    where_(picture, at, logical)
  }

  pub fn logical(&mut self) -> Result<Size<u32>, Error> {
    self.picture()?;

    let at = self.here.join(SCREEN);
    let said = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&at),
    )
    .map_err(|fault| Error::NoScreenSaid(at.clone(), fault))?;
    let read = console_compositor::read_value(&said)?;
    let Ok(monitors) = console_compositor::monitors(&read);

    let first = monitors
      .first()
      .ok_or_else(|| Error::NoScreenAtAll(at.clone()))?;
    let Ok(logical) = first.logical();

    logical.ok_or_else(|| Error::NoSize(at.clone(), first.named.clone()))
  }

  pub fn front(&mut self) -> Result<Workspace, Error> {
    self.picture()?;

    let at = self.here.join(SCREEN);
    let said = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&at),
    )
    .map_err(|fault| Error::NoScreenSaid(at.clone(), fault))?;
    let read = console_compositor::read_value(&said)?;
    let first = read
      .as_array()
      .and_then(|monitors| monitors.first())
      .ok_or_else(|| Error::NoScreenAtAll(at.clone()))?;
    let Ok(front) = console_compositor::front_of(first);

    front.ok_or_else(|| Error::NoScreenAtAll(at.clone()))
  }

  pub fn patch(&mut self, at: Point<f64>) -> Result<String, Error> {
    let picture = self.picture()?;
    let Ok(average) = picture.average(at, crate::picture::PATCH);

    Ok(average)
  }

  pub fn background(&mut self) -> Result<String, Error> {
    let picture = self.picture()?;
    let Ok(most_common) = picture.most_common();

    Ok(most_common)
  }

  pub fn windows(&mut self) -> Result<Vec<Window>, Error> {
    self.picture()?;

    let at = self.here.join(SEEN);

    let said = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&at),
    )
    .map_err(|fault| Error::NoWindowsSaid(at.clone(), fault))?;

    let clients = console_compositor::read_value(&said)?;
    let Ok(open) = console_compositor::windows_open(&clients);

    Ok(open)
  }

  pub fn close(&mut self) -> Result<(), Never> {
    remove_scratch(&self.here)
  }
}

fn read_photo(path: &Path, stderr: &[u8]) -> Result<Picture, Error> {
  match Picture::read(path) {
    Ok(picture) => Ok(picture),
    Err(Error::Read(at, fault)) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => {
        let Ok(why) = photo_failed(stderr);

        Err(Error::TookNoPicture(why))
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(Error::Read(at, fault)),
    },
    Err(fault) => Err(fault),
  }
}

fn photo_failed(stderr: &[u8]) -> Result<String, Never> {
  let why = match std::str::from_utf8(stderr) {
    Ok(text) => text,
    Err(fault) => return Ok(format!("the nested desktop printed invalid UTF-8: {fault}")),
  };

  Ok(match why.trim().lines().next_back() {
    Some(last) => last.to_owned(),
    None => String::new(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  fn new() -> Result<Desktop, Never> {
    let Ok(desktop) = Desktop::new();

    Ok(desktop)
  }

  #[test]
  fn nothing_can_be_opened_once_the_picture_has_been_taken() -> Result<(), Box<dyn Error>> {
    let Ok(mut desktop) = new();

    desktop.open("alacritty")?;
    desktop.capture = Capture::Pending;
    desktop.open("mapping-panel")?;

    assert_eq!(desktop.open_these.len(), 2);

    Ok(())
  }

  #[test]
  fn a_fresh_desktop_has_nothing_open_and_nothing_looked_at() -> Result<(), Box<dyn Error>> {
    let Ok(mut desktop) = new();
    desktop.open("alacritty")?;
    desktop.point((10, 20))?;
    let Ok(()) = desktop.fresh();
    assert!(desktop.open_these.is_empty());
    assert!(desktop.press_these.is_empty());

    Ok(())
  }

  #[test]
  fn nothing_pressed_is_a_session_that_is_not_kept_open_for_it() {
    let Ok(new) = new();
    let Ok(pressing) = new.pressing();

    assert_eq!(pressing, None);
  }

  #[test]
  fn the_presses_are_one_script_in_the_order_they_were_asked_for() -> Result<(), Box<dyn Error>> {
    let Ok(mut desktop) = new();
    desktop.point((10, 20))?;
    desktop.click((30, 40))?;
    desktop.scroll((30, 40), -2)?;

    let Ok(pressing) = desktop.pressing();

    assert_eq!(
      pressing.as_deref(),
      Some("console-point 10 20; console-point 30 40 --click; console-point 30 40 --scroll -2")
    );

    Ok(())
  }
}
