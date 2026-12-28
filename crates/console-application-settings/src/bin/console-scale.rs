//! How big everything on the screen is.
//!
//!     console-scale                 which size the screen is standing at
//!     console-scale tiny|smaller|normal|bigger|huge
//!                                   put it there, and remember it
//!     console-scale left|upright|right|over
//!                                   which way up it stands, and remember that
//!     console-scale apply           wear what was remembered
//!
//! The size and the way up are one eval and not two. A density here is a rung
//! divided into the width of the panel, and turning the panel changes which of
//! its two sides that is -- so a turn that did not carry the size with it would
//! leave the desktop at a density no one chose, and the screen is described
//! whole or not at all.
//!
//! `apply` restores each display's saved zoom and rotation at login and after
//! the compositor reloads its configuration.
//!
//! The screen it is put on is the one the compositor says it is driving, and not
//! the one the tree declares. Those were the same thing for as long as there was
//! one machine: `declared()` reads a block written for a 1600x2560 panel turned
//! a quarter, and a laptop handed that through `eval` comes up rotated at two
//! and a half times the size, which is a session no one can use rather than a
//! size no one asked for. A machine with no compositor to ask is told so and
//! nothing is changed.
//!
//! **A rung is one screen's, in one shape.** Which of a panel's two sides is
//! its width is what a turn changes, so the same word is a different density
//! either way up and choosing a size after turning is saying what *this* way up
//! should be rather than correcting the other. The turn is read first, the turn
//! decides the shape, and the shape decides which rung is put on -- which is
//! also why turning back finds the size that was chosen there.
//!
//! A shape no one has chosen a size in yet wears the other shape's word rather
//! than the density that is already on the screen. A rung is a canvas across,
//! so carrying the word over is what keeps everything the same size to an eye
//! through a turn, and carrying the density over is what makes a turn quietly
//! change the size as well -- which is the thing the turn was described whole
//! in one eval to avoid. The word is the answer someone gave; the density is
//! arithmetic about a screen they have not seen yet.
//!
//! **An answer is one screen's.** A word typed here is about the panel the
//! compositor is driving -- the built-in one where there is one, which is the
//! screen someone holding a handheld is looking at -- and it is kept under
//! that screen's own connector by `console_application_settings::screens`. `apply` is the
//! other half: it walks every screen the compositor has, puts each one back to
//! what was remembered for it, and leaves alone the ones nothing was ever
//! chosen for. A machine that kept one word for the whole of itself put the
//! handheld's quarter turn on the monitor someone plugged into it, which is
//! not a setting behaving oddly -- it is one answer being asked of two
//! different questions.
//!
//! What `hyprctl` is told is `eval`, and that is not a preference. A
//! Lua-configured compositor answers `hyprctl keyword` with *"keyword can't
//! work with non-legacy parsers. Use eval."* -- the same trap the `screen.md`
//! note in Orbit describes for `dispatch`, where the command every example on
//! the internet gives comes back with a complaint and the only symptom is a
//! setting that does nothing.

use console_core_atomic_writes::LocalFiles;
use console_core_places::LocalPlaces;
use std::process::ExitCode;

use console_application_settings::screens::{Output, Unnamed};
use console_application_settings::size::{self, Size};
use console_application_settings::turning::{self, Turn};
use console_compositor::setup::{OutputRule, OutputScale, Outputs, TouchUpdate};
use console_core_arguments::{Flag, Operands, Subcommand, Takes, read_with};
use console_core_external_programs::Program;
use console_core_never::Never;

const BAR: &str = "console-bar.service";

const HOME: &str = "console-home.service";

enum PanelRefresh {
  CompositorManaged,
  RestartServices,
}

const APPLY: &str = "apply";

const OUTPUT: Flag = Flag {
  spelling: "--output",
  takes: Takes::Value("CONNECTOR"),
  about: "change this connected display's zoom or rotation",
};

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-scale",
  about: "how big everything on the screen is, and which way up it stands; with nothing, the size it is standing at",
  flags: &[OUTPUT],
  operands: Operands::None,
};

#[path = "console-scale/display.rs"]
mod display;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
  Sized(Size),
  Turned(Turn),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scale {
  Wear(Wanted),
  Apply,
}

impl Subcommand for Scale {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    let sized = Size::VARIANTS.iter().copied().map(Wanted::Sized);
    let turned = Turn::VARIANTS.iter().copied().map(Wanted::Turned);

    Ok(sized.chain(turned).map(Scale::Wear).chain([Scale::Apply]))
  }

  fn spelling(self) -> Result<&'static str, Never> {
    match self {
      Scale::Wear(Wanted::Sized(size)) => size.written(),
      Scale::Wear(Wanted::Turned(turn)) => turn.written(),
      Scale::Apply => Ok(APPLY),
    }
  }

  fn about(self) -> Result<&'static str, Never> {
    Ok(match self {
      Scale::Wear(Wanted::Sized(_size)) => "draw everything at this size, and remember it",
      Scale::Wear(Wanted::Turned(_turn)) => "stand the screen this way up, and remember it",
      Scale::Apply => "wear what each screen remembers",
    })
  }
}

fn read_file(at: &std::path::Path) -> Result<String, Never> {
  Ok(
    match LocalFiles::run(console_core_atomic_writes::text_or_empty(at)) {
      Ok(message) => message,
      Err(fault) => {
        eprintln!("console-scale: {fault}");

        String::new()
      }
    },
  )
}

fn standing() -> Result<ExitCode, Never> {
  let Ok(monitors) = query_monitors();

  let monitors_3 = match monitors {
    Some(monitors_2) => monitors_2,
    None => return Ok(ExitCode::FAILURE),
  };

  let Ok(standing) = size::current_size(&monitors_3);
  let Ok(shown) = console_screen::shown(&monitors_3);

  Ok(match (standing, shown) {
    (Some(size), _) => {
      let Ok(written) = size.written();

      println!("{written}");

      ExitCode::SUCCESS
    }
    (None, Some(screen)) => {
      println!("{}", screen.scale);

      ExitCode::SUCCESS
    }
    (None, None) => {
      eprintln!("console-scale: the compositor said nothing about a screen");

      ExitCode::FAILURE
    }
  })
}

struct Parsed {
  asked: Option<Scale>,
  connector: Option<String>,
}

struct Adjustment {
  size: Option<Size>,
  turn: Option<Turn>,
  remembering: std::path::PathBuf,
  said: String,
}

fn main() -> ExitCode {
  let Ok(words) = console_application_settings::command::arguments(std::env::args());
  let Ok(code) = run_scale(&words);

  code
}

fn run_scale(words: &[String]) -> Result<ExitCode, Never> {
  let Ok(early) = display_command(words);

  match early {
    Some(code) => Ok(code),
    None => console_core_arguments::run_main(&COMMAND, words, parsed_scale, wear_scale),
  }
}

fn display_command(words: &[String]) -> Result<Option<ExitCode>, Never> {
  match words {
    [command, arguments @ ..] => display_or_scale(command, arguments),
    [] => Ok(None),
  }
}

fn display_or_scale(command: &str, arguments: &[String]) -> Result<Option<ExitCode>, Never> {
  match command {
    "display" => {
      let Ok(status) = display::run(arguments);

      Ok(Some(status))
    }
    _scale => Ok(None),
  }
}

fn wear_scale(parsed: Parsed) -> Result<ExitCode, Never> {
  let Ok(home) = person_home();
  let home_3 = match home {
    Some(home_2) => home_2,
    None => return Ok(ExitCode::FAILURE),
  };

  dispatch(&home_3, parsed.asked, parsed.connector)
}

fn parsed_scale(words: &[String]) -> Result<Parsed, console_core_arguments::ValidationError> {
  let line = read_with::<Scale, String>(&COMMAND, words)?;
  let Ok(asked) = line.subcommand();
  let Ok(connector) = line.value(OUTPUT);

  Ok(Parsed {
    asked,
    connector: connector.map(str::to_owned),
  })
}

fn person_home() -> Result<Option<std::path::PathBuf>, Never> {
  let Ok(said) = LocalPlaces::run(console_core_places::home());

  Ok(match said {
    Some(home) => Some(home),
    None => {
      eprintln!("console-scale: no HOME, so there is no one to remember for");

      None
    }
  })
}

fn dispatch(
  home: &std::path::Path,
  asked: Option<Scale>,
  connector: Option<String>,
) -> Result<ExitCode, Never> {
  match asked {
    Some(Scale::Wear(wanted)) => wear_wanted(home, connector, wanted),
    Some(Scale::Apply) => applied(home),
    None => standing(),
  }
}

fn wear_wanted(
  home: &std::path::Path,
  connector: Option<String>,
  wanted: Wanted,
) -> Result<ExitCode, Never> {
  let editing = match display::edit() {
    Ok(editing) => editing,
    Err(fault) => {
      let Ok(status) = display::failed(&fault.to_string());

      return Ok(status);
    }
  };
  let outputs = match console_compositor::LocalCompositor::run(console_compositor::ask(Outputs)) {
    Ok(outputs) => outputs,
    Err(fault) => {
      let Ok(status) = display::failed(&fault.to_string());

      return Ok(status);
    }
  };

  place_wanted(home, connector, wanted, editing, &outputs)
}

fn place_wanted(
  home: &std::path::Path,
  connector: Option<String>,
  wanted: Wanted,
  editing: std::fs::File,
  outputs: &[console_compositor::setup::Output],
) -> Result<ExitCode, Never> {
  let output = match display::selected(outputs, connector.as_deref()) {
    Ok(Some(output)) => output,
    Ok(None) => return display::failed("the display is no longer connected"),
  };
  let screen = match display::screen(output) {
    Ok(Some(screen)) => screen,
    Ok(None) => return display::failed("the display has no usable mode"),
  };

  remember_and_apply(
    home,
    wanted,
    Scene {
      output,
      outputs,
      screen: &screen,
    },
    editing,
  )
}

struct Scene<'a> {
  output: &'a console_compositor::setup::Output,
  outputs: &'a [console_compositor::setup::Output],
  screen: &'a console_screen::Screen,
}

fn remember_and_apply(
  home: &std::path::Path,
  wanted: Wanted,
  scene: Scene<'_>,
  editing: std::fs::File,
) -> Result<ExitCode, Never> {
  let Ok(turn) = wanted_turn(wanted);
  let kept = match remembers(home, Output(&scene.output.connector), scene.screen, turn) {
    Ok(kept) => kept,
    Err(why) => {
      eprintln!("console-scale: {why}, so there is nowhere to remember this");

      return Ok(ExitCode::FAILURE);
    }
  };
  let Ok(adjustment) = adjustment_of(wanted, &kept);

  store_adjustment(scene, editing, &adjustment)
}

fn wanted_turn(wanted: Wanted) -> Result<Option<Turn>, Never> {
  Ok(match wanted {
    Wanted::Turned(turn) => Some(turn),
    Wanted::Sized(_a_rung) => None,
  })
}

fn adjustment_of(wanted: Wanted, kept: &Remembers) -> Result<Adjustment, Never> {
  let (size, turn) = match wanted {
    Wanted::Sized(size) => (Some(size), kept.turn),
    Wanted::Turned(turn) => (kept.size, Some(turn)),
  };
  let Ok((remembering, said)) = remembered_words(wanted, kept);

  Ok(Adjustment {
    size,
    turn,
    remembering,
    said,
  })
}

fn remembered_words(
  wanted: Wanted,
  kept: &Remembers,
) -> Result<(std::path::PathBuf, String), Never> {
  Ok(match wanted {
    Wanted::Sized(size) => {
      let Ok(written) = size.written();

      (kept.size_at.clone(), written.to_string())
    }
    Wanted::Turned(turn) => {
      let Ok(written) = turn.written();

      (kept.turn_at.clone(), written.to_string())
    }
  })
}

fn store_adjustment(
  scene: Scene<'_>,
  editing: std::fs::File,
  adjustment: &Adjustment,
) -> Result<ExitCode, Never> {
  let Ok(made) = ensure_parent(&adjustment.remembering);

  match made {
    Some(code) => Ok(code),
    None => {
      let Ok(previous) = scene.output.rule(scene.outputs);
      let Ok(rule) = configuration(previous, scene.screen, adjustment.size, adjustment.turn);

      apply_remembered(scene.output, previous, rule, editing, adjustment)
    }
  }
}

fn ensure_parent(remembering: &std::path::Path) -> Result<Option<ExitCode>, Never> {
  match remembering.parent() {
    Some(holding) => make_holding(holding),
    None => Ok(None),
  }
}

fn make_holding(holding: &std::path::Path) -> Result<Option<ExitCode>, Never> {
  match LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    holding,
  )) {
    Ok(()) => Ok(None),
    Err(fault) => {
      let Ok(status) = display::failed(&format!("{}: {fault}", holding.display()));

      Ok(Some(status))
    }
  }
}

fn apply_remembered(
  output: &console_compositor::setup::Output,
  previous: OutputRule<'_>,
  rule: OutputRule<'_>,
  editing: std::fs::File,
  adjustment: &Adjustment,
) -> Result<ExitCode, Never> {
  match display::apply(rule, output.id) {
    Err(fault) => {
      let Ok(status) = display::restored(previous, rule, output.id, &fault.to_string());

      Ok(status)
    }
    Ok(_) => write_remembered(output, previous, rule, editing, adjustment),
  }
}

fn write_remembered(
  output: &console_compositor::setup::Output,
  previous: OutputRule<'_>,
  rule: OutputRule<'_>,
  editing: std::fs::File,
  adjustment: &Adjustment,
) -> Result<ExitCode, Never> {
  match LocalFiles::run(console_core_atomic_writes::whole(
    &adjustment.remembering,
    format!("{}\n", adjustment.said).as_bytes(),
  )) {
    Err(fault) => {
      let Ok(status) = display::restored(previous, rule, output.id, &fault.to_string());

      Ok(status)
    }
    Ok(_) => restart_panels(editing),
  }
}

fn restart_panels(editing: std::fs::File) -> Result<ExitCode, Never> {
  drop(editing);
  let Ok(control) = console_compositor::LocalCompositor::run(
    |connection: &mut console_compositor::LocalCompositor| {
      console_compositor::socket::Connection::native_control(connection)
    },
  );
  let panels = control.map_or(PanelRefresh::RestartServices, |_| {
    PanelRefresh::CompositorManaged
  });

  match panels {
    PanelRefresh::CompositorManaged => Ok(ExitCode::SUCCESS),
    PanelRefresh::RestartServices => restart_bar(),
  }
}

fn restart_bar() -> Result<ExitCode, Never> {
  let Ok(mut asking) = Program::Systemctl.command();

  match console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    asking.args(["--user", "restart", BAR, HOME]),
  ) {
    Ok(status) => restart_status(status),
    Err(fault) => {
      eprintln!("console-scale: restarting {BAR} and {HOME} failed: {fault}");

      Ok(ExitCode::SUCCESS)
    }
  }
}

fn restart_status(status: std::process::ExitStatus) -> Result<ExitCode, Never> {
  match status.code() {
    Some(0) => {}
    Some(_) | None => eprintln!("console-scale: restarting {BAR} and {HOME} returned {status}"),
  }

  Ok(ExitCode::SUCCESS)
}

struct Remembers {
  size: Option<Size>,
  turn: Option<Turn>,
  size_at: std::path::PathBuf,
  turn_at: std::path::PathBuf,
}

fn remembers(
  home: &std::path::Path,
  panel: Output<'_>,
  screen: &console_screen::Screen,
  wanted: Option<Turn>,
) -> Result<Remembers, Unnamed> {
  let turn_at = turning::at(home, panel)?;
  let Ok(written) = read_file(&turn_at);
  let Ok(turn) = Turn::of(&written);
  let Ok(standing) = standing_screen(screen, wanted.or(turn));
  let (size, size_at) = saved_size(home, panel, &standing)?;

  Ok(Remembers {
    size,
    turn,
    size_at,
    turn_at,
  })
}

fn standing_screen(
  screen: &console_screen::Screen,
  turn: Option<Turn>,
) -> Result<console_screen::Screen, Never> {
  Ok(match turn {
    Some(turn_2) => {
      let Ok(turned) = turning::rotate(screen, turn_2);

      turned
    }
    None => *screen,
  })
}

fn saved_size(
  home: &std::path::Path,
  panel: Output<'_>,
  standing: &console_screen::Screen,
) -> Result<(Option<Size>, std::path::PathBuf), Unnamed> {
  let Ok(shape) = standing.shape();
  let size_at = size::at(home, panel, shape)?;
  let Ok(written) = read_file(&size_at);
  let Ok(said) = Size::of(&written);
  let size = match said {
    Some(size) => Some(size),
    None => other_size(home, panel, shape)?,
  };

  Ok((size, size_at))
}

fn other_size(
  home: &std::path::Path,
  panel: Output<'_>,
  shape: console_screen::Shape,
) -> Result<Option<Size>, Unnamed> {
  let Ok(other) = shape.other();
  let at = size::at(home, panel, other)?;
  let Ok(written) = read_file(&at);
  let Ok(said) = Size::of(&written);

  Ok(said)
}

fn applied(home: &std::path::Path) -> Result<ExitCode, Never> {
  let _editing = match display::edit_for_restore() {
    Ok(_editing) => _editing,
    Err(fault) => {
      console_core_logging::warn!(
        "console-scale: could not restore saved display settings: {fault}"
      );
      return Ok(ExitCode::SUCCESS);
    }
  };

  let outputs = match console_compositor::LocalCompositor::run(console_compositor::ask(Outputs)) {
    Ok(outputs) => outputs,
    Err(fault) => {
      eprintln!("console-scale: {fault}");
      return Ok(ExitCode::SUCCESS);
    }
  };

  for output in &outputs {
    let Ok(()) = apply_output(home, output, &outputs);
  }

  Ok(ExitCode::SUCCESS)
}

fn apply_output(
  home: &std::path::Path,
  output: &console_compositor::setup::Output,
  outputs: &[console_compositor::setup::Output],
) -> Result<(), Never> {
  let Ok(detected) = output_screen(output);
  let screen = match detected {
    Some(found) => found,
    None => return Ok(()),
  };
  let kept = match remembers(home, Output(&output.connector), &screen, None) {
    Ok(kept) => kept,
    Err(fault) => {
      eprintln!("console-scale: {fault}");

      return Ok(());
    }
  };

  apply_kept(output, outputs, &screen, kept.size, kept.turn)
}

fn output_screen(
  output: &console_compositor::setup::Output,
) -> Result<Option<console_screen::Screen>, Never> {
  display::screen(output)
}

fn apply_kept(
  output: &console_compositor::setup::Output,
  outputs: &[console_compositor::setup::Output],
  screen: &console_screen::Screen,
  size: Option<Size>,
  turn: Option<Turn>,
) -> Result<(), Never> {
  match (size, turn) {
    (None, None) => Ok(()),
    (size_2, turn_2) => {
      let Ok(previous) = output.rule(outputs);
      let Ok(rule) = configuration(previous, screen, size_2, turn_2);

      match display::apply(rule, output.id) {
        Err(fault) => {
          let Ok(_) = display::restored(previous, rule, output.id, &fault.to_string());

          Ok(())
        }
        Ok(_) => Ok(()),
      }
    }
  }
}

#[must_use]
fn configuration<'a>(
  previous: OutputRule<'a>,
  screen: &console_screen::Screen,
  size: Option<Size>,
  turn: Option<Turn>,
) -> core::result::Result<OutputRule<'a>, Never> {
  let standing = match turn {
    Some(turn_2) => {
      let Ok(turned) = turning::rotate(screen, turn_2);

      turned
    }
    None => *screen,
  };
  let scale = match size {
    Some(size_2) => {
      let Ok(scale) = size_2.scale_on(&standing);

      let Ok(adjusted) = console_application_settings::display::pixel_aligned_scale(
        previous.mode,
        OutputScale(scale),
      );
      adjusted
    }
    None => OutputScale(standing.scale),
  };
  let Ok(transform) = standing.transform.number();
  Ok(OutputRule {
    scale,
    transform,
    touch: TouchUpdate::from(matches!(
      (
        previous.connector.starts_with("eDP-"),
        transform != previous.transform
      ),
      (true, true)
    )),
    ..previous
  })
}

fn query_monitors() -> Result<Option<Vec<console_compositor::Monitor>>, Never> {
  Ok(
    match console_compositor::LocalCompositor::run(console_compositor::ask(
      console_compositor::Monitors,
    )) {
      Ok(monitors) => Some(monitors),
      Err(why) => {
        eprintln!("console-scale: {why}");

        None
      }
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arguments::ValidationError;

  #[test]
  fn every_size_and_every_turn_is_a_word_it_reads() -> Result<(), ValidationError> {
    let sized = Size::VARIANTS.iter().copied().map(Wanted::Sized);
    let turned = Turn::VARIANTS.iter().copied().map(Wanted::Turned);

    for wanted in sized.chain(turned) {
      let Ok(word) = Scale::Wear(wanted).spelling();
      let line = read_with::<Scale, &str>(&COMMAND, &[word]);
      let read = line?;

      assert_eq!(read.subcommand(), Ok(Some(Scale::Wear(wanted))), "{word}");
    }

    Ok(())
  }
}
