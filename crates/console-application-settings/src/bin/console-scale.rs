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

use console_core_schema::{Codec, Effect};
use console_device_locations::LocalPlaces;
use console_operating_system_atomic_writes::{LocalFiles, Reader};
use std::process::ExitCode;

use console_application_settings::screens::{self, Output, TURN, Unnamed};
use console_application_settings::size::{self, Size};
use console_application_settings::turning::{self, Turn};
use console_compositor::setup::{OutputRule, OutputScale, Outputs, TouchUpdate};
use console_core_arguments::{Flag, Operands, Subcommand, Takes, read_with};
use console_core_never::Never;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;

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

fn standing() -> Result<ExitCode, Never> {
  let Ok(monitors) = query_monitors();

  let monitors_3 = match monitors {
    Some(monitors_2) => monitors_2,
    None => return Ok(ExitCode::FAILURE),
  };

  let Ok(standing) = size::current_size(&monitors_3);
  let Ok(shown) = console_device_screen::shown(&monitors_3);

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
  preferences: Preferences,
  remembering: std::path::PathBuf,
  said: String,
}

console_core_failures::failure! {
  #[derive(Debug)]
  enum AdjustmentError {
    Path(fault: Unnamed) => fault,
    InvalidChoice(fault: console_core_schema::Unknown) => "invalid display choice: {fault:?}",
  }
}

impl std::error::Error for AdjustmentError {}

impl From<Unnamed> for AdjustmentError {
  fn from(fault: Unnamed) -> Self {
    Self::Path(fault)
  }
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
  let Ok(said) = LocalPlaces::run(console_device_locations::home());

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
  screen: &'a console_device_screen::Screen,
}

fn remember_and_apply(
  home: &std::path::Path,
  wanted: Wanted,
  scene: Scene<'_>,
  editing: std::fs::File,
) -> Result<ExitCode, Never> {
  let panel = Output(&scene.output.connector);
  let adjustment = match LocalFiles::run(adjustment_of(home, panel, scene.screen, wanted)) {
    Ok(adjustment) => adjustment,
    Err(fault) => return display::failed(&format!("console-scale: {fault}")),
  };

  store_adjustment(scene, editing, &adjustment)
}

#[must_use = "prepare the checked value and its path before applying the live change"]
fn adjustment_of<Files: Reader>(
  home: &std::path::Path,
  panel: Output<'_>,
  screen: &console_device_screen::Screen,
  wanted: Wanted,
) -> impl Effect<Adjustment, AdjustmentError, Files> {
  move |files: &mut Files| {
    let preferences = resolve(home, panel, screen, Some(wanted)).run(files)?;
    let (path, encoded) = match wanted {
      Wanted::Sized(size) => {
        let Ok(shape) = preferences.standing.shape();
        let Ok(setting) = screens::scale(shape);
        (setting.at(home, panel), setting.encode(&size))
      }
      Wanted::Turned(turn) => (TURN.at(home, panel), TURN.encode(&turn)),
    };
    let remembering = path?;
    let said = encoded.map_err(AdjustmentError::InvalidChoice)?;

    Ok(Adjustment {
      preferences,
      remembering,
      said,
    })
  }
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
      let Ok(rule) = configuration(previous, &adjustment.preferences);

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
  match LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::create_folders(holding),
  ) {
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
  match LocalFiles::run(console_operating_system_atomic_writes::whole(
    &adjustment.remembering,
    adjustment.said.as_bytes(),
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

struct Preferences {
  standing: console_device_screen::Screen,
  size: Option<Size>,
  turn: Option<Turn>,
}

#[must_use = "determine the target orientation before reading its zoom"]
fn orientation<Files: Reader>(
  home: &std::path::Path,
  panel: Output<'_>,
  screen: &console_device_screen::Screen,
  wanted: Option<Wanted>,
) -> impl Effect<(Option<Turn>, console_device_screen::Screen), Unnamed, Files> {
  move |files: &mut Files| {
    let turn = match wanted {
      Some(Wanted::Turned(turn)) => Some(turn),
      Some(Wanted::Sized(_)) | None => TURN.load(home, panel).run(files)?,
    };
    let standing = match turn {
      Some(choice) => {
        let Ok(turned) = turning::rotate(screen, choice);
        turned
      }
      None => *screen,
    };
    Ok((turn, standing))
  }
}

#[must_use = "read only the choices not supplied by the request"]
fn resolve<Files: Reader>(
  home: &std::path::Path,
  panel: Output<'_>,
  screen: &console_device_screen::Screen,
  wanted: Option<Wanted>,
) -> impl Effect<Preferences, Unnamed, Files> {
  move |files: &mut Files| {
    let (turn, standing) = orientation(home, panel, screen, wanted).run(files)?;
    let size = match wanted {
      Some(Wanted::Sized(size)) => Some(size),
      Some(Wanted::Turned(_)) | None => {
        let Ok(shape) = standing.shape();
        panel.saved_size(home, shape).run(files)?
      }
    };

    Ok(Preferences {
      standing,
      size,
      turn,
    })
  }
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
  let kept = match LocalFiles::run(resolve(home, Output(&output.connector), &screen, None)) {
    Ok(kept) => kept,
    Err(fault) => {
      eprintln!("console-scale: {fault}");

      return Ok(());
    }
  };

  apply_kept(output, outputs, &kept)
}

fn output_screen(
  output: &console_compositor::setup::Output,
) -> Result<Option<console_device_screen::Screen>, Never> {
  display::screen(output)
}

fn apply_kept(
  output: &console_compositor::setup::Output,
  outputs: &[console_compositor::setup::Output],
  kept: &Preferences,
) -> Result<(), Never> {
  match (kept.size, kept.turn) {
    (None, None) => Ok(()),
    (Some(_), None | Some(_)) | (None, Some(_)) => {
      let Ok(previous) = output.rule(outputs);
      let Ok(rule) = configuration(previous, kept);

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
  preferences: &Preferences,
) -> core::result::Result<OutputRule<'a>, Never> {
  let standing = &preferences.standing;
  let scale = match preferences.size {
    Some(size_2) => {
      let Ok(scale) = size_2.scale_on(standing);

      let Ok(adjusted) = console_application_settings::display::pixel_aligned_scale(
        previous.mode,
        OutputScale(scale),
      );
      adjusted
    }
    None => OutputScale(standing.scale),
  };
  let Ok(transform) = standing.transform.number();
  let Ok(touch) = TouchUpdate::for_transform(previous.connector, previous.transform, transform);
  Ok(OutputRule {
    scale,
    transform,
    touch,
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
  use console_compositor::setup::RefreshHertz;
  use console_core_arguments::ValidationError;
  use console_device_screen::Transform;
  use std::path::{Path, PathBuf};

  #[derive(Default)]
  struct Files(std::collections::BTreeMap<PathBuf, Vec<u8>>);

  impl Reader for Files {
    fn bytes_up_to(&mut self, at: &Path, _: u64) -> std::io::Result<Vec<u8>> {
      self
        .0
        .get(at)
        .cloned()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
    }
  }

  impl Files {
    fn remember(&mut self, adjustment: Adjustment) -> Result<(), Never> {
      self
        .0
        .insert(adjustment.remembering, adjustment.said.into_bytes());
      Ok(())
    }
  }

  fn two_orientations(
    home: &Path,
    panel: Output<'_>,
    screen: &console_device_screen::Screen,
  ) -> Result<Files, AdjustmentError> {
    let mut files = Files::default();
    let change = |wanted| adjustment_of(home, panel, screen, wanted);

    let landscape = change(Wanted::Sized(Size::Bigger)).run(&mut files)?;
    let wider = screens::SCALE_WIDER.at(home, panel)?;
    assert_eq!(landscape.remembering, wider);
    let Ok(()) = files.remember(landscape);
    let left = change(Wanted::Turned(Turn::Left)).run(&mut files)?;
    assert_eq!(left.preferences.size, Some(Size::Bigger));
    assert_eq!(left.preferences.standing.transform, Transform::Degrees180);
    let Ok(()) = files.remember(left);
    let portrait = change(Wanted::Sized(Size::Normal)).run(&mut files)?;
    let taller = screens::SCALE_TALLER.at(home, panel)?;
    assert_eq!(portrait.remembering, taller);
    let Ok(()) = files.remember(portrait);
    Ok(files)
  }

  #[test]
  fn zoom_follows_the_target_orientation_and_replays_per_connector()
  -> Result<(), Box<dyn std::error::Error>> {
    let home = Path::new("/home/test");
    let panel = Output("eDP-1");
    let screen = console_device_screen::from_hyprland_config()?;
    let mut files = two_orientations(home, panel, &screen)?;

    let saved = resolve(home, panel, &screen, None).run(&mut files)?;
    assert_eq!(saved.size, Some(Size::Normal));
    assert_eq!(saved.turn, Some(Turn::Left));
    let upright =
      adjustment_of(home, panel, &screen, Wanted::Turned(Turn::Upright)).run(&mut files)?;
    assert_eq!(upright.preferences.size, Some(Size::Bigger));
    let other = resolve(home, Output("HDMI-A-1"), &screen, None).run(&mut files)?;
    assert_eq!((other.turn, other.size), (None, None));
    Ok(())
  }

  fn with_invalid_portrait(home: &Path, panel: Output<'_>) -> Result<Files, Unnamed> {
    let turn = TURN.at(home, panel)?;
    let wider = screens::SCALE_WIDER.at(home, panel)?;
    let taller = screens::SCALE_TALLER.at(home, panel)?;
    let mut files = Files::default();
    files.0.insert(turn, b"right\n".to_vec());
    files.0.insert(wider, b"bigger\n".to_vec());
    files.0.insert(taller, b"bad\n".to_vec());
    Ok(files)
  }

  #[test]
  fn replay_uses_the_rotated_width_and_updates_touch_only_on_the_internal_panel()
  -> Result<(), Box<dyn std::error::Error>> {
    let home = Path::new("/home/test");
    let screen = console_device_screen::from_hyprland_config()?;

    for (connector, touch) in [
      ("eDP-1", TouchUpdate::Rotate),
      ("card2:eDP-1", TouchUpdate::Rotate),
      ("DP-1", TouchUpdate::Preserve),
      ("card2:DP-1", TouchUpdate::Preserve),
    ] {
      let panel = Output(connector);
      let mut files = with_invalid_portrait(home, panel)?;
      let saved = resolve(home, panel, &screen, None).run(&mut files)?;
      let previous = OutputRule {
        connector,
        mode: (1600, 2560),
        position: (0, 0),
        refresh: RefreshHertz(144.0),
        scale: OutputScale(2.5),
        transform: 1,
        mirror: None,
        touch: TouchUpdate::Preserve,
      };
      let Ok(rule) = configuration(previous, &saved);
      assert_eq!((rule.transform, rule.scale.0, rule.touch), (0, 2.0, touch));
    }

    Ok(())
  }

  #[test]
  fn every_size_and_every_turn_is_a_word_it_reads() -> Result<(), ValidationError> {
    let sized = Size::VARIANTS.iter().copied().map(Wanted::Sized);
    let turned = Turn::VARIANTS.iter().copied().map(Wanted::Turned);

    for wanted in sized.chain(turned) {
      let Ok(word) = Scale::Wear(wanted).spelling();
      let line = read_with::<Scale, &str>(&COMMAND, &[word]);
      let read = line?;

      assert_eq!(read.subcommand(), Ok(Some(Scale::Wear(wanted))), "{word}");

      let request = parsed_scale(&["--output".to_owned(), "DP-2".to_owned(), word.to_owned()])?;
      assert_eq!(request.connector.as_deref(), Some("DP-2"));
      assert_eq!(request.asked, Some(Scale::Wear(wanted)));
    }

    Ok(())
  }
}
