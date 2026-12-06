//! Connecting to the nested compositor, and looking at what it has.
//!
//! The wallpaper belongs to the caller, not the delayed session script. A
//! short check can finish before that script reaches the daemon, leaving
//! teardown asking a socket that does not exist yet and a daemon starting
//! just as its compositor closes. Starting it here makes its lifetime a
//! handle: it is bound to this process, and stopped and reaped before the
//! compositor. A socket disappearing is not proof that its process exited.

use console_core_atomic_writes::LocalFiles;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use console_compositor::{ActiveWorkspace, Clients, Layers, Monitors, Query, Question, Request};
use console_core_external_programs::{Effect, LocalPrograms, Programs};
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_operating_system_linux::program_lifetime::{BoundToParent, alongside};
use console_program_lifetime::Still;
use console_screen::Screen;
use console_waiting::clock::{Clock, LiveClock};
use console_waiting::{Ready, Schedule, until, until_handed};

use crate::{Process, nested, process_presence};

pub const A_SCREEN: Duration = Duration::from_secs(12);

pub const SOMETHING: Duration = Duration::from_secs(20);

pub const A_GOODBYE: Duration = Duration::from_secs(3);

pub const A_MONITOR: Duration = Duration::from_secs(5);

pub const A_STILL_SCREEN: Duration = Duration::from_secs(3);

pub const A_PAINT: Duration = Duration::from_secs(8);

const HEADLESS: &str = "HEADLESS-1";

const WINDOWED: &str = "WAYLAND-1";

pub use console_waiting::Outcome;

fn still_there(pid: i32) -> Result<Process, Never> {
  match rustix::process::Pid::from_raw(pid) {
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
    self.in_environment(Command::new(program))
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
      match console_core_external_programs::LocalPrograms::run(console_compositor::query_text(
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

    console_core_external_programs::LocalPrograms::run(console_compositor::request_with(
      telling, what, lua,
    ))
  }

  #[must_use]
  pub fn wait_for_screen<TimeSource: Clock>(
    &self,
    name: &str,
    programs: &mut impl Programs,
  ) -> impl Effect<Outcome, Never, TimeSource> {
    let Ok(patience) = Schedule::asking_every(A_SCREEN, Duration::from_millis(250));

    until(patience, move || {
      let Ok(mut asking) = self.command("grim");
      let taken = programs.capture(asking.args(["-o", name, "-"]));

      Ok(
        match ::core::primitive::bool::then_some(
          taken.is_ok_and(|done| done.status.success()),
          (),
        ) {
          ::core::option::Option::Some(()) => Ready::Yes,
          ::core::option::Option::None => Ready::NotYet,
        },
      )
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

  fn wait_for_monitors(&self, named: &str, want: Ready) -> Result<Outcome, Never> {
    let Ok(patience) = Schedule::asking_every(A_MONITOR, Duration::from_millis(50));

    console_waiting::clock::LiveClock::run(until(patience, || {
      let Ok(monitors) = self.monitor_names();

      Ok(
        match ::core::primitive::bool::then_some(
          monitors.contains(named) == (want == Ready::Yes),
          (),
        ) {
          ::core::option::Option::Some(()) => Ready::Yes,
          ::core::option::Option::None => Ready::NotYet,
        },
      )
    }))
  }

  pub fn make_the_screen(&self, screen: &Screen) -> Result<Outcome, Never> {
    let Ok(control) = self.control();
    let Ok(created) = console_core_external_programs::LocalPrograms::run(
      console_compositor::session::create_headless(control),
    );

    match created {
      console_compositor::DispatchResult::Success => {}
      console_compositor::DispatchResult::Failure(reason) => {
        console_core_logging::warn!("console-desktop: could not create {HEADLESS}: {reason}");
      }
    }

    let Ok(arrived) = self.wait_for_monitors(HEADLESS, Ready::Yes);

    match arrived {
      Outcome::Happened => {}
      Outcome::RanOut => eprintln!("console-desktop: {HEADLESS} never appeared"),
    }

    let Ok(made) = nested::made_headless(screen);
    let Ok(_said) = self.request(Request::Script, &made);
    let Ok(sized) = self.wait_for_mode(screen);

    match sized {
      Outcome::Happened => {}
      Outcome::RanOut => {
        eprintln!("console-desktop: {HEADLESS} never took the mode it was given");
      }
    }

    let Ok(disable) = console_compositor::lua::disable_monitor(WINDOWED);
    let Ok(_disabled) = self.request(Request::Script, &disable);
    let Ok(alone) = self.wait_for_monitors(WINDOWED, Ready::NotYet);

    match alone {
      Outcome::Happened => {}
      Outcome::RanOut => eprintln!("console-desktop: {WINDOWED} would not go away"),
    }

    Ok(match (arrived, sized, alone) {
      (Outcome::Happened, Outcome::Happened, Outcome::Happened) => Outcome::Happened,
      (
        Outcome::RanOut,
        Outcome::Happened | Outcome::RanOut,
        Outcome::Happened | Outcome::RanOut,
      )
      | (Outcome::Happened, Outcome::RanOut, Outcome::Happened | Outcome::RanOut)
      | (Outcome::Happened, Outcome::Happened, Outcome::RanOut) => Outcome::RanOut,
    })
  }

  fn wait_for_mode(&self, screen: &Screen) -> Result<Outcome, Never> {
    let (wide, tall) = (screen.mode.width, screen.mode.height);
    let Ok(patience) = Schedule::asking_every(A_MONITOR, Duration::from_millis(50));

    console_waiting::clock::LiveClock::run(until(patience, || {
      let Ok(monitors) = self.monitors();

      let took = monitors.iter().any(|monitor| {
        monitor.named == HEADLESS && monitor.size == Some((i64::from(wide), i64::from(tall)))
      });

      Ok(match ::core::primitive::bool::then_some(took, ()) {
        ::core::option::Option::Some(()) => Ready::Yes,
        ::core::option::Option::None => Ready::NotYet,
      })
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

  #[must_use]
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

      Ok(match ::core::primitive::bool::then_some(same, ()) {
        ::core::option::Option::Some(()) => Ready::Yes,
        ::core::option::Option::None => Ready::NotYet,
      })
    })
  }

  #[must_use]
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
        on.extend(surfaces.into_iter().filter_map(|surface| surface.address));
      }
      None => {}
    }

    Ok(on)
  }

  #[must_use]
  pub fn wait_for_something<TimeSource: Clock>(
    &self,
    was: &BTreeSet<String>,
    programs: &mut impl Programs,
  ) -> impl Effect<Outcome, Never, TimeSource> {
    let Ok(patience) = Schedule::asking_every(SOMETHING, Duration::from_millis(100));
    move |clock: &mut TimeSource| {
      let Ok(came) = until_handed(patience, programs, |commands| {
        let Ok(surfaces) = self.surfaces().run(commands);

        Ok(match surfaces.difference(was).next() {
          Some(_) => Ready::Yes,
          None => Ready::NotYet,
        })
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

    let where_ = match clients.first() {
      Some(client) => client.workspace_named.clone(),
      None => return Ok(()),
    };

    let workspace = where_.as_str();

    let Ok(lua) = console_compositor::onto(workspace, console_compositor::Carrying::None);
    let Ok(_focused) = self.request(Request::Dispatch, &lua);
    let Ok(patience) = Schedule::asking_every(A_GOODBYE, Duration::from_millis(50));
    let Ok(there) = console_waiting::clock::LiveClock::run(until_handed(
      patience,
      &mut programs,
      |commands| {
        let Ok(now) = self.query(ActiveWorkspace, commands);

        Ok(match now.flatten() {
          Some(active) => match active.named.as_str().cmp(workspace) {
            std::cmp::Ordering::Equal => Ready::Yes,
            std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Ready::NotYet,
          },
          None => Ready::NotYet,
        })
      },
    ));

    match there {
      Outcome::Happened => {}
      Outcome::RanOut => eprintln!("console-desktop: {workspace} never came to the front"),
    }

    let Ok(_still) = LiveClock::run(self.wait_for_a_still_screen(&mut programs));

    Ok(())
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

  #[must_use]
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
    let Ok(painted) = until_handed(patience, &mut painting, |(commands, last)| {
      let Ok(paper) = InternalProgram::Paper.name();
      let Ok(mut asking) = self.command(paper);
      let told = commands.capture(asking.args(["img"]).arg(picture));

      Ok(match told {
        Ok(done) => match done.status.code() {
          Some(0) => Ready::Yes,
          Some(_) | None => {
            *last = match std::str::from_utf8(&done.stderr) {
              Ok(text) => text.trim().to_string(),
              Err(fault) => format!("console-paper's error output is not UTF-8: {fault}"),
            };

            Ready::NotYet
          }
        },
        Err(_paper_unavailable) => {
          *last = "console-paper is not on this machine".to_string();

          Ready::Yes
        }
      })
    })
    .run(clock);
    let (programs_2, last) = painting;

    match painted {
      Outcome::Happened => {
        let Ok(_still) = self.wait_for_a_still_screen(programs_2).run(clock);
      }
      Outcome::RanOut => console_core_logging::warn!("the wallpaper was never painted: {last}"),
    }

    Ok(())
  }

  pub fn stop_the_bar(&self) -> Result<(), Never> {
    let Ok(bars) = self.talking_to(console_onscreen::BAR);

    for bar in &bars {
      let Ok(()) = console_operating_system_linux::program_lifetime::LocalSignals::run(
        console_operating_system_linux::program_lifetime::signal(
          *bar,
          rustix::process::Signal::TERM,
        ),
      );
    }

    let Ok(patience) = Schedule::asking_every(A_GOODBYE, Duration::from_millis(50));
    let Ok(_went) = console_waiting::clock::LiveClock::run(until(patience, || {
      let left = bars.iter().any(|bar| {
        let Ok(there) = still_there(*bar);

        there == Process::Present
      });

      Ok(match ::core::primitive::bool::then_some(left, ()) {
        ::core::option::Option::Some(()) => Ready::NotYet,
        ::core::option::Option::None => Ready::Yes,
      })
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

    let wanted = format!("WAYLAND_DISPLAY={}", socket.1);

    let all = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_directory("/proc"),
    ) {
      Ok(all) => all,
      Err(_unreadable) => return Ok(Vec::new()),
    };

    Ok(
      all
        .flatten()
        .filter_map(|found| {
          let at = found.path();

          let called = at.file_name()?;
          let said = called.to_str()?;

          let pid = match said.parse::<i32>() {
            Ok(pid) => pid,
            Err(_not_a_pid) => return None,
          };

          let named = match console_core_atomic_writes::LocalFiles::run(
            console_core_atomic_writes::filesystem::read_text(at.join("comm")),
          ) {
            Ok(named) => named,
            Err(_unreadable) => return None,
          };

          match ::core::primitive::bool::then_some(named.trim() == program, ()) {
            ::core::option::Option::Some(()) => {}
            ::core::option::Option::None => return None,
          }

          let held = match console_core_atomic_writes::LocalFiles::run(
            console_core_atomic_writes::filesystem::read(at.join("environ")),
          ) {
            Ok(held) => held,
            Err(_unreadable) => return None,
          };

          held
            .split(|byte| *byte == 0)
            .any(|said_2| said_2 == wanted.as_bytes())
            .then_some(pid)
        })
        .collect(),
    )
  }

  #[must_use]
  pub fn start_the_wallpaper<TimeSource: Clock>(
    &self,
    palette: &Path,
    programs: &mut impl Programs,
  ) -> impl Effect<Option<BoundToParent>, Never, TimeSource> {
    move |clock: &mut TimeSource| self.start_wallpaper_with(palette, programs, clock)
  }

  fn start_wallpaper_with(
    &self,
    palette: &Path,
    programs: &mut impl Programs,
    clock: &mut impl Clock,
  ) -> Result<Option<BoundToParent>, Never> {
    let palette_text = match LocalFiles::run(console_core_atomic_writes::read_text(palette)) {
      Ok(text) => text,
      Err(fault) => {
        console_core_logging::warn!("console-desktop: {}: {fault}", palette.display());
        return Ok(None);
      }
    };

    let night = palette_text
      .lines()
      .find_map(|line| line.strip_prefix("night="));
    let ground = match night {
      Some(ground) => ground,
      None => {
        console_core_logging::warn!("console-desktop: {} has no night color", palette.display());
        return Ok(None);
      }
    };

    let Ok(program) = InternalProgram::Paper.name();
    let Ok(mut asking) = self.command(program);
    asking.args(["serve", ground]);

    let daemon = match console_operating_system_linux::Effect::run(alongside(), &mut asking) {
      Ok(daemon) => daemon,
      Err(fault) => {
        console_core_logging::warn!("console-desktop: starting the wallpaper: {fault}");

        return Ok(None);
      }
    };

    let Ok(client) = InternalProgram::Paper.name();
    let Ok(mut clearing) = self.command(client);
    clearing.arg("query");

    let mut starting = (daemon, clearing, programs);
    let Ok(patience) = Schedule::asking_every(A_PAINT, Duration::from_millis(100));
    let Ok(painted) = until_handed(
      patience,
      &mut starting,
      |(daemon_2, clearing_2, processes)| {
        let Ok(still) =
          console_operating_system_linux::program_lifetime::LocalChildren::run(daemon_2.still());

        Ok(match still {
          Still::Ended => Ready::Yes,
          Still::Running => match ::core::primitive::bool::then_some(
            processes
              .capture(clearing_2)
              .is_ok_and(|done| done.status.success() && !done.stdout.is_empty()),
            (),
          ) {
            ::core::option::Option::Some(()) => Ready::Yes,
            ::core::option::Option::None => Ready::NotYet,
          },
        })
      },
    )
    .run(clock);

    match painted {
      Outcome::Happened => {}
      Outcome::RanOut => {
        console_core_logging::warn!("console-desktop: the wallpaper never painted its ground");
      }
    }

    Ok(Some(starting.0))
  }

  #[must_use]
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
    let Ok(still) =
      console_operating_system_linux::program_lifetime::LocalChildren::run(daemon.still());

    match still {
      Still::Running => {}
      Still::Ended => return Ok(()),
    }

    let Ok(program) = InternalProgram::Paper.name();
    let Ok(mut asking) = self.command(program);
    let _told = programs.capture(asking.arg("quit"));

    let Ok(patience) = Schedule::asking_every(A_GOODBYE, Duration::from_millis(50));
    let Ok(_went) = until_handed(patience, &mut daemon, |daemon_2| {
      let Ok(still_2) =
        console_operating_system_linux::program_lifetime::LocalChildren::run(daemon_2.still());

      Ok(match still_2 {
        Still::Running => Ready::NotYet,
        Still::Ended => Ready::Yes,
      })
    })
    .run(clock);

    drop(daemon);

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::fs::PermissionsExt;

  type Failure = Box<dyn std::error::Error>;

  fn executable(at: &Path, script: &str) -> Result<(), Failure> {
    LocalFiles::run(console_core_atomic_writes::whole_with_permissions(
      at,
      script.as_bytes(),
      std::fs::Permissions::from_mode(0o755),
    ))?;

    Ok(())
  }

  #[test]
  fn the_wallpaper_process_exits_before_its_compositor_can_be_stopped() -> Result<(), Failure> {
    let here = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("wallpaper-exit"),
    )?;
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
    LocalFiles::run(console_core_atomic_writes::whole(
      &palette,
      b"night=ground-from-test\n",
    ))?;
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

    let wallpaper = LiveClock::run(inside.start_the_wallpaper(&palette, &mut LocalPrograms))?;
    let daemon = wallpaper.ok_or("the wallpaper was not started")?;
    let pid = daemon.id()?;
    let Ok(raw_pid) = console_core_number_conversion::fitted::<_, i32>(pid);
    LiveClock::run(inside.stop_the_wallpaper(Some(daemon), &mut LocalPrograms))?;
    let display = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(here.join("display")),
    )?;
    let ground = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(here.join("ground")),
    )?;
    let exited = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(here.join("exited")),
    )?;

    assert_eq!(display, "wayland-wallpaper-test");
    assert_eq!(ground, "ground-from-test");
    assert_eq!(exited, "done");
    assert_eq!(still_there(raw_pid), Ok(Process::Gone));

    Ok(())
  }

  #[test]
  fn a_session_without_a_wallpaper_never_sends_a_kill_to_another_daemon() -> Result<(), Failure> {
    let here = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("wallpaper-absent"),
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

    match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(here.join("called")),
    ) {
      Ok(_) => return Err(Box::from("a wallpaper daemon was unexpectedly called")),
      Err(fault) => assert_eq!(fault.kind(), std::io::ErrorKind::NotFound),
    }

    Ok(())
  }
}
