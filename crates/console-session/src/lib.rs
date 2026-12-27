//! Which session has the screen, and how the machine gets to the other one.
//!
//! Two sessions live on this device. The desktop is Hyprland and everything in
//! this repository; Game Mode is Steam, and the machine leaves for it entirely
//! rather than running it in a window. The left Legion button goes there, and
//! the same button held comes back.
//!
//! What is here is the deciding. Whether a press does anything at all, and in
//! what order the steps happen when it does. Neither of those needed a machine
//! to be worked out and neither of them could be asked without one, because
//! both lived in a shell script.
//!
//! The login backend chooses a Wayland session entry. The switch backend
//! observes the active session and supplies the command for a handoff.
//!
//! `run_each` also times what it runs, because this is the longest wait on the
//! device. A switch usually does not get to write its line: the session going
//! down takes the program writing it with it. The incoming session writes
//! `session`/`starting`, which measures the wait the player sees.

pub mod radio;
pub mod reaching;
pub mod switching_compositor;

pub use console_session_contract::{DESKTOP_ENTRY, LoginBackend};
#[cfg(feature = "plasma")]
pub use console_session_plasma::PlasmaLogin;

#[must_use = "this effect does nothing until it is run"]
pub fn next_entry<Dependency: LoginBackend>() -> impl Effect<String, Never, Dependency> {
  LoginBackend::next_entry
}

pub trait SwitchBackend {
  fn current(&mut self) -> Result<Session, Never>;

  fn switch_command(&self, to: Session) -> Result<Vec<String>, Never>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn current<Dependency: SwitchBackend>() -> impl Effect<Session, Never, Dependency> {
  SwitchBackend::current
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
pub enum Session {
  #[words(going = "back to the desktop")]
  Desktop,
  #[words(going = "to game mode")]
  Game,
}

impl Session {
  pub fn buttons(self) -> Result<Option<&'static str>, Never> {
    Ok(match self {
      Session::Desktop => None,
      Session::Game => Some("game"),
    })
  }
}

pub fn worth_going(now: Session, to: Session) -> Result<Going, Never> {
  Ok(match (now, to) {
    (Session::Game, Session::Desktop) | (Session::Desktop, Session::Game) => Going::Worth,
    (Session::Game, Session::Game) | (Session::Desktop, Session::Desktop) => Going::Already,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Going {
  Worth,
  Already,
}

pub fn steps(
  now: Session,
  to: Session,
  switch: impl FnOnce(Session) -> Result<Vec<String>, Never>,
) -> Result<Vec<Vec<String>>, Never> {
  let Ok(worth) = worth_going(now, to);

  match worth {
    Going::Already => return Ok(Vec::new()),
    Going::Worth => {}
  }

  let mut steps = Vec::new();

  let Ok(buttons) = to.buttons();

  match buttons {
    Some(profile) => steps.push(vec!["controller-profile".to_string(), profile.to_string()]),
    None => {}
  }

  let Ok(command) = switch(to);
  steps.push(command);

  Ok(steps)
}

pub const HANDED_OVER: [&str; 5] = [
  console_compositor::session::DISPLAY,
  console_compositor::session::SIGNATURE,
  "XDG_CURRENT_DESKTOP",
  "XDG_SESSION_TYPE",
  "XDG_RUNTIME_DIR",
];

pub const TARGET: &str = "console.target";

pub fn startup_commands() -> Result<Vec<Vec<String>>, Never> {
  let Ok(mut handing) = Program::Systemctl.arguments(&["--user", "import-environment"]);

  handing.extend(HANDED_OVER.iter().map(|name| (*name).to_string()));
  let Ok(mut clearing) = Program::Systemctl.arguments(&["--user", "unset-environment"]);
  clearing.push(console_compositor::native::CONTROL_ENV.to_string());
  let Ok(switch_path) = switching_compositor::socket().run(&mut console_core_places::LocalPlaces);

  match switch_path {
    Some(_socket) => handing.push(switching_compositor::SOCKET.to_owned()),
    None => clearing.push(switching_compositor::SOCKET.to_owned()),
  }

  let Ok(scale) = InternalProgram::Scale.path();

  Ok(vec![
    handing,
    clearing,
    vec![scale.to_string(), "apply".to_string()],
    vec![
      "systemctl".to_string(),
      "--user".to_string(),
      "restart".to_string(),
      "--no-block".to_string(),
      TARGET.to_string(),
    ],
  ])
}

use std::io;
use std::process::{Command, ExitStatus};

use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_words::Words;
pub use console_program_lifetime::Effect;
use console_program_lifetime::wait_for_exit;
use console_response_times::{LocalTiming, Wait, Waiting};

pub trait SessionCommands {
  fn start_timing(&mut self, what: &str) -> Result<Waiting, Never>;

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus>;

  fn mark(&mut self, waiting: &mut Waiting, program: &str) -> Result<(), Never>;

  fn finish(&mut self, waiting: Waiting) -> Result<(), Never>;
}

pub struct LocalSessionCommands;

impl LocalSessionCommands {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl SessionCommands for LocalSessionCommands {
  fn start_timing(&mut self, what: &str) -> Result<Waiting, Never> {
    LocalTiming::run(Waiting::on(Wait {
      who: "session",
      what,
    }))
  }

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    wait_for_exit().run(command)
  }

  fn mark(&mut self, waiting: &mut Waiting, program: &str) -> Result<(), Never> {
    LocalTiming::run(waiting.mark(program))
  }

  fn finish(&mut self, waiting: Waiting) -> Result<(), Never> {
    let Ok(()) = LocalTiming::run(waiting.finish());
    console_response_times::LocalJournal::run(console_response_times::flush())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn run_each<'request, Dependency: SessionCommands>(
  what: &'request str,
  steps: &'request [Vec<String>],
) -> impl Effect<(), Never, Dependency> + 'request {
  move |commands: &mut Dependency| execute(what, steps, commands)
}

#[cfg_attr(
  dylint_lib = "explicit029_no_asking_per_item",
  allow(
    explicit029_no_asking_per_item,
    reason = "the list is programs: each step is a different arguments and the whole of what this does is run them in order, stopping at the first that says no"
  )
)]
enum Ran {
  Continue,
  Stop,
}

fn execute(
  what: &str,
  steps: &[Vec<String>],
  commands: &mut impl SessionCommands,
) -> Result<(), Never> {
  let Ok(mut waiting) = commands.start_timing(what);

  for arguments in steps {
    let Ok(kept) = run_step(arguments, commands, &mut waiting);

    match kept {
      Ran::Continue => {}
      Ran::Stop => return Ok(()),
    }
  }

  commands.finish(waiting)
}

fn run_step(
  arguments: &[String],
  commands: &mut impl SessionCommands,
  waiting: &mut Waiting,
) -> Result<Ran, Never> {
  match arguments.split_first() {
    Some((program, rest)) => ran(program, rest, commands, waiting),
    None => Ok(Ran::Continue),
  }
}

fn ran(
  program: &str,
  rest: &[String],
  commands: &mut impl SessionCommands,
  waiting: &mut Waiting,
) -> Result<Ran, Never> {
  let Ok(mut starting) = console_core_external_programs::command_for(program);

  starting.args(rest);
  let Ok(()) = console_response_times::not_a_press(&mut starting);

  match commands.wait(&mut starting) {
    Ok(how) => marked(program, how, commands, waiting),
    Err(why) => {
      console_core_logging::warn!("no {program} to run: {why}");

      Ok(Ran::Stop)
    }
  }
}

fn marked(
  program: &str,
  how: ExitStatus,
  commands: &mut impl SessionCommands,
  waiting: &mut Waiting,
) -> Result<Ran, Never> {
  match how.code() {
    Some(0) => {
      let Ok(plainly) = plainly(program);
      let Ok(()) = commands.mark(waiting, &plainly);

      Ok(Ran::Continue)
    }
    Some(_) | None => {
      console_core_logging::warn!("{program} said {how}");

      Ok(Ran::Stop)
    }
  }
}

pub fn plainly(program: &str) -> Result<String, Never> {
  Ok(match program.rsplit_once('/') {
    Some((_, name)) => name.to_string(),
    None => program.to_string(),
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn run<Dependency: SessionCommands>(
  now: Session,
  to: Session,
  backend: &impl SwitchBackend,
) -> impl Effect<(), Never, Dependency> {
  move |commands: &mut Dependency| {
    let Ok(going) = to.going();
    let Ok(steps) = steps(now, to, |destination| backend.switch_command(destination));
    run_each(going, &steps).run(commands)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  fn switch(to: Session) -> Result<Vec<String>, Never> {
    Ok(match to {
      Session::Desktop => vec!["switcher".to_string(), "desktop".to_string()],
      Session::Game => vec!["switcher".to_string(), "game".to_string()],
    })
  }

  #[test]
  fn a_step_is_written_down_under_the_name_of_the_program_and_not_its_path() {
    let Ok(path) = plainly("/usr/local/bin/session-switcher");
    let Ok(name) = plainly("systemctl");

    assert_eq!(path, "session-switcher");
    assert_eq!(name, "systemctl");
  }

  #[test]
  fn each_way_across_says_which_way_it_was_going() {
    let Ok(back) = Session::Desktop.going();
    let Ok(away) = Session::Game.going();

    assert_ne!(back, away);
  }

  #[test]
  fn neither_way_to_a_session_acts_when_the_machine_is_already_in_it() {
    let Ok(in_game) = worth_going(Session::Game, Session::Game);
    let Ok(on_the_desktop) = worth_going(Session::Desktop, Session::Desktop);
    let Ok(game_steps) = steps(Session::Game, Session::Game, switch);
    let Ok(desktop_steps) = steps(Session::Desktop, Session::Desktop, switch);

    assert_eq!(in_game, Going::Already);
    assert_eq!(on_the_desktop, Going::Already);
    assert_eq!(game_steps, Vec::<Vec<String>>::new());
    assert_eq!(desktop_steps, Vec::<Vec<String>>::new());
  }

  #[test]
  fn the_pad_is_a_gamepad_again_before_the_switcher_is_asked() {
    let Ok(steps) = steps(Session::Desktop, Session::Game, switch);

    assert_eq!(
      steps.first(),
      Some(&vec!["controller-profile".to_string(), "game".to_string()])
    );
    assert_eq!(
      steps.get(1),
      Some(&vec!["switcher".to_string(), "game".to_string()])
    );
  }

  #[test]
  fn coming_back_does_not_reach_for_the_controller() {
    let Ok(steps) = steps(Session::Game, Session::Desktop, switch);

    assert_eq!(steps, vec![vec!["switcher", "desktop"]]);
  }

  fn the_desktop() -> Result<(u32, Vec<String>), Box<dyn Error>> {
    let Ok(starting) = startup_commands();

    let desktop = (0..)
      .zip(starting)
      .find(|(_, step)| step.last().map(String::as_str) == Some(TARGET))
      .ok_or("nothing in the session starts the desktop")?;

    Ok(desktop)
  }

  #[test]
  fn the_compositor_is_handed_over_before_anything_is_started() -> Result<(), Box<dyn Error>> {
    let Ok(starting) = startup_commands();
    let handing = starting.first().ok_or("the session starts nothing")?;
    let (desktop, _) = the_desktop()?;

    assert_eq!(
      handing.get(2).map(String::as_str),
      Some("import-environment")
    );
    assert!(handing.contains(&"HYPRLAND_INSTANCE_SIGNATURE".to_string()));
    assert!(
      desktop > 0,
      "the desktop starts before it is told where it is"
    );

    Ok(())
  }

  #[test]
  fn the_desktop_is_restarted_and_never_merely_started() -> Result<(), Box<dyn Error>> {
    let (_, step) = the_desktop()?;

    assert!(step.contains(&"restart".to_string()));
    assert!(!step.contains(&"start".to_string()));

    Ok(())
  }

  #[test]
  fn the_screen_is_put_back_to_its_size_before_the_desktop_is_started()
  -> Result<(), Box<dyn Error>> {
    let Ok(starting) = startup_commands();
    let Ok(scale) = InternalProgram::Scale.path();
    let (at, step) = (0..)
      .zip(&starting)
      .find(|(_, step)| step.first().map(String::as_str) == Some(scale))
      .ok_or("nothing puts the screen back to the size it was left at")?;
    let (desktop, _) = the_desktop()?;

    assert_eq!(step.get(1).map(String::as_str), Some("apply"));
    assert!(
      at < desktop,
      "the desktop is drawn before the screen is the right size"
    );

    Ok(())
  }
}
