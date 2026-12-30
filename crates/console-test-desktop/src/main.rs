//! The Legion Go's desktop, running on this machine, in a window.
//!
//! ```text
//! console-desktop verify     does the compositor config still parse
//! console-desktop run        the desktop, nested, at the device's size
//! console-desktop shot FILE  a picture of it, once the screen has stopped
//!                            changing, or --settle N seconds after
//! console-desktop shot FILE --bare   the same, without a ground to paint
//! console-desktop shot FILE --until AT   and not before AT has a line in it
//! console-desktop shot FILE --press S   once the screen is still, run S
//!                            inside, and do not go on until it has finished
//! console-desktop pressing AT --then C  once AT has been drawn to by a panel
//!                            holding the keyboard, press C, and not return
//!                            until it has been drawn to again
//! console-desktop shot FILE --clients AT what windows it had, written to AT
//! console-desktop shot FILE --monitors AT what screen it was, written to AT
//! console-desktop describe --open C --until AT [--press S]
//!                            C alone and headless, until it has described
//!                            itself to AT and S has been drawn; no picture
//! console-desktop probe      what the nested compositor thinks
//! console-desktop stage      the staged copy, and nothing else
//! console-desktop clean      forget what no one is using
//! ```
//!
//! The compositor is started in a control group of its own, named after this
//! process, because killing it reaches nothing it started. `session-start`
//! backgrounds a pool, a bar and a keyboard; when the compositor
//! goes they are reparented to the user manager and land in the control group
//! of whoever is logged in, where nothing can tell them from the desktop
//! someone is using. An afternoon of runs left eight hundred of them on this
//! laptop, sixty `pactl subscribe` among them -- four short of the number
//! pipewire-pulse serves before it starts refusing, which is the volume keys
//! going quiet for a reason no one would find. Stopping the scope takes all of
//! it without naming one process, which matters because the names are the
//! session's own.
//!
//! `just alone` wraps a whole run the same way and this is not that. A scope
//! made inside a scope is its sibling rather than its child, so the run's scope
//! never reaches this one -- and it is this one that has to hold, because the
//! panel tier is run as often by `cargo test -p console-panel-user-interface` as by `just`.
//! What a scope cannot answer is a run killed outright, which leaves its own
//! standing; `session::swept` ends the scope of every stage whose pid is gone,
//! by the same arithmetic that deletes the stage.
//!
//! The wallpaper is started directly and held until it has exited, before
//! the compositor is stopped. Letting the session script start it meant a
//! short panel check could finish first and the daemon would arrive during
//! teardown. Panel descriptions run alone without the desktop services.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
mod panel_cycles;

use console_core_atomic_writes::LocalFiles;
use console_core_computer_concepts::Equality;
use console_core_external_programs::LocalPrograms;
use console_core_external_programs::Program;
use console_core_finite_numbers::FiniteF64;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_time::Duration;
use console_operating_system::systemd::LocalSystemd;
use console_operating_system::systemd::{Wrapped, in_a_scope_of_its_own, nothing_left_in};
use console_program_lifetime::{Detached, LocalChildren, let_go};
use console_waiting::clock::{Clock, LiveClock};
use console_waiting::{Ready, Schedule, until_handed};
use std::num::NonZeroU64;
use std::path::PathBuf;
use std::process::{ChildStderr, ExitCode, ExitStatus, Stdio};

use console_core_arguments::{
  CommandLine, Flag, Operands, Presence, Subcommand, Takes, ValidationError, read_with,
};
use console_core_words::Words;
use console_test_desktop::connection::{Inside, Instance, Outcome};
use console_test_desktop::nested::{self, Wallpaper};
use console_test_desktop::staging::{Screen, Services, Verbosity, environment, stage_desktop};
use console_test_desktop::{MissingArgument, Unnested, scope_of, screen, session, stage};
use console_test_stages::picture::{Picture, where_};

const KILLED_BY_A_SIGNAL: i32 = -1;

#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  allow(
    explicit048_no_unreal_state,
    reason = "what someone typed, one field per word: a window and a file and a number of seconds are asked for together or not at all, and the combinations are the command lines rather than states"
  )
)]
struct Arguments {
  command: Verb,
  file: Option<PathBuf>,
  seconds: Option<f64>,
  settle: Option<f64>,
  until: Option<PathBuf>,
  clients: Option<PathBuf>,
  monitors: Option<PathBuf>,
  open: Vec<String>,
  press: Vec<Press>,
  then: Option<String>,
  press_count: NonZeroU64,
  sample: Vec<String>,
  screen: Screen,
  bare: bool,
}

enum Press {
  Script(String),
  Program {
    name: String,
    arguments: Vec<String>,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Verb {
  #[words(word = "run", about = "the desktop, nested, at the device's size")]
  Run,
  #[words(
    word = "shot",
    about = "a picture of it at FILE, once the screen has stopped changing"
  )]
  Shot,
  #[words(
    word = "pressing",
    about = "once FILE has been drawn to by a panel holding the keyboard, press --then, and wait for it to be drawn to again"
  )]
  Pressing,
  #[words(
    word = "describe",
    about = "--open alone and headless, until it has described itself to --until; no picture"
  )]
  Describe,
  #[words(word = "verify", about = "does the compositor config still parse")]
  Verify,
  #[words(word = "probe", about = "what the nested compositor thinks")]
  Probe,
  #[words(word = "stage", about = "the staged copy, and nothing else")]
  Stage,
  #[words(word = "clean", about = "forget what no one is using")]
  Clean,
}

impl Subcommand for Verb {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Verb::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Verb::about(self)
  }
}

const SECONDS: Flag = Flag {
  spelling: "--seconds",
  takes: Takes::Value("SECONDS"),
  about: "stop the desktop after that long",
};

const SETTLE: Flag = Flag {
  spelling: "--settle",
  takes: Takes::Value("SECONDS"),
  about: "take the picture that long after, rather than once the screen is still",
};

const UNTIL: Flag = Flag {
  spelling: "--until",
  takes: Takes::Value("AT"),
  about: "not before AT has a line in it",
};

const CLIENTS: Flag = Flag {
  spelling: "--clients",
  takes: Takes::Value("AT"),
  about: "write what windows it had to AT",
};

const MONITORS: Flag = Flag {
  spelling: "--monitors",
  takes: Takes::Value("AT"),
  about: "write what screen it was to AT",
};

const OPEN: Flag = Flag {
  spelling: "--open",
  takes: Takes::Value("COMMAND"),
  about: "run COMMAND inside, once for every time it is said",
};

const PRESS: Flag = Flag {
  spelling: "--press",
  takes: Takes::Value("SCRIPT"),
  about: "once the screen is still, run SCRIPT inside and wait for it to finish",
};

const PRESS_ARGV: Flag = Flag {
  spelling: "--press-argv",
  takes: Takes::Value("JSON_ARRAY"),
  about: "run the program and its arguments inside once the screen is still",
};

const THEN: Flag = Flag {
  spelling: "--then",
  takes: Takes::Value("COMMAND"),
  about: "what pressing presses",
};

const PRESS_COUNT: Flag = Flag {
  spelling: "--press-count",
  takes: Takes::Value("COUNT"),
  about: "how many inputs pressing waits for (default: 1)",
};

const SAMPLE: Flag = Flag {
  spelling: "--sample",
  takes: Takes::Value("PLACE"),
  about: "say the colour at PLACE in the picture, once for every time it is said",
};

const WINDOW: Flag = Flag {
  spelling: "--window",
  takes: Takes::None,
  about: "in a window here rather than headless",
};

const BARE: Flag = Flag {
  spelling: "--bare",
  takes: Takes::None,
  about: "without a ground to paint",
};

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-desktop",
  about: "the device's desktop, nested on this machine",
  flags: &[
    SECONDS,
    SETTLE,
    UNTIL,
    CLIENTS,
    MONITORS,
    OPEN,
    PRESS,
    PRESS_ARGV,
    THEN,
    PRESS_COUNT,
    SAMPLE,
    WINDOW,
    BARE,
  ],
  operands: Operands::Optional("FILE"),
};

fn asked(words: &[String]) -> Result<Arguments, ValidationError> {
  let line = read_with::<Verb, String>(&COMMAND, words)?;
  let Ok(doing) = line.subcommand();
  let Ok(operands) = line.operands();
  let seconds = line.parsed::<f64>(SECONDS)?;
  let settle = line.parsed::<f64>(SETTLE)?;

  finish_asked(&line, doing, operands, seconds, settle)
}

fn finish_asked(
  line: &CommandLine<Verb>,
  doing: Option<Verb>,
  operands: &[String],
  seconds: Option<f64>,
  settle: Option<f64>,
) -> Result<Arguments, ValidationError> {
  let command = match doing {
    Some(doing_2) => doing_2,
    None => Verb::Run,
  };
  let Ok(script) = line.value(PRESS);
  let mut press: Vec<Press> = script
    .map(str::to_string)
    .into_iter()
    .map(Press::Script)
    .collect();
  let () = add_program(line, &mut press)?;

  assemble(
    line,
    operands,
    AskedParts {
      command,
      seconds,
      settle,
      press,
    },
  )
}

struct AskedParts {
  command: Verb,
  seconds: Option<f64>,
  settle: Option<f64>,
  press: Vec<Press>,
}

fn add_program(line: &CommandLine<Verb>, press: &mut Vec<Press>) -> Result<(), ValidationError> {
  match line.value(PRESS_ARGV) {
    Ok(Some(value)) => push_program(line, press, value.to_string()),
    Ok(None) => Ok(()),
  }
}

fn push_program(
  line: &CommandLine<Verb>,
  press: &mut Vec<Press>,
  value: String,
) -> Result<(), ValidationError> {
  let invalid = || {
    let Ok(reason) = line.refusal(console_core_arguments::Reason::InvalidValue {
      of: PRESS_ARGV.spelling,
      value: value.clone(),
    });

    reason
  };
  let words = serde_json::from_str::<Vec<String>>(&value).map_err(|_| invalid())?;
  let (name, arguments) = words
    .split_first()
    .reject(|(name, _)| name.is_empty())
    .ok_or_else(invalid)?;
  press.push(Press::Program {
    name: name.clone(),
    arguments: arguments.to_vec(),
  });

  Ok(())
}

fn assemble(
  line: &CommandLine<Verb>,
  operands: &[String],
  parts: AskedParts,
) -> Result<Arguments, ValidationError> {
  let Ok(open) = line.values(OPEN);
  let Ok(sample) = line.values(SAMPLE);
  let Ok(window) = line.presence(WINDOW);
  let Ok(bare) = line.presence(BARE);
  let count = line.parsed::<NonZeroU64>(PRESS_COUNT)?;
  let Ok(press_count) = chosen_count(count);
  let Ok(screen) = screen_of(window);
  let Ok(until) = line.value(UNTIL);
  let Ok(clients) = line.value(CLIENTS);
  let Ok(monitors) = line.value(MONITORS);
  let Ok(then) = line.value(THEN);

  Ok(Arguments {
    command: parts.command,
    file: operands.first().map(PathBuf::from),
    seconds: parts.seconds,
    settle: parts.settle,
    until: until.map(PathBuf::from),
    clients: clients.map(PathBuf::from),
    monitors: monitors.map(PathBuf::from),
    open: open.to_vec(),
    press: parts.press,
    then: then.map(str::to_string),
    press_count,
    sample: sample.to_vec(),
    screen,
    bare: bare == Presence::Present,
  })
}

fn chosen_count(count: Option<NonZeroU64>) -> Result<NonZeroU64, Never> {
  Ok(match count {
    Some(present) => present,
    None => NonZeroU64::MIN,
  })
}

fn screen_of(window: Presence) -> Result<Screen, Never> {
  Ok(match window {
    Presence::Present => Screen::InAWindow,
    Presence::Absent => Screen::Headless,
  })
}

enum DesktopCompletion {
  Completed,
  CheckedConfiguration(ExitStatus),
  CompositorExited(ExitStatus),
  PressFailed,
  PressUnobserved,
  CleanupFailed,
}

impl From<DesktopCompletion> for ExitCode {
  fn from(completion: DesktopCompletion) -> Self {
    match completion {
      DesktopCompletion::Completed => ExitCode::SUCCESS,
      DesktopCompletion::CheckedConfiguration(status)
      | DesktopCompletion::CompositorExited(status) => match status.code() {
        Some(0) => ExitCode::SUCCESS,
        Some(_) | None => ExitCode::FAILURE,
      },
      DesktopCompletion::PressFailed
      | DesktopCompletion::PressUnobserved
      | DesktopCompletion::CleanupFailed => ExitCode::FAILURE,
    }
  }
}

fn main() -> ExitCode {
  let Ok(early) = early_exit();

  match early {
    Some(code) => return code,
    None => {}
  }

  let words: Vec<String> = std::env::args().skip(1).collect();
  let asked = match asked(&words) {
    Ok(asked) => asked,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };
  let done = match asked.command {
    Verb::Clean => clean(),
    Verb::Stage => stage_desktop(
      Verbosity::Aloud,
      Screen::InAWindow,
      Wallpaper::Started,
      Services::Desktop,
    )
    .map(|_| DesktopCompletion::Completed),
    Verb::Verify => verify(),
    Verb::Probe => run(&asked, None, Action::Probing),
    Verb::Describe => run(&asked, None, Action::Describing),
    Verb::Pressing => press_file(&asked),
    Verb::Shot => shot_file(&asked),
    Verb::Run => run(&asked, None, Action::Running),
  };
  let finished = finish_stage(&asked, done);

  match finished {
    Ok(completion) => ExitCode::from(completion),
    Err(why) => {
      eprintln!("{why}");

      ExitCode::FAILURE
    }
  }
}

fn early_exit() -> Result<Option<ExitCode>, Never> {
  let invoked_as = std::env::args_os().next().map(PathBuf::from);

  match invoked_as
    .as_deref()
    .reject(|at| !at.file_name().is_some_and(|name| name == nested::START))
  {
    Some(at) => {
      let Ok(code) = report_helper(nested::start_session(at));

      Ok(Some(code))
    }
    None => panel_cycles_exit(),
  }
}

fn panel_cycles_exit() -> Result<Option<ExitCode>, Never> {
  let words: Vec<String> = std::env::args().skip(1).collect();

  let panel_request = words
    .split_first()
    .reject(|(verb, _)| *verb != "panel-cycles")
    .map(|(_, rest)| rest);

  match panel_request {
    Some([count, saved, program, arguments @ ..]) => {
      let Ok(code) = report_helper(panel_cycles::run(panel_cycles::Request {
        count,
        save_to: saved.as_ref(),
        program,
        arguments,
      }));

      Ok(Some(code))
    }
    Some(_) | None => Ok(None),
  }
}

fn shot_file(asked: &Arguments) -> Result<DesktopCompletion, Unnested> {
  match asked.file.clone() {
    Some(file) => run(asked, Some(file), Action::Running),
    None => Err(Unnested::Usage(MissingArgument::NowhereToWrite)),
  }
}

fn finish_stage(
  asked: &Arguments,
  done: Result<DesktopCompletion, Unnested>,
) -> Result<DesktopCompletion, Unnested> {
  match asked.command {
    Verb::Stage | Verb::Pressing => done,
    Verb::Run | Verb::Shot | Verb::Describe | Verb::Verify | Verb::Probe | Verb::Clean => {
      clear_stage(done)
    }
  }
}

fn clear_stage(done: Result<DesktopCompletion, Unnested>) -> Result<DesktopCompletion, Unnested> {
  match stage() {
    Ok(here) => removed_stage(&here, done),
    Err(cause) => Err(cause),
  }
}

fn removed_stage(
  here: &std::path::Path,
  done: Result<DesktopCompletion, Unnested>,
) -> Result<DesktopCompletion, Unnested> {
  match session::remove_tree(here) {
    Ok(()) => done,
    Err(cause) => {
      eprintln!("console-desktop: clearing {}: {cause}", here.display());

      done.and(Ok(DesktopCompletion::CleanupFailed))
    }
  }
}

fn report_helper(done: std::io::Result<()>) -> Result<ExitCode, Never> {
  Ok(match done {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("console-desktop: {fault}");
      ExitCode::FAILURE
    }
  })
}

fn press_file(asked: &Arguments) -> Result<DesktopCompletion, Unnested> {
  let (at, command) = press_target(asked)?;
  let Ok(()) = note_draw(at, command);
  let Ok(()) = note_keyboard(at, command);

  heard_press(asked, at, command)
}

fn press_target<'a>(asked: &'a Arguments) -> Result<(&'a std::path::Path, &'a str), Unnested> {
  let at = match &asked.file {
    Some(at) => at,
    None => return Err(Unnested::Usage(MissingArgument::NothingToPress)),
  };

  match &asked.then {
    Some(command) => Ok((at, command)),
    None => Err(Unnested::Usage(MissingArgument::NothingToPress)),
  }
}

fn note_draw(at: &std::path::Path, command: &str) -> Result<(), Never> {
  let Ok(drew) = session::wait_for_written(at, session::A_LINE);

  match drew {
    session::Wrote::Some => Ok(()),
    session::Wrote::None => {
      eprintln!(
        "console-desktop: nothing had drawn to {} in {}s, and {command} is pressed anyway",
        at.display(),
        session::A_LINE.as_secs()
      );

      Ok(())
    }
  }
}

fn note_keyboard(at: &std::path::Path, command: &str) -> Result<(), Never> {
  let Ok(listening) = session::wait_for_the_keyboard(at, session::A_LINE);

  match listening {
    session::Wrote::Some => Ok(()),
    session::Wrote::None => {
      eprintln!(
        "console-desktop: whoever writes {} never held the keyboard in {}s, and {command} is pressed anyway",
        at.display(),
        session::A_LINE.as_secs()
      );

      Ok(())
    }
  }
}

fn heard_press(
  asked: &Arguments,
  at: &std::path::Path,
  command: &str,
) -> Result<DesktopCompletion, Unnested> {
  let Ok(before) = session::presses(at);
  let pressed = run_press_command(command)?;
  let Ok(()) = note_code(command, &pressed);
  let last = before.within_limits_add(asked.press_count.get().within_limits_subtract(1));
  let Ok(again) = session::wait_for_presses_past(at, last, session::A_LINE);

  press_result(again, at, command)
}

#[cfg_attr(
  dylint_lib = "explicit082_no_built_shell_line",
  expect(
    explicit082_no_built_shell_line,
    reason = "the test driver accepts a shell program explicitly from its command-line input and executes that program as supplied"
  )
)]
fn run_press_command(command: &str) -> Result<std::process::ExitStatus, Unnested> {
  let Ok(mut asking) = Program::Sh.command();

  console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    asking.args(["-c", command]),
  )
  .map_err(Unnested::Machine)
}

fn note_code(command: &str, pressed: &std::process::ExitStatus) -> Result<(), Never> {
  match pressed.code() {
    Some(0) => Ok(()),
    Some(_) | None => {
      eprintln!("console-desktop: {command}: {pressed}");

      Ok(())
    }
  }
}

fn press_result(
  again: session::Wrote,
  at: &std::path::Path,
  command: &str,
) -> Result<DesktopCompletion, Unnested> {
  Ok(match again {
    session::Wrote::Some => DesktopCompletion::Completed,
    session::Wrote::None => {
      eprintln!(
        "console-desktop: {command} was not heard by whoever writes {} in {}s",
        at.display(),
        session::A_LINE.as_secs()
      );

      DesktopCompletion::PressUnobserved
    }
  })
}

fn out_of_the_way() -> Result<(), Never> {
  let Ok(instance) = console_core_places::LocalPlaces::run(console_compositor::instance());

  match instance {
    None => return Ok(()),
    Some(_a_compositor_to_stand_out_of_the_way_of) => {}
  }

  let Ok(rule) =
    console_compositor::lua::window_workspace_rule(console_compositor::lua::WindowWorkspace {
      name: "the nested desktop stays out of the way",
      class: "aquamarine",
      workspace: "special:console-desktop silent",
    });
  let Ok(_said) = console_compositor::LocalCompositor::run(console_compositor::request(
    console_compositor::Request::Script,
    &rule,
  ));

  Ok(())
}

fn clean() -> Result<DesktopCompletion, Unnested> {
  let here = stage()?;
  session::remove_tree(&here).map_err(|fault| Unnested::Staging("clearing the stage", fault))?;
  let Ok(()) = session::swept();
  let Ok(dead) = session::dead_instances();

  for path in dead {
    session::remove_tree(&path)
      .map_err(|fault| Unnested::Staging("clearing a dead instance", fault))?;
  }

  Ok(DesktopCompletion::Completed)
}

fn verify() -> Result<DesktopCompletion, Unnested> {
  let nested = stage_desktop(
    Verbosity::Quietly,
    Screen::InAWindow,
    Wallpaper::Started,
    Services::Desktop,
  )?;
  let Ok(mut asking) = console_compositor::session::verify_configuration(&nested);
  let environment = environment()?;
  let () = apply_environment(&mut asking, environment)?;

  checked(&mut asking)
}

fn apply_environment(
  asking: &mut std::process::Command,
  environment: Vec<(String, String)>,
) -> Result<(), Unnested> {
  for (name, value) in environment {
    asking.env(name, value);
  }

  Ok(())
}

fn checked(asking: &mut std::process::Command) -> Result<DesktopCompletion, Unnested> {
  let done =
    console_program_lifetime::Effect::run(console_program_lifetime::capture_output(), asking)
      .map_err(Unnested::Machine)?;
  let Ok(said) = process_text(&done.stdout, "Hyprland stdout");
  let Ok(complained) = process_text(&done.stderr, "Hyprland stderr");
  println!(
    "{}",
    match said.as_str() {
      "" => complained.as_str(),
      stdout => stdout,
    }
  );

  Ok(DesktopCompletion::CheckedConfiguration(done.status))
}

fn process_text(bytes: &[u8], stream: &str) -> Result<String, Never> {
  Ok(match std::str::from_utf8(bytes) {
    Ok(text) => text.trim().to_string(),
    Err(fault) => format!("{stream} is not UTF-8: {fault}"),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
  Probing,
  Running,
  Describing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
  ByThis,
  ByTheCompositor,
}

impl From<bool> for Ended {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::ByTheCompositor,
      false => Self::ByThis,
    }
  }
}

fn start_nested(
  config: &std::path::Path,
  environment: &[(String, String)],
  scope: Option<&str>,
) -> Result<(Detached, session::Came), Unnested> {
  let Ok(arguments) =
    console_compositor::session::launch_arguments(&config.display().to_string());
  let Ok((wrapped, scoped_arguments)) =
    LocalSystemd::run(in_a_scope_of_its_own(scope, &arguments));
  let Ok(()) = note_scope(wrapped);
  let (program, rest) = match scoped_arguments.split_first() {
    Some(said) => said,
    None => return Err(Unnested::NoCompositor),
  };

  launch_compositor(program, rest, environment, scope)
}

fn note_scope(wrapped: Wrapped) -> Result<(), Never> {
  match wrapped {
    Wrapped::InAScope => Ok(()),
    Wrapped::AsItWasHandedIn => {
      eprintln!(
        "console-desktop: no user manager here, so what this session starts \
             outlives it"
      );

      Ok(())
    }
  }
}

fn launch_compositor(
  program: &str,
  rest: &[String],
  environment: &[(String, String)],
  scope: Option<&str>,
) -> Result<(Detached, session::Came), Unnested> {
  let (mut compositor, instance) = spawn_compositor(program, rest, environment)?;

  match instance {
    Some(came) => Ok((compositor, came)),
    None => {
      let Ok(()) = kill_and_reap(&mut compositor, "the compositor");
      let Ok(()) = nothing_left(scope);

      Err(Unnested::NoCompositor)
    }
  }
}

fn spawn_compositor(
  program: &str,
  rest: &[String],
  environment: &[(String, String)],
) -> Result<(Detached, Option<session::Came>), Unnested> {
  let Ok(_held) = session::Starting::now();
  let Ok(running) = session::instances();
  let Ok(mut asking) = console_core_external_programs::command_for(program);
  asking
    .args(rest)
    .env_remove(console_compositor::session::SIGNATURE);

  for (name, value) in environment {
    asking.env(name, value);
  }

  let started =
    console_program_lifetime::Effect::run(let_go(), &mut asking).map_err(Unnested::Machine)?;
  let Ok(came) = session::wait_for_one(&running);

  Ok((started, came))
}

fn run(
  asked: &Arguments,
  shot: Option<PathBuf>,
  probe: Action,
) -> Result<DesktopCompletion, Unnested> {
  let Ok(showing) = shown_screen(asked.screen, &shot, probe);
  let ended = Ended::from(matches!(
    (&shot, &asked.seconds, probe),
    (None, None, Action::Running)
  ));
  let Ok(wallpaper) = wallpaper_for(ended, probe);
  let Ok(services) = services_for(probe);
  let nested = stage_desktop(Verbosity::Quietly, showing, wallpaper, services)?;

  bring_up(
    asked,
    Launch {
      shot,
      probe,
      ended,
      wallpaper,
      nested,
    },
  )
}

struct Launch {
  shot: Option<PathBuf>,
  probe: Action,
  ended: Ended,
  wallpaper: Wallpaper,
  nested: PathBuf,
}

fn shown_screen(screen: Screen, shot: &Option<PathBuf>, probe: Action) -> Result<Screen, Never> {
  Ok(match (screen, shot, probe) {
    (Screen::Headless, Some(_), Action::Probing | Action::Running | Action::Describing)
    | (Screen::Headless, None, Action::Describing) => Screen::Headless,
    (Screen::Headless, None, Action::Probing | Action::Running) | (Screen::InAWindow, _, _) => {
      Screen::InAWindow
    }
  })
}

fn services_for(probe: Action) -> Result<Services, Never> {
  Ok(match probe {
    Action::Describing => Services::Panel,
    Action::Running | Action::Probing => Services::Desktop,
  })
}

fn bring_up(asked: &Arguments, launch: Launch) -> Result<DesktopCompletion, Unnested> {
  let where_ = environment()?;
  let Ok(()) = out_of_the_way();
  let here = stage()?;
  let Ok(named) = scope_of(&here);
  let go = screen()?;
  let (compositor, came) = start_nested(&launch.nested, &where_, named.as_deref())?;

  after_start(SessionRun {
    asked,
    shot: launch.shot,
    probe: launch.probe,
    ended: launch.ended,
    wallpaper: launch.wallpaper,
    here,
    where_,
    named,
    go,
    compositor,
    came,
  })
}

struct SessionRun<'a> {
  asked: &'a Arguments,
  shot: Option<PathBuf>,
  probe: Action,
  ended: Ended,
  wallpaper: Wallpaper,
  here: PathBuf,
  where_: Vec<(String, String)>,
  named: Option<String>,
  go: console_screen::Screen,
  compositor: Detached,
  came: session::Came,
}

fn after_start(mut session: SessionRun<'_>) -> Result<DesktopCompletion, Unnested> {
  let socket = session.came.display.clone();
  let signature = session.came.signature.clone();

  eprintln!("the desktop is on {socket}");

  match session.ended {
    Ended::ByTheCompositor => compositor_finished(
      &mut session.compositor,
      &signature,
      session.named.as_deref(),
    ),
    Ended::ByThis => drive(
      session,
      Instance {
        socket: &socket,
        signature: &signature,
      },
    ),
  }
}

fn compositor_finished(
  compositor: &mut Detached,
  signature: &str,
  named: Option<&str>,
) -> Result<DesktopCompletion, Unnested> {
  let done = LocalChildren::run(compositor.wait()).map_err(Unnested::Machine);
  let Ok(()) = session::left_behind(signature);
  let Ok(()) = nothing_left(named);

  done.map(DesktopCompletion::CompositorExited)
}

fn drive(
  mut session: SessionRun<'_>,
  instance: Instance<'_>,
) -> Result<DesktopCompletion, Unnested> {
  let signature = instance.signature;
  let where_ = std::mem::take(&mut session.where_);
  let Ok(inside) = Inside::new(where_, instance);
  let () = prepare_screen(&mut session, &inside, signature)?;
  let () = wait_screen(&mut session, &inside, signature)?;
  let Ok(daemon) = start_daemon(&inside, session.wallpaper, &session.here);
  let Ok(()) = paint_if_needed(&inside, session.asked, session.wallpaper, &session.here);

  finish_run(&mut session, &inside, signature, daemon)
}

fn prepare_screen(
  session: &mut SessionRun<'_>,
  inside: &Inside,
  signature: &str,
) -> Result<(), Unnested> {
  let Ok(made) = match session.asked.screen {
    Screen::Headless => inside.make_the_screen(&session.go),
    Screen::InAWindow => Ok(Outcome::Happened),
  };

  match made {
    Outcome::Happened => Ok(()),
    Outcome::RanOut => {
      let Ok(()) = stop(
        &mut session.compositor,
        signature,
        inside,
        session.named.as_deref(),
      );

      Err(Unnested::NoScreen)
    }
  }
}

fn wait_screen(
  session: &mut SessionRun<'_>,
  inside: &Inside,
  signature: &str,
) -> Result<(), Unnested> {
  let Ok(looked) = looked_at(session.asked);
  let Ok(waited) = LiveClock::run(inside.wait_for_screen(looked, &mut LocalPrograms));

  match waited {
    Outcome::Happened => Ok(()),
    Outcome::RanOut => {
      let Ok(()) = stop(
        &mut session.compositor,
        signature,
        inside,
        session.named.as_deref(),
      );

      Err(Unnested::NoScreen)
    }
  }
}

fn start_daemon(
  inside: &Inside,
  wallpaper: Wallpaper,
  here: &std::path::Path,
) -> Result<Option<console_operating_system::program_lifetime::BoundToParent>, Never> {
  Ok(match wallpaper {
    Wallpaper::Started => {
      let Ok(daemon) = LiveClock::run(inside.start_the_wallpaper(
        &here.join("usr/local/lib/console/palette.sh"),
        &mut LocalPrograms,
      ));

      daemon
    }
    Wallpaper::LeftOut => None,
  })
}

fn paint_if_needed(
  inside: &Inside,
  asked: &Arguments,
  wallpaper: Wallpaper,
  here: &std::path::Path,
) -> Result<(), Never> {
  match (asked.bare, wallpaper) {
    (false, Wallpaper::Started) => LiveClock::run(inside.paint_the_background(
      &here.join("usr/share/backgrounds/console.webp"),
      &mut LocalPrograms,
    )),
    (true, Wallpaper::Started | Wallpaper::LeftOut) | (false, Wallpaper::LeftOut) => Ok(()),
  }
}

fn finish_run(
  session: &mut SessionRun<'_>,
  inside: &Inside,
  signature: &str,
  daemon: Option<console_operating_system::program_lifetime::BoundToParent>,
) -> Result<DesktopCompletion, Unnested> {
  let Ok(opened) = open_requested(session.asked, inside, session.probe);
  let Ok(probe_status) = run_probe(session.asked, inside, session.probe);
  let Ok(monitors) = record_clients(session.asked, inside);
  let held = keep_shot(
    session,
    inside,
    signature,
    HeldRun {
      daemon,
      opened,
      monitors,
    },
  )?;
  let Ok(()) = pause_seconds(session.asked);
  let Ok(()) = LiveClock::run(inside.stop_the_wallpaper(held.daemon, &mut LocalPrograms));
  let Ok(()) = stop(
    &mut session.compositor,
    signature,
    inside,
    session.named.as_deref(),
  );
  let Ok(()) = nothing_left_running(held.opened);

  Ok(probe_status)
}

struct HeldRun {
  daemon: Option<console_operating_system::program_lifetime::BoundToParent>,
  opened: Vec<(String, Detached)>,
  monitors: String,
}

fn keep_shot(
  session: &mut SessionRun<'_>,
  inside: &Inside,
  signature: &str,
  held: HeldRun,
) -> Result<HeldRun, Unnested> {
  match session.shot.clone() {
    Some(file) => saved_shot(session, inside, signature, held, &file),
    None => Ok(held),
  }
}

fn saved_shot(
  session: &mut SessionRun<'_>,
  inside: &Inside,
  signature: &str,
  held: HeldRun,
  file: &std::path::Path,
) -> Result<HeldRun, Unnested> {
  match screenshot(session.asked, inside, file, &held.monitors, &session.go) {
    Ok(()) => Ok(held),
    Err(cause) => {
      let Ok(()) = LiveClock::run(inside.stop_the_wallpaper(held.daemon, &mut LocalPrograms));
      let Ok(()) = stop(
        &mut session.compositor,
        signature,
        inside,
        session.named.as_deref(),
      );
      let Ok(()) = nothing_left_running(held.opened);

      Err(cause)
    }
  }
}

fn pause_seconds(asked: &Arguments) -> Result<(), Never> {
  match asked.seconds {
    Some(seconds) => {
      let pause = Duration::from_secs_f64(seconds);

      LiveClock::run(|clock: &mut LiveClock| clock.pause(pause))
    }
    None => Ok(()),
  }
}

fn wallpaper_for(ended: Ended, action: Action) -> Result<Wallpaper, Never> {
  Ok(match (ended, action) {
    (Ended::ByThis, Action::Running | Action::Probing) => Wallpaper::Started,
    (Ended::ByThis, Action::Describing)
    | (Ended::ByTheCompositor, Action::Running | Action::Probing | Action::Describing) => {
      Wallpaper::LeftOut
    }
  })
}

fn open_requested(
  asked: &Arguments,
  inside: &Inside,
  action: Action,
) -> Result<Vec<(String, Detached)>, Never> {
  let Ok(was) = LocalPrograms::run(inside.surfaces());

  #[cfg_attr(
    dylint_lib = "explicit029_no_asking_per_item",
    allow(
      explicit029_no_asking_per_item,
      reason = "each is a different program the check asked to be opened, so there was never one process that could have opened all of them"
    )
  )]
  let mut opened: Vec<(String, Detached)> = asked
    .open
    .iter()
    .flat_map(|command| {
      let Ok(opened) = start_open(inside, command);

      opened
    })
    .collect();
  let Ok(()) = show_opened(inside, &was, &mut opened, action);

  Ok(opened)
}

#[cfg_attr(
  dylint_lib = "explicit082_no_built_shell_line",
  expect(
    explicit082_no_built_shell_line,
    reason = "each --open argument explicitly contains a shell program for the test driver"
  )
)]
#[must_use]
fn start_open(inside: &Inside, command: &str) -> Result<Option<(String, Detached)>, Never> {
  let Ok(mut asking) = inside.command("sh");
  let started = match console_program_lifetime::Effect::run(
    let_go(),
    asking
      .args(["-c", command])
      .stdout(Stdio::piped())
      .stderr(Stdio::piped()),
  ) {
    Ok(started) => started,
    Err(cause) => {
      eprintln!("console-desktop: {command}: {cause}");

      return Ok(None);
    }
  };

  Ok(Some((command.to_string(), started)))
}

fn show_opened(
  inside: &Inside,
  was: &std::collections::BTreeSet<String>,
  opened: &mut Vec<(String, Detached)>,
  action: Action,
) -> Result<(), Never> {
  match (opened.is_empty(), action) {
    (true, _) | (false, Action::Describing) => Ok(()),
    (false, Action::Running | Action::Probing) => reveal(inside, was, opened),
  }
}

fn reveal(
  inside: &Inside,
  was: &std::collections::BTreeSet<String>,
  opened: &mut Vec<(String, Detached)>,
) -> Result<(), Never> {
  let Ok(waited) = LiveClock::run(inside.wait_for_something(was, &mut LocalPrograms));

  match waited {
    Outcome::RanOut => eprintln!("nothing that was asked for reached the screen"),
    Outcome::Happened => {}
  }

  let Ok(()) = inside.show_a_window();

  say_what_died(opened)
}

fn run_presses(inside: &Inside, presses: &[Press]) -> Result<DesktopCompletion, Never> {
  let mut completion = DesktopCompletion::Completed;

  for press in presses {
    let Ok(()) = one_press(inside, press, &mut completion);
  }

  Ok(completion)
}

fn one_press(
  inside: &Inside,
  press: &Press,
  completion: &mut DesktopCompletion,
) -> Result<(), Never> {
  let Ok((program, arguments)) = press_command(press);
  let Ok(mut asking) = inside.command(program);

  match console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    asking.args(arguments),
  ) {
    Ok(done) => note_press(program, &done, completion),
    Err(cause) => {
      eprintln!("console-desktop: {program}: {cause}");
      *completion = DesktopCompletion::PressFailed;

      Ok(())
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit082_no_built_shell_line",
  expect(
    explicit082_no_built_shell_line,
    reason = "the explicit --press script argument is code supplied by the caller and is passed verbatim without interpolation"
  )
)]
fn press_command(press: &Press) -> Result<(&str, Vec<&str>), Never> {
  Ok(match press {
    Press::Script(script) => {
      let Ok(sh) = Program::Sh.name();

      (sh, vec!["-c", script])
    }
    Press::Program { name, arguments } => (name, arguments.iter().map(String::as_str).collect()),
  })
}

fn note_press(
  program: &str,
  done: &std::process::ExitStatus,
  completion: &mut DesktopCompletion,
) -> Result<(), Never> {
  match done.code() {
    Some(0) => Ok(()),
    Some(_) | None => {
      eprintln!("console-desktop: {program}: {done}");
      *completion = DesktopCompletion::PressFailed;

      Ok(())
    }
  }
}

fn run_probe(
  asked: &Arguments,
  inside: &Inside,
  probe: Action,
) -> Result<DesktopCompletion, Never> {
  let Ok(()) = print_probe(inside, probe);
  let Ok(()) = wait_until(asked);
  let Ok(()) = settle_presses(inside, asked, probe);
  let Ok(status) = run_presses(inside, &asked.press);
  let Ok(()) = after_presses(inside, asked, probe);

  probe_status(asked, probe, status)
}

fn print_probe(inside: &Inside, probe: Action) -> Result<(), Never> {
  match probe {
    Action::Probing => print_questions(inside),
    Action::Running | Action::Describing => Ok(()),
  }
}

fn print_questions(inside: &Inside) -> Result<(), Never> {
  use console_compositor::Query;

  for question in [Query::Monitors, Query::Workspaces, Query::Clients] {
    let Ok(()) = print_question(inside, question);
  }

  Ok(())
}

fn print_question(inside: &Inside, question: console_compositor::Query) -> Result<(), Never> {
  use console_core_text_boundaries::{ClusterKind, UnicodeSegmentation};

  let Ok(words) = question.words();
  let heading = match words.first() {
    Some(heading) => heading,
    None => &"query",
  };
  println!("== {heading}");
  let Ok(said) = inside.query_text(question);
  let Ok(characters) = said.graphemes(ClusterKind::Extended);
  println!("{}", characters.take(1200).collect::<String>());

  Ok(())
}

fn wait_until(asked: &Arguments) -> Result<(), Never> {
  match &asked.until {
    Some(at) => waited_line(at),
    None => Ok(()),
  }
}

fn waited_line(at: &std::path::Path) -> Result<(), Never> {
  let Ok(wrote) = session::wait_for_written(at, session::A_LINE);

  match wrote {
    session::Wrote::Some => Ok(()),
    session::Wrote::None => {
      eprintln!(
        "console-desktop: nothing wrote a line to {} in {}s",
        at.display(),
        session::A_LINE.as_secs()
      );

      Ok(())
    }
  }
}

fn settle_presses(inside: &Inside, asked: &Arguments, probe: Action) -> Result<(), Never> {
  match (asked.press.is_empty(), probe) {
    (true, _) => Ok(()),
    (false, Action::Running | Action::Probing) => {
      let Ok(_settled) = LiveClock::run(inside.wait_for_a_still_screen(&mut LocalPrograms));

      Ok(())
    }
    (false, Action::Describing) => inside.focus_a_window(),
  }
}

fn after_presses(inside: &Inside, asked: &Arguments, probe: Action) -> Result<(), Never> {
  match (asked.settle, probe) {
    (Some(seconds), Action::Probing | Action::Running | Action::Describing) => {
      let pause = Duration::from_secs_f64(seconds);

      LiveClock::run(|clock: &mut LiveClock| clock.pause(pause))
    }
    (None, Action::Describing) => Ok(()),
    (None, Action::Probing | Action::Running) => {
      let Ok(_still) = LiveClock::run(inside.wait_for_a_still_screen(&mut LocalPrograms));

      Ok(())
    }
  }
}

fn probe_status(
  asked: &Arguments,
  probe: Action,
  status: DesktopCompletion,
) -> Result<DesktopCompletion, Never> {
  match probe {
    Action::Describing => Ok(status),
    Action::Probing | Action::Running => program_press_status(asked, status),
  }
}

fn program_press_status(
  asked: &Arguments,
  status: DesktopCompletion,
) -> Result<DesktopCompletion, Never> {
  let program = asked
    .press
    .iter()
    .any(|press| matches!(press, Press::Program { .. }));

  Ok(match Equality::from(program) {
    Equality::Equal => status,
    Equality::Unequal => DesktopCompletion::Completed,
  })
}

fn record_clients(asked: &Arguments, inside: &Inside) -> Result<String, Never> {
  let Ok(()) = write_clients(asked, inside);
  let Ok(monitors) = inside.query_text(console_compositor::Query::Monitors);
  let Ok(()) = write_optional(&asked.monitors, monitors.as_bytes());

  Ok(monitors)
}

fn write_clients(asked: &Arguments, inside: &Inside) -> Result<(), Never> {
  match &asked.clients {
    Some(at) => {
      let Ok(said) = inside.query_text(console_compositor::Query::Clients);

      write_whole(at, said.as_bytes())
    }
    None => Ok(()),
  }
}

fn write_optional(at: &Option<PathBuf>, bytes: &[u8]) -> Result<(), Never> {
  match at {
    Some(at_2) => write_whole(at_2, bytes),
    None => Ok(()),
  }
}

fn write_whole(at: &std::path::Path, bytes: &[u8]) -> Result<(), Never> {
  match LocalFiles::run(console_core_atomic_writes::whole(at, bytes)) {
    Ok(()) => Ok(()),
    Err(cause) => {
      eprintln!("console-desktop: {}: {cause}", at.display());

      Ok(())
    }
  }
}

fn looked_at(asked: &Arguments) -> Result<&'static str, Never> {
  Ok(match asked.screen {
    Screen::InAWindow => "WAYLAND-1",
    Screen::Headless => "HEADLESS-1",
  })
}

fn screenshot(
  asked: &Arguments,
  inside: &Inside,
  file: &std::path::Path,
  monitors: &str,
  go: &console_screen::Screen,
) -> Result<(), Unnested> {
  let Ok(looked_at) = looked_at(asked);
  let Ok(mut asking) = inside.command("grim");

  let taken = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    asking.args(["-o", looked_at]).arg(file),
  )
  .map_err(Unnested::Machine)?;

  match taken.status.code() {
    Some(0) => {
      println!("{}", file.display());
      let Ok(()) = say_the_colors(file, &asked.sample, monitors, go);
    }
    Some(_) | None => {
      let Ok(detail) = process_text(&taken.stderr, "grim stderr");

      eprintln!("no picture: {detail}");
    }
  }

  Ok(())
}

const GOING: Duration = Duration::from_secs(3);

fn asked_to_stop(process: &Detached) -> Result<(), Never> {
  let Ok(pid) = process.id();
  let Ok(which) = fitted(pid);

  console_operating_system::program_lifetime::LocalSignals::run(
    console_operating_system::program_lifetime::signal(
      which,
      console_program_lifetime::Insistence::Ask,
    ),
  )
}

fn kill_and_reap(process: &mut Detached, what: &str) -> Result<(), Never> {
  match LocalChildren::run(process.kill()) {
    Ok(()) => wait_killed(process, what),
    Err(cause) => already_gone(process, what, &cause),
  }
}

fn wait_killed(process: &mut Detached, what: &str) -> Result<(), Never> {
  match LocalChildren::run(process.wait()) {
    Ok(_) => Ok(()),
    Err(cause) => {
      eprintln!("console-desktop: waiting for {what}: {cause}");

      Ok(())
    }
  }
}

fn already_gone(
  process: &mut Detached,
  what: &str,
  cause: &impl std::fmt::Display,
) -> Result<(), Never> {
  match LocalChildren::run(process.try_wait()) {
    Ok(Some(_exited)) => Ok(()),
    Ok(None) => {
      eprintln!("console-desktop: could not kill {what}: {cause}");

      Ok(())
    }
    Err(wait_cause) => {
      eprintln!("console-desktop: could not kill {what}: {cause}. Checking exit: {wait_cause}");

      Ok(())
    }
  }
}

fn nothing_left_running(opened: Vec<(String, Detached)>) -> Result<(), Never> {
  let mut going: Vec<(String, Detached)> = Vec::new();

  for (command, process) in opened {
    let Ok(()) = stop_if_running(&mut going, command, process);
  }

  let Ok(patience) = Schedule::asking_every(GOING, Duration::from_millis(100));
  let Ok(all_gone) =
    console_waiting::clock::LiveClock::run(until_handed(patience, &mut going, still_going));

  reap_stragglers(all_gone, going)
}

fn stop_if_running(
  going: &mut Vec<(String, Detached)>,
  command: String,
  mut process: Detached,
) -> Result<(), Never> {
  let Ok(running) = retained(&mut process);

  match running {
    StillHere::No => Ok(()),
    StillHere::Yes => {
      let Ok(()) = asked_to_stop(&process);
      going.push((command, process));

      Ok(())
    }
  }
}

enum StillHere {
  Yes,
  No,
}

fn retained(process: &mut Detached) -> Result<StillHere, Never> {
  Ok(match LocalChildren::run(process.try_wait()) {
    Ok(Some(_)) => StillHere::No,
    Ok(None) => StillHere::Yes,
    Err(_unasked) => StillHere::Yes,
  })
}

fn still_going(going: &mut Vec<(String, Detached)>) -> Result<Ready, Never> {
  going.retain_mut(|(_, process)| {
    let Ok(running) = retained(process);

    match running {
      StillHere::Yes => true,
      StillHere::No => false,
    }
  });

  Ok(match going.len() {
    0 => Ready::Yes,
    1.. => Ready::NotYet,
  })
}

fn reap_stragglers(all_gone: Outcome, going: Vec<(String, Detached)>) -> Result<(), Never> {
  match all_gone {
    Outcome::Happened => Ok(()),
    Outcome::RanOut => reap_each(going),
  }
}

fn reap_each(going: Vec<(String, Detached)>) -> Result<(), Never> {
  for (command, mut process) in going {
    eprintln!("console-desktop: {command} did not stop after SIGTERM");
    let Ok(()) = kill_and_reap(&mut process, &command);
  }

  Ok(())
}

fn nothing_left(named: Option<&str>) -> Result<(), Never> {
  match named {
    Some(unit) => LocalSystemd::run(nothing_left_in(unit)),
    None => Ok(()),
  }
}

fn stop(
  compositor: &mut Detached,
  signature: &str,
  inside: &Inside,
  named: Option<&str>,
) -> Result<(), Never> {
  let Ok(()) = inside.stop_the_bar();
  let Ok(pid) = compositor.id();
  let Ok(which) = fitted(pid);
  let Ok(()) = console_operating_system::program_lifetime::LocalSignals::run(
    console_operating_system::program_lifetime::signal(
      which,
      console_program_lifetime::Insistence::Ask,
    ),
  );

  let Ok(patience) = Schedule::asking_every(Duration::from_secs(10), Duration::from_millis(100));
  let Ok(ended) =
    console_waiting::clock::LiveClock::run(until_handed(patience, compositor, |compositor_2| {
      Ok(Ready::from(matches!(
        LocalChildren::run(compositor_2.try_wait()),
        Ok(Some(_))
      )))
    }));

  match ended {
    Outcome::Happened => {
      let Ok(()) = session::left_behind(signature);
      let Ok(()) = nothing_left(named);

      return Ok(());
    }
    Outcome::RanOut => {}
  }

  let Ok(()) = kill_and_reap(compositor, "the compositor");
  let Ok(()) = session::left_behind(signature);
  let Ok(()) = nothing_left(named);

  Ok(())
}

fn say_what_died(opened: &mut [(String, Detached)]) -> Result<(), Never> {
  for (command, process) in opened {
    let Ok(()) = report_if_dead(command, process);
  }

  Ok(())
}

fn report_if_dead(command: &str, process: &mut Detached) -> Result<(), Never> {
  let ended = match LocalChildren::run(process.try_wait()) {
    Ok(Some(ended)) => ended,
    Ok(None) => return Ok(()),
    Err(_unasked) => return Ok(()),
  };
  let Ok(stderr) = process.take_stderr();
  let Ok(said) = match stderr {
    Some(voice) => stderr_excerpt(voice),
    None => Ok(String::new()),
  };

  report_exit(command, ended, said)
}

fn report_exit(command: &str, ended: ExitStatus, said: String) -> Result<(), Never> {
  eprintln!(
    "{command} ended with {}: {}",
    match ended.code() {
      Some(code) => code,
      None => KILLED_BY_A_SIGNAL,
    },
    match said.as_str() {
      "" => "nothing said",
      detail => detail,
    }
  );

  Ok(())
}

fn stderr_excerpt(voice: ChildStderr) -> Result<String, Never> {
  let nonblocking = console_operating_system_descriptors::nonblocking(&voice);

  match nonblocking {
    Ok(()) => read_excerpt(&voice),
    Err(cause) => Ok(format!("could not set stderr nonblocking: {cause}")),
  }
}

fn read_excerpt(voice: &ChildStderr) -> Result<String, Never> {
  let mut excerpt = [0u8; 65_536];

  match console_operating_system_descriptors::read_available(voice, &mut excerpt) {
    Ok(length) => match excerpt.get(..length) {
      Some(bytes) => process_text(bytes, "child stderr"),
      None => Ok(String::from("invalid stderr length")),
    },
    Err(fault) => stderr_read_failure(fault),
  }
}

fn stderr_read_failure(fault: std::io::Error) -> Result<String, Never> {
  let transient = [
    std::io::ErrorKind::WouldBlock,
    std::io::ErrorKind::Interrupted,
  ];

  Ok(
    match Some(fault).reject(|error| transient.contains(&error.kind())) {
      Some(cause) => format!("could not read stderr: {cause}"),
      None => String::new(),
    },
  )
}

fn live(monitors: &str, go: &console_screen::Screen) -> Result<Size<u32>, Never> {
  let Ok(declared) = go.logical();

  let monitors_3 = match console_compositor::read(console_compositor::Monitors, monitors) {
    Ok(monitors_2) => monitors_2,
    Err(_nothing_to_read) => return Ok(declared),
  };

  let asked = monitors_3.first().and_then(|first| {
    let Ok(logical) = first.logical();

    logical
  });

  Ok(match asked {
    Some(asked_2) => asked_2,
    None => declared,
  })
}

fn say_the_colors(
  shot: &std::path::Path,
  sample: &[String],
  monitors: &str,
  go: &console_screen::Screen,
) -> Result<(), Never> {
  match sample.len() {
    0 => Ok(()),
    1.. => sample_colors(shot, sample, monitors, go),
  }
}

fn sample_colors(
  shot: &std::path::Path,
  sample: &[String],
  monitors: &str,
  go: &console_screen::Screen,
) -> Result<(), Never> {
  let Ok(logical) = live(monitors, go);
  let picture = match Picture::read(shot) {
    Ok(picture) => picture,
    Err(_unreadable) => return Ok(()),
  };

  sample_each(&picture, sample, logical)
}

fn sample_each(picture: &Picture, sample: &[String], logical: Size<u32>) -> Result<(), Never> {
  for place in sample {
    let Ok(()) = sample_place(picture, place, logical);
  }

  Ok(())
}

fn sample_place(picture: &Picture, place: &str, logical: Size<u32>) -> Result<(), Never> {
  match Equality::from(place == "most") {
    Equality::Equal => {
      let Ok(most) = picture.most_common();
      println!("  most of it   #{most}");

      Ok(())
    }
    Equality::Unequal => sample_point(picture, place, logical),
  }
}

fn sample_point(picture: &Picture, place: &str, logical: Size<u32>) -> Result<(), Never> {
  let both = match place.split_once(',') {
    Some(both) => both,
    None => return Ok(()),
  };

  print_point(picture, place, both, logical)
}

fn print_point(
  picture: &Picture,
  place: &str,
  both: (&str, &str),
  logical: Size<u32>,
) -> Result<(), Never> {
  let (across, down) = match (
    both.0.trim().parse::<FiniteF64>(),
    both.1.trim().parse::<FiniteF64>(),
  ) {
    (Ok(read_across), Ok(read_down)) => (f64::from(read_across), f64::from(read_down)),
    (Err(_not_a_finite_number), _) | (_, Err(_not_a_finite_number)) => return Ok(()),
  };

  match where_(picture, Point { x: across, y: down }, logical) {
    Ok(color) => println!("  {:<12} #{color}", format!("{across},{down}")),
    Err(why) => eprintln!("  {place}: {why}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::process::ExitStatusExt;

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit096_no_unchecked_memory",
    expect(
      explicit096_no_unchecked_memory,
      reason = "these test inputs are Linux wait status words, and ExitStatus owns no descriptor or pointer"
    )
  )]
  fn desktop_completion_preserves_the_cli_exit_codes() {
    let clean_exit = ExitStatus::from_raw(0);
    let rejected = ExitStatus::from_raw(0x0700);
    let signalled = ExitStatus::from_raw(15);
    let outcomes = [
      (DesktopCompletion::Completed, ExitCode::SUCCESS),
      (
        DesktopCompletion::CheckedConfiguration(clean_exit),
        ExitCode::SUCCESS,
      ),
      (
        DesktopCompletion::CompositorExited(clean_exit),
        ExitCode::SUCCESS,
      ),
      (
        DesktopCompletion::CheckedConfiguration(rejected),
        ExitCode::FAILURE,
      ),
      (
        DesktopCompletion::CompositorExited(signalled),
        ExitCode::FAILURE,
      ),
      (DesktopCompletion::PressFailed, ExitCode::FAILURE),
      (DesktopCompletion::PressUnobserved, ExitCode::FAILURE),
      (DesktopCompletion::CleanupFailed, ExitCode::FAILURE),
    ];

    for (completion, code) in outcomes {
      assert_eq!(ExitCode::from(completion), code);
    }
  }

  #[test]
  fn describing_a_panel_never_needs_a_wallpaper_process() {
    assert_eq!(
      wallpaper_for(Ended::ByThis, Action::Describing),
      Ok(Wallpaper::LeftOut)
    );
    assert_eq!(
      wallpaper_for(Ended::ByThis, Action::Running),
      Ok(Wallpaper::Started)
    );
    assert_eq!(
      wallpaper_for(Ended::ByThis, Action::Probing),
      Ok(Wallpaper::Started)
    );
    assert_eq!(
      wallpaper_for(Ended::ByTheCompositor, Action::Running),
      Ok(Wallpaper::LeftOut)
    );
  }
}
