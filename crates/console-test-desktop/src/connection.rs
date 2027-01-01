//! Connecting to the nested compositor, and looking at what it has.
//!
//! The wallpaper belongs to the caller, not the delayed session script. A
//! short check can finish before that script reaches the daemon, leaving
//! teardown asking a socket that does not exist yet and a daemon starting
//! just as its compositor closes. Starting it here makes its lifetime a
//! handle: it is bound to this process, and stopped and reaped before the
//! compositor. A socket disappearing is not proof that its process exited.

use console_operating_system_atomic_writes::LocalFiles;
use console_core_computer_concepts::Equality;
use console_core_time::Duration;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use console_compositor::{ActiveWorkspace, Clients, Layers, Monitors, Query, Question, Request};
use console_device_external_programs::{Effect, LocalPrograms, Programs};
use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_program_lifetime::Still;
use console_device_screen::Screen;
use console_operating_system_waiting::clock::{Clock, LiveClock};
use console_operating_system_waiting::{Ready, Schedule, until, until_handed};

use crate::{Process, nested, process_presence};

pub const A_SCREEN: Duration = Duration::from_secs(12);

pub const SOMETHING: Duration = Duration::from_secs(20);

pub const A_GOODBYE: Duration = Duration::from_secs(3);

pub const A_MONITOR: Duration = Duration::from_secs(5);

pub const A_STILL_SCREEN: Duration = Duration::from_secs(3);

pub const A_PAINT: Duration = Duration::from_secs(8);

const HEADLESS: &str = "HEADLESS-1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureOutput {
  Waiting,
  Replace(&'static str),
  Alone,
}

// Only retire the initial window or the guest's virtual connector. A failed
// query, an unrelated display or a missing capture target cannot authorize it.
fn capture_output(names: &BTreeSet<String>) -> Result<CaptureOutput, Never> {
  Ok(match (names.contains(HEADLESS), names.len()) {
    (true, 1) => CaptureOutput::Alone,
    (true, 2) => match (names.contains("WAYLAND-1"), names.contains("Virtual-1")) {
      (true, _) => CaptureOutput::Replace("WAYLAND-1"),
      (false, true) => CaptureOutput::Replace("Virtual-1"),
      (false, false) => CaptureOutput::Waiting,
    },
    _ => CaptureOutput::Waiting,
  })
}

pub use console_operating_system_waiting::Outcome;

fn still_there(pid: i32) -> Result<Process, Never> {
  match std::num::NonZeroI32::new(pid) {
    Some(process) => process_presence(process),
    None => Ok(Process::Gone),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instance<'a> {
  pub socket: &'a str,
  pub signature: &'a str,
}

pub struct Inside {
  pub environment: Vec<(String, String)>,
}

impl Inside {
  pub fn new(environment: Vec<(String, String)>, at: Instance<'_>) -> Result<Self, Never> {
    let mut environment_2 = environment;
    environment_2.push((
      console_compositor::session::DISPLAY.to_string(),
      at.socket.to_string(),
    ));
    environment_2.push((
      console_compositor::session::SIGNATURE.to_string(),
      at.signature.to_string(),
    ));
    Ok(Inside {
      environment: environment_2,
    })
  }

  pub fn command(&self, program: &str) -> Result<Command, Never> {
    self.in_environment({
      let Ok(prepared_command) = console_device_external_programs::command_for(program);
      prepared_command
    })
  }

  fn control(&self) -> Result<Command, Never> {
    let Ok(command) = console_compositor::session::control();

    self.in_environment(command)
  }

  fn in_environment(&self, mut asking: Command) -> Result<Command, Never> {
    asking.env_remove(console_compositor::session::SIGNATURE);

    for (name, value) in &self.environment {
      asking.env(name, value);
    }

    Ok(asking)
  }

  pub fn query_text(&self, query: Query) -> Result<String, Never> {
    let Ok(asking) = self.control();

    Ok(
      match console_device_external_programs::LocalPrograms::run(console_compositor::query_text(
        asking, query,
      )) {
        Ok(text) => text.trim().to_string(),
        Err(fault) => {
          console_core_logging::warn!("console-desktop: {fault}");

          String::new()
        }
      },
    )
  }

  fn query<Q: Question>(
    &self,
    question: Q,
    programs: &mut impl Programs,
  ) -> Result<Option<Q::Reply>, Never> {
    let Ok(asking) = self.control();

    Ok(
      match console_compositor::ask_with(asking, question).run(programs) {
        Ok(said) => Some(said),
        Err(why) => {
          console_core_logging::warn!("console-desktop: {why}");

          None
        }
      },
    )
  }

  fn request(
    &self,
    what: Request,
    lua: &str,
  ) -> Result<console_compositor::DispatchResult, Never> {
    let Ok(telling) = self.control();

    console_device_external_programs::LocalPrograms::run(console_compositor::request_with(
      telling, what, lua,
    ))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wait_for_screen<TimeSource: Clock>(
    &self,
    name: &str,
    programs: &mut impl Programs,
  ) -> impl Effect<Outcome, Never, TimeSource> {
    let Ok(patience) = Schedule::asking_every(A_SCREEN, Duration::from_millis(250));

    until(patience, move || {
      let Ok(mut asking) = self.command("grim");
      let taken = programs.capture(asking.args(["-o", name, "-"]));

      Ok(Ready::from(taken.is_ok_and(|done| done.status.success())))
    })
  }

  fn monitors(&self) -> Result<Vec<console_compositor::Monitor>, Never> {
    let Ok(said) = self.query(Monitors, &mut LocalPrograms);

    Ok(match said {
      Some(monitors) => monitors,
      None => Vec::new(),
    })
  }

  fn monitor_names(&self) -> Result<BTreeSet<String>, Never> {
    let Ok(monitors) = self.monitors();

    Ok(monitors.into_iter().map(|monitor| monitor.named).collect())
  }

  fn wait_for_monitors(&self, ready: impl Fn(CaptureOutput) -> bool) -> Result<Outcome, Never> {
    let Ok(patience) = Schedule::asking_every(A_MONITOR, Duration::from_millis(50));

    console_operating_system_waiting::clock::LiveClock::run(until(patience, || {
      let Ok(monitors) = self.monitor_names();

      let Ok(state) = capture_output(&monitors);
      Ok(Ready::from(ready(state)))
    }))
  }

  pub fn make_the_screen(&self, screen: &Screen) -> Result<Outcome, Never> {
    let Ok(()) = self.create_headless();
    let Ok(arrived) = self.wait_for_monitors(|state| state != CaptureOutput::Waiting);
    let Ok(()) = self.note_arrival(arrived);
    match arrived {
      Outcome::RanOut => Ok(Outcome::RanOut),
      Outcome::Happened => {
        let Ok(sized) = self.apply_mode(screen);
        match sized {
          Outcome::RanOut => Ok(Outcome::RanOut),
          Outcome::Happened => self.isolate_screen(),
        }
      }
    }
  }

  fn create_headless(&self) -> Result<(), Never> {
    let Ok(control) = self.control();
    let Ok(created) = console_device_external_programs::LocalPrograms::run(
      console_compositor::session::create_headless(control),
    );

    match created {
      console_compositor::DispatchResult::Success => Ok(()),
      console_compositor::DispatchResult::Failure(reason) => {
        console_core_logging::warn!("console-desktop: could not create {HEADLESS}: {reason}");

        Ok(())
      }
    }
  }

  fn note_arrival(&self, arrived: Outcome) -> Result<(), Never> {
    match arrived {
      Outcome::Happened => Ok(()),
      Outcome::RanOut => {
        console_core_logging::warn!("console-desktop: unexpected outputs waiting for {HEADLESS}");

        Ok(())
      }
    }
  }

  fn apply_mode(&self, screen: &Screen) -> Result<Outcome, Never> {
    let Ok(made) = nested::made_headless(screen);
    let Ok(_said) = self.request(Request::Script, &made);
    let Ok(sized) = self.wait_for_mode(screen);

    match sized {
      Outcome::Happened => Ok(sized),
      Outcome::RanOut => {
        console_core_logging::warn!(
          "console-desktop: {HEADLESS} never took the mode it was given"
        );

        Ok(sized)
      }
    }
  }

  fn isolate_screen(&self) -> Result<Outcome, Never> {
    let Ok(monitors) = self.monitor_names();
    let Ok(state) = capture_output(&monitors);
    let initial = match state {
      CaptureOutput::Waiting => return Ok(Outcome::RanOut),
      CaptureOutput::Alone => return Ok(Outcome::Happened),
      CaptureOutput::Replace(name) => name,
    };
    let Ok(disable) = console_compositor::lua::disable_monitor(initial);
    let Ok(_disabled) = self.request(Request::Script, &disable);
    let Ok(alone) = self.wait_for_monitors(|state| state == CaptureOutput::Alone);

    match alone {
      Outcome::Happened => Ok(alone),
      Outcome::RanOut => {
        console_core_logging::warn!(
          "console-desktop: could not isolate {HEADLESS} from {initial}"
        );

        Ok(alone)
      }
    }
  }

  fn wait_for_mode(&self, screen: &Screen) -> Result<Outcome, Never> {
    let (wide, tall) = (screen.mode.width, screen.mode.height);
    let Ok(patience) = Schedule::asking_every(A_MONITOR, Duration::from_millis(50));

    console_operating_system_waiting::clock::LiveClock::run(until(patience, || {
      let Ok(monitors) = self.monitors();

      let took = monitors.iter().any(|monitor| {
        (monitor.named.as_str(), monitor.size)
          == (HEADLESS, Some((i64::from(wide), i64::from(tall))))
      });

      Ok(Ready::from(took))
    }))
  }

  fn shot(&self, programs: &mut impl Programs) -> Result<Option<Vec<u8>>, Never> {
    let Ok(mut asking) = self.command("grim");
    let taken = programs.capture(asking.args(["-t", "ppm", "-"]));

    Ok(match taken {
      Ok(done) => match done.status.code() {
        Some(0) => Some(done.stdout),
        Some(_) | None => None,
      },
      Err(_grim_is_not_here) => None,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wait_for_a_still_screen<TimeSource: Clock>(
    &self,
    programs: &mut impl Programs,
  ) -> impl Effect<Outcome, Never, TimeSource> {
    let Ok(patience) = Schedule::asking_every(A_STILL_SCREEN, Duration::from_millis(100));
    let mut before: Option<Vec<u8>> = None;

    until(patience, move || {
      let Ok(now) = self.shot(programs);

      let now_3 = match now {
        Some(now_2) => now_2,
        None => return Ok(Ready::NotYet),
      };

      let same = before.as_ref() == Some(&now_3);

      before = Some(now_3);

      Ok(Ready::from(same))
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn surfaces<Dependency: Programs>(
    &self,
  ) -> impl Effect<BTreeSet<String>, Never, Dependency> {
    move |programs: &mut Dependency| self.surfaces_with(programs)
  }

  fn surfaces_with(&self, programs: &mut impl Programs) -> Result<BTreeSet<String>, Never> {
    let mut on = BTreeSet::new();
    let Ok(windows) = self.query(Clients, programs);

    match windows {
      Some(clients) => {
        on.extend(clients.into_iter().map(|client| client.address));
      }
      None => {}
    }

    let Ok(screens) = self.query(Layers, programs);

    match screens {
      Some(surfaces) => {
        on.extend(surfaces.into_iter().flat_map(|surface| surface.address));
      }
      None => {}
    }

    Ok(on)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wait_for_something<TimeSource: Clock>(
    &self,
    was: &BTreeSet<String>,
    programs: &mut impl Programs,
  ) -> impl Effect<Outcome, Never, TimeSource> {
    let Ok(patience) = Schedule::asking_every(SOMETHING, Duration::from_millis(100));
    move |clock: &mut TimeSource| {
      let Ok(came) = until_handed(patience, programs, |commands| {
        let Ok(surfaces) = self.surfaces().run(commands);

        Ok(
          surfaces
            .difference(was)
            .next()
            .as_ref()
            .map_or(Ready::NotYet, |_| Ready::Yes),
        )
      })
      .run(clock);

      match came {
        Outcome::Happened => self.wait_for_a_still_screen(programs).run(clock),
        Outcome::RanOut => Ok(Outcome::RanOut),
      }
    }
  }

  pub fn show_a_window(&self) -> Result<(), Never> {
    let mut programs = LocalPrograms;
    let clients = match self.query(Clients, &mut programs) {
      Ok(Some(clients)) => clients,
      Ok(None) => return Ok(()),
    };

    self.bring_forward(&mut programs, &clients)
  }

  fn bring_forward(
    &self,
    programs: &mut LocalPrograms,
    clients: &[console_compositor::Window],
  ) -> Result<(), Never> {
    let where_ = match clients.first() {
      Some(client) => client.workspace_named.clone(),
      None => return Ok(()),
    };
    let Ok(()) = self.focus_workspace(programs, &where_);
    let Ok(_still) = LiveClock::run(self.wait_for_a_still_screen(programs));

    Ok(())
  }

  fn focus_workspace(&self, programs: &mut LocalPrograms, workspace: &str) -> Result<(), Never> {
    let Ok(lua) = console_compositor::onto(workspace, console_compositor::Carrying::None);
    let Ok(_focused) = self.request(Request::Dispatch, &lua);
    let Ok(patience) = Schedule::asking_every(A_GOODBYE, Duration::from_millis(50));
    let Ok(there) =
      console_operating_system_waiting::clock::LiveClock::run(until_handed(patience, programs, |commands| {
        workspace_ready(self, commands, workspace)
      }));

    match there {
      Outcome::Happened => Ok(()),
      Outcome::RanOut => {
        console_core_logging::warn!("console-desktop: {workspace} never came to the front");

        Ok(())
      }
    }
  }

  pub fn focus_a_window(&self) -> Result<(), Never> {
    let Ok(windows) = self.query(Clients, &mut LocalPrograms);

    match windows.as_ref().and_then(|windows_2| windows_2.first()) {
      Some(window) => {
        let Ok(dispatcher) = console_compositor::WindowAction::Focus.dispatcher(&window.address);
        let Ok(_focused) = self.request(Request::Dispatch, &dispatcher);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn paint_the_background<TimeSource: Clock>(
    &self,
    picture: &Path,
    programs: &mut impl Programs,
  ) -> impl Effect<(), Never, TimeSource> {
    move |clock: &mut TimeSource| self.paint_with(picture, programs, clock)
  }

  fn paint_with(
    &self,
    picture: &Path,
    programs: &mut impl Programs,
    clock: &mut impl Clock,
  ) -> Result<(), Never> {
    match crate::open_regular(picture) {
      Ok((_file, _metadata)) => {}
      Err(_unavailable) => return Ok(()),
    }

    let Ok(patience) = Schedule::asking_every(A_PAINT, Duration::from_millis(250));
    let mut painting = (programs, String::new());
    let Ok(painted) = until_handed(patience, &mut painting, |state| {
      paint_step(self, picture, state)
    })
    .run(clock);
    let (programs_2, last) = painting;

    match painted {
      Outcome::Happened => {
        let Ok(_still) = self.wait_for_a_still_screen(programs_2).run(clock);

        Ok(())
      }
      Outcome::RanOut => {
        console_core_logging::warn!("the wallpaper was never painted: {last}");

        Ok(())
      }
    }
  }

  pub fn stop_the_bar(&self) -> Result<(), Never> {
    let Ok(bars) = self.talking_to(console_device_visibility::BAR);

    for bar in &bars {
      let Ok(()) = console_operating_system::program_lifetime::LocalSignals::run(
        console_operating_system::program_lifetime::signal(
          *bar,
          console_program_lifetime::Insistence::Ask,
        ),
      );
    }

    let Ok(patience) = Schedule::asking_every(A_GOODBYE, Duration::from_millis(50));
    let Ok(_went) = console_operating_system_waiting::clock::LiveClock::run(until(patience, || {
      let left = bars.iter().any(|bar| {
        let Ok(there) = still_there(*bar);

        there == Process::Present
      });

      Ok(Ready::from(!left))
    }));

    Ok(())
  }

  fn talking_to(&self, program: &str) -> Result<Vec<i32>, Never> {
    let socket = match self
      .environment
      .iter()
      .find(|(name, _)| name == "WAYLAND_DISPLAY")
    {
      Some(socket) => socket,
      None => return Ok(Vec::new()),
    };
    let wanted = DisplayProcess {
      program,
      variable: format!("WAYLAND_DISPLAY={}", socket.1),
    };
    let all = match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_directory("/proc"),
    ) {
      Ok(all) => all,
      Err(_unreadable) => return Ok(Vec::new()),
    };

    Ok(
      all
        .flatten()
        .flat_map(|found| {
          let Ok(pid) = wanted.at(&found.path());

          pid
        })
        .collect(),
    )
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn start_the_wallpaper<TimeSource: Clock>(
    &self,
    palette: &Path,
    programs: &mut impl Programs,
  ) -> impl Effect<Option<BoundToParent>, Never, TimeSource> {
    move |clock: &mut TimeSource| {
      let Ok(settings) =
        console_operating_system_palette::LocalPalette::run(console_device_palette::current_settings());

      self.start_wallpaper_with(palette, &settings, programs, clock)
    }
  }

  fn start_wallpaper_with(
    &self,
    palette: &Path,
    settings: &console_core_color::palette::ThemeSettings,
    programs: &mut impl Programs,
    clock: &mut impl Clock,
  ) -> Result<Option<BoundToParent>, Never> {
    let Ok(ground) = wallpaper_ground(palette, settings);

    match ground {
      Some(ground_2) => self.serve_ground(&ground_2, programs, clock),
      None => Ok(None),
    }
  }

  fn serve_ground(
    &self,
    ground: &str,
    programs: &mut impl Programs,
    clock: &mut impl Clock,
  ) -> Result<Option<BoundToParent>, Never> {
    let Ok(program) = InternalProgram::Paper.name();
    let Ok(mut asking) = self.command(program);
    asking.args(["serve", ground]);

    let daemon = match console_operating_system::Effect::run(alongside(), &mut asking) {
      Ok(daemon) => daemon,
      Err(cause) => {
        console_core_logging::warn!("console-desktop: starting the wallpaper: {cause}");

        return Ok(None);
      }
    };

    self.wait_for_ground(daemon, programs, clock)
  }

  fn wait_for_ground(
    &self,
    daemon: BoundToParent,
    programs: &mut impl Programs,
    clock: &mut impl Clock,
  ) -> Result<Option<BoundToParent>, Never> {
    let Ok(client) = InternalProgram::Paper.name();
    let Ok(mut clearing) = self.command(client);
    clearing.arg("query");

    let mut starting = (daemon, clearing, programs);
    let Ok(patience) = Schedule::asking_every(A_PAINT, Duration::from_millis(100));
    let Ok(painted) =
      until_handed(patience, &mut starting, |state| ground_painted(state)).run(clock);

    match painted {
      Outcome::Happened => {}
      Outcome::RanOut => {
        console_core_logging::warn!("console-desktop: the wallpaper never painted its ground");
      }
    }

    Ok(Some(starting.0))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn stop_the_wallpaper<TimeSource: Clock>(
    &self,
    wallpaper: Option<BoundToParent>,
    programs: &mut impl Programs,
  ) -> impl Effect<(), Never, TimeSource> {
    move |clock: &mut TimeSource| self.stop_wallpaper_with(wallpaper, programs, clock)
  }

  fn stop_wallpaper_with(
    &self,
    wallpaper: Option<BoundToParent>,
    programs: &mut impl Programs,
    clock: &mut impl Clock,
  ) -> Result<(), Never> {
    let mut daemon = match wallpaper {
      Some(daemon) => daemon,
      None => return Ok(()),
    };
    let Ok(still) = console_program_lifetime::LocalChildren::run(daemon.still());

    match still {
      Still::Running => {}
      Still::Ended => return Ok(()),
    }

    let Ok(program) = InternalProgram::Paper.name();
    let Ok(mut asking) = self.command(program);
    let _told = programs.capture(asking.arg("quit"));

    let Ok(patience) = Schedule::asking_every(A_GOODBYE, Duration::from_millis(50));
    let Ok(_went) = until_handed(patience, &mut daemon, wallpaper_ready).run(clock);

    drop(daemon);

    Ok(())
  }
}

fn workspace_ready(
  inside: &Inside,
  commands: &mut impl Programs,
  workspace: &str,
) -> Result<Ready, Never> {
  let Ok(now) = inside.query(ActiveWorkspace, commands);

  Ok(match now.flatten() {
    Some(active) => match active.named.as_str().cmp(workspace) {
      std::cmp::Ordering::Equal => Ready::Yes,
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Ready::NotYet,
    },
    None => Ready::NotYet,
  })
}

fn paint_step(
  inside: &Inside,
  picture: &Path,
  painting: &mut (&mut impl Programs, String),
) -> Result<Ready, Never> {
  let Ok(paper) = InternalProgram::Paper.name();
  let Ok(mut asking) = inside.command(paper);
  let told = painting.0.capture(asking.args(["img"]).arg(picture));

  paper_ready(told, &mut painting.1)
}

fn paper_ready(
  told: Result<std::process::Output, std::io::Error>,
  last: &mut String,
) -> Result<Ready, Never> {
  match told {
    Ok(done) => paper_status(&done, last),
    Err(_paper_unavailable) => {
      *last = "console-paper is not on this machine".to_string();

      Ok(Ready::Yes)
    }
  }
}

fn paper_status(done: &std::process::Output, last: &mut String) -> Result<Ready, Never> {
  match done.status.code() {
    Some(0) => Ok(Ready::Yes),
    Some(_) | None => {
      let Ok(said) = paper_error(&done.stderr);
      *last = said;

      Ok(Ready::NotYet)
    }
  }
}

fn paper_error(stderr: &[u8]) -> Result<String, Never> {
  Ok(match std::str::from_utf8(stderr) {
    Ok(text) => text.trim().to_string(),
    Err(cause) => format!("console-paper's error output is not UTF-8: {cause}"),
  })
}

struct DisplayProcess<'a> {
  program: &'a str,
  variable: String,
}

impl DisplayProcess<'_> {
  fn at(&self, at: &Path) -> Result<Option<i32>, Never> {
    let name = at.file_name().and_then(|called| called.to_str());
    let pid = match name.map(str::parse::<i32>) {
      Some(Ok(pid)) => pid,
      Some(Err(_not_a_pid)) => return Ok(None),
      None => return Ok(None),
    };
    self.named_process(at, pid)
  }

  fn named_process(&self, at: &Path, pid: i32) -> Result<Option<i32>, Never> {
    let named = match LocalFiles::run(console_operating_system_atomic_writes::filesystem::read_text(
      at.join("comm"),
    )) {
      Ok(named) => named,
      Err(_unreadable) => return Ok(None),
    };

    match Equality::from(named.trim() == self.program) {
      Equality::Equal => self.on_display(at, pid),
      Equality::Unequal => Ok(None),
    }
  }

  fn on_display(&self, at: &Path, pid: i32) -> Result<Option<i32>, Never> {
    let held = match LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
      at.join("environ"),
    )) {
      Ok(held) => held,
      Err(_unreadable) => return Ok(None),
    };

    Ok(
      held
        .split(|byte| *byte == 0)
        .any(|said| said == self.variable.as_bytes())
        .then_some(pid),
    )
  }
}

fn wallpaper_ground(
  palette: &Path,
  settings: &console_core_color::palette::ThemeSettings,
) -> Result<Option<String>, Never> {
  let text = match LocalFiles::run(console_operating_system_atomic_writes::read_text(palette)) {
    Ok(text) => text,
    Err(cause) => {
      console_core_logging::warn!("console-desktop: {}: {cause}", palette.display());

      return Ok(None);
    }
  };

  match console_core_color::palette::with_theme(&text, settings) {
    Ok(colors) => night_color(palette, &colors),
    Err(cause) => {
      console_core_logging::warn!("console-desktop: wearing the palette: {cause}");

      Ok(None)
    }
  }
}

fn night_color(
  palette: &Path,
  colors: &std::collections::BTreeMap<String, String>,
) -> Result<Option<String>, Never> {
  match colors.get("night") {
    Some(ground) => Ok(Some(ground.clone())),
    None => {
      console_core_logging::warn!("console-desktop: {} has no night color", palette.display());

      Ok(None)
    }
  }
}

fn ground_painted<P: Programs>(
  starting: &mut (BoundToParent, Command, &mut P),
) -> Result<Ready, Never> {
  let Ok(still) = console_program_lifetime::LocalChildren::run(starting.0.still());

  match still {
    Still::Ended => Ok(Ready::Yes),
    Still::Running => painted_answer(starting.2, &mut starting.1),
  }
}

fn painted_answer(processes: &mut impl Programs, clearing: &mut Command) -> Result<Ready, Never> {
  let answered = processes.capture(clearing).is_ok_and(|done| {
    matches!(
      (done.status.success(), done.stdout.is_empty()),
      (true, false)
    )
  });

  Ok(Ready::from(answered))
}

fn wallpaper_ready(daemon: &mut BoundToParent) -> Result<Ready, Never> {
  let Ok(still) = console_program_lifetime::LocalChildren::run(daemon.still());

  Ok(match still {
    Still::Running => Ready::NotYet,
    Still::Ended => Ready::Yes,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::fs::PermissionsExt;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn capture_output_only_replaces_a_known_display_after_the_target_arrives() {
    for (names, expected) in [
      (vec![], CaptureOutput::Waiting),
      (vec!["Virtual-1"], CaptureOutput::Waiting),
      (vec![HEADLESS, "DP-1"], CaptureOutput::Waiting),
      (vec![HEADLESS, "Virtual-1", "DP-1"], CaptureOutput::Waiting),
      (
        vec![HEADLESS, "Virtual-1"],
        CaptureOutput::Replace("Virtual-1"),
      ),
      (
        vec!["WAYLAND-1", HEADLESS],
        CaptureOutput::Replace("WAYLAND-1"),
      ),
      (vec![HEADLESS], CaptureOutput::Alone),
    ] {
      let names = names.into_iter().map(String::from).collect();
      let Ok(state) = capture_output(&names);
      assert_eq!(state, expected);
    }
  }

  fn executable(at: &Path, script: &str) -> Result<(), Failure> {
    LocalFiles::run(console_operating_system_atomic_writes::whole_with_permissions(
      at,
      script.as_bytes(),
      std::fs::Permissions::from_mode(0o755),
    ))?;

    Ok(())
  }

  fn paper_script(here: &std::path::Path) -> Result<std::path::PathBuf, Failure> {
    executable(
      &here.join("console-paper"),
      r#"#!/bin/sh
case "$1" in
    serve)
        printf '%s' "$WAYLAND_DISPLAY" > "$HOME/display"
        printf '%s' "$2" > "$HOME/ground"
        while [ ! -f "$HOME/stop" ]; do sleep 0.01; done
        sleep 0.2
        printf done > "$HOME/exited"
        ;;
    quit) touch "$HOME/stop" ;;
    query)
        [ -f "$HOME/ground" ] || exit 1
        cat "$HOME/ground"
        ;;
    *) exit 1 ;;
esac
"#,
    )?;
    let palette = here.join("palette.sh");
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &palette,
      b"night=191724\n",
    ))?;

    Ok(palette)
  }

  fn stop_started(inside: &Inside, palette: &std::path::Path) -> Result<i32, Failure> {
    let settings = console_core_color::palette::ThemeSettings::default();
    let Ok(mut clock) = LiveClock::started();
    let wallpaper =
      inside.start_wallpaper_with(palette, &settings, &mut LocalPrograms, &mut clock)?;
    let daemon = wallpaper.ok_or("the wallpaper was not started")?;
    let pid = daemon.id()?;
    let Ok(raw_pid) = console_core_number_conversion::fitted::<_, i32>(pid);
    LiveClock::run(inside.stop_the_wallpaper(Some(daemon), &mut LocalPrograms))?;

    Ok(raw_pid)
  }

  fn wallpaper_files(here: &std::path::Path) -> Result<(String, String, String), Failure> {
    let display = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(here.join("display")),
    )?;
    let ground = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(here.join("ground")),
    )?;
    let exited = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(here.join("exited")),
    )?;

    Ok((display, ground, exited))
  }

  #[test]
  fn the_wallpaper_process_exits_before_its_compositor_can_be_stopped() -> Result<(), Failure> {
    let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("wallpaper-exit"),
    )?;
    let palette = paper_script(&here)?;
    let Ok(inside) = Inside::new(
      vec![
        (
          "PATH".to_string(),
          format!("{}:/usr/bin:/bin", here.display()),
        ),
        ("HOME".to_string(), here.display().to_string()),
      ],
      Instance {
        socket: "wayland-wallpaper-test",
        signature: "wallpaper-test",
      },
    );
    let raw_pid = stop_started(&inside, &palette)?;
    let (display, ground, exited) = wallpaper_files(&here)?;

    assert_eq!(display, "wayland-wallpaper-test");
    assert_eq!(ground, "191724");
    assert_eq!(exited, "done");
    assert_eq!(still_there(raw_pid), Ok(Process::Gone));

    Ok(())
  }

  #[test]
  fn a_session_without_a_wallpaper_never_sends_a_kill_to_another_daemon() -> Result<(), Failure> {
    let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("wallpaper-absent"),
    )?;
    executable(
      &here.join("console-paper"),
      "#!/bin/sh\nprintf called > \"$HOME/called\"\n",
    )?;
    let Ok(inside) = Inside::new(
      vec![
        ("PATH".to_string(), here.display().to_string()),
        ("HOME".to_string(), here.display().to_string()),
      ],
      Instance {
        socket: "wayland-wallpaper-test",
        signature: "wallpaper-test",
      },
    );

    LiveClock::run(inside.stop_the_wallpaper(None, &mut LocalPrograms))?;

    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(here.join("called")),
    ) {
      Ok(_) => return Err(Box::from("a wallpaper daemon was unexpectedly called")),
      Err(fault) => assert_eq!(fault.kind(), std::io::ErrorKind::NotFound),
    }

    Ok(())
  }
}
