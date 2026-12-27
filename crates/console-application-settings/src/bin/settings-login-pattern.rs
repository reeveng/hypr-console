//! The pattern the login window asks for, chosen or forgotten.
//!
//!     settings-login-pattern
//!     settings-login-pattern off
//!
//! What is decided is `console_application_settings::login`; this is the surface it is
//! drawn on and the file it ends in. It is drawn over the desktop the way a
//! panel is, so the pad arrives as the keys every panel already reads and a
//! finger as the touches every panel already hears, and the picture is the
//! greeter's own, so the dots are where they will be at login.

use console_core_places::LocalPlaces;
use console_panel_user_interface::ui::theme::{LocalPalette, worn};
use std::path::Path;
use std::process::ExitCode;

use console_application_settings::login::{
  Drawing, LoginPattern, LoginPatternEffect, LoginPatternEvent,
};
use console_core_arguments::{Operands, Subcommand, read_with};
use console_core_color::palette::{Wearing, WearingError};
use console_core_external_programs::Program;
use console_core_geometry::Size;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_state_machine::{Machine, Transition};
use console_core_words::Words;
use console_login_greeter::picture::render;
use console_login_greeter::session::{press, touch};
use console_login_window::stored_pattern::{self, PatternStoreError};
use console_panel_user_interface::ui::painting::{Rendered, painter};
use console_panel_user_interface::ui::surface::{
  Anchor, Closed, Keyboard, KeyboardEvent, Margin, Room, Surface, SurfaceError, Under, Wanted,
};
use console_program_contract::{Effect, Event, Exit};

const WHO: &str = "settings-login-pattern";

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: WHO,
  about: "choose the pattern the login window asks for",
  flags: &[],
  operands: Operands::None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Pattern {
  #[words(
    word = "off",
    about = "forget the pattern, so the login window asks for none"
  )]
  Off,
}

impl Subcommand for Pattern {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Pattern::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Pattern::about(self)
  }
}

enum LoginPatternError {
  Homeless,
  Palette(WearingError),
  Surface(SurfaceError),
  Store(PatternStoreError),
}

impl std::fmt::Display for LoginPatternError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      LoginPatternError::Homeless => write!(to, "there is no home to keep a pattern in"),
      LoginPatternError::Palette(why) => write!(to, "{why}"),
      LoginPatternError::Surface(why) => write!(to, "no surface to draw on: {why}"),
      LoginPatternError::Store(why) => write!(to, "{why}"),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
  Continue,
  Finished,
}

fn main() -> ExitCode {
  let Ok(code) =
    console_application_settings::command::run(std::env::args(), &COMMAND, request, carry);

  code
}

fn request(words: &[String]) -> Result<Option<Pattern>, console_core_arguments::ValidationError> {
  let line = read_with::<Pattern, String>(&COMMAND, words)?;
  let Ok(asked) = line.subcommand();

  Ok(asked)
}

fn carry(asked: Option<Pattern>) -> Result<(), LoginPatternError> {
  let Ok(location) = LocalPlaces::run(console_core_places::home());
  let home = location.ok_or(LoginPatternError::Homeless)?;

  match asked {
    None => run(&home),
    Some(Pattern::Off) => {
      console_core_atomic_writes::LocalFiles::run(stored_pattern::remove(&home))
        .map_err(LoginPatternError::Store)
        .map(|()| {
          let Ok(explicit_value) = reload_idle();
          explicit_value
        })
    }
  }
}

fn run(home: &Path) -> Result<(), LoginPatternError> {
  let worn = LocalPalette::run(worn()).map_err(LoginPatternError::Palette);
  let wearing = worn?;
  let connected = Surface::run(Surface::connect());
  let mut surface = connected.map_err(LoginPatternError::Surface)?;
  let wanted = Wanted {
    namespace: WHO.to_string(),
    anchor: Anchor::Whole,
    size: Size {
      width: 0,
      height: 0,
    },
    margin: Margin::default(),
    keyboard: Keyboard::Takes,
    room: Room::Over,
    under: Under::None,
  };
  let shown = surface.perform(Surface::show(&wanted));

  shown.map_err(LoginPatternError::Surface)?;

  let Ok(Transition { state, effects: _ }) = LoginPattern::initial_transition(&(), None);
  let turned = console_core_iteration::iterate(
    (surface, state, Rendered::default()),
    |(surface_2, drawing, rendered)| {
      let Ok(step) = step_pattern(surface_2, drawing, rendered, &wearing, home);

      Ok(step)
    },
  );

  match turned {
    Ok(turned_2) => turned_2,
    Err(_endless) => Ok(()),
  }
}

fn step_pattern(
  mut surface: Surface,
  mut drawing: Drawing,
  mut rendered: Rendered,
  wearing: &Wearing,
  home: &Path,
) -> Result<
  Step<(Surface, Drawing, Rendered), Result<(), LoginPatternError>>,
  Never,
> {
  Ok(
    match turn(&mut surface, &mut drawing, &mut rendered, (wearing, home)) {
      Ok(Flow::Continue) => Step::Again((surface, drawing, rendered)),
      Ok(Flow::Finished) => Step::Halt(Ok(())),
      Err(fault) => Step::Halt(Err(fault)),
    },
  )
}

fn turn(
  surface: &mut Surface,
  drawing: &mut Drawing,
  rendered: &mut Rendered,
  (wearing, home): (&Wearing, &Path),
) -> Result<Flow, LoginPatternError> {
  let Ok(()) = draw(surface, drawing, wearing, rendered);
  let waited = surface.perform(Surface::wait(&[], None));

  waited.map_err(LoginPatternError::Surface)?;

  let Ok(closed) = surface.closed();

  match closed {
    Closed::Yes => Ok(Flow::Finished),
    Closed::No => collect_events(surface, drawing, home),
  }
}

fn collect_events(
  surface: &mut Surface,
  drawing: &mut Drawing,
  home: &Path,
) -> Result<Flow, LoginPatternError> {
  let Ok(keys) = surface.keyboard_events();
  let Ok(pointer) = surface.pointer_events();
  let Ok(logical) = surface.logical();
  let pressed = keys.into_iter().flat_map(|KeyboardEvent::Down { key }| {
    let Ok(press) = press(key);

    press.map(LoginPatternEvent::Pressed)
  });
  let touched = pointer.into_iter().flat_map(|event| {
    let Ok(touch) = touch(event, logical);

    touch.map(LoginPatternEvent::Touched)
  });
  let mut flow = Flow::Continue;

  for event in pressed.chain(touched) {
    let Ok(next) = next_flow(flow, drawing, event, home);
    let advanced = next?;
    flow = advanced;
  }

  Ok(flow)
}

fn next_flow(
  flow: Flow,
  drawing: &mut Drawing,
  event: LoginPatternEvent,
  home: &Path,
) -> Result<Result<Flow, LoginPatternError>, Never> {
  Ok(match flow {
    Flow::Finished => Ok(Flow::Finished),
    Flow::Continue => apply_event(drawing, event, home),
  })
}

fn apply_event(
  drawing: &mut Drawing,
  event: LoginPatternEvent,
  home: &Path,
) -> Result<Flow, LoginPatternError> {
  let Ok(Transition { state, effects }) =
    LoginPattern::transition(drawing.clone(), Event::Custom(event));

  *drawing = state;

  for effect in effects {
    match effect {
      Effect::Custom(LoginPatternEffect::Save(secret)) => {
        let Ok(letters) = secret.as_str();

        save_pattern(letters, home)?;
      }
      Effect::Stop(Exit::Success | Exit::Failure(_)) => return Ok(Flow::Finished),
      Effect::Run(_)
      | Effect::Stream(_)
      | Effect::Fork(_)
      | Effect::Interrupt(_)
      | Effect::Prompt(_)
      | Effect::Spawn(_)
      | Effect::Subscribe(_)
      | Effect::Unsubscribe(_)
      | Effect::Write(_)
      | Effect::Notify(_)
      | Effect::Print(_) => {}
    }
  }

  Ok(Flow::Continue)
}

fn save_pattern(letters: &str, home: &Path) -> Result<(), LoginPatternError> {
  let hashed = stored_pattern::hashed(letters);
  let hash = hashed.map_err(LoginPatternError::Store)?;
  let stored = console_core_atomic_writes::LocalFiles::run(stored_pattern::store(home, &hash));

  stored.map_err(LoginPatternError::Store)?;
  let Ok(()) = reload_idle();

  Ok(())
}

fn reload_idle() -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(mut systemctl) = Program::Systemctl.command();
    let unit = console_lock_screen::idle::SERVICE;

    match console_program_lifetime::Effect::run(
      console_program_lifetime::wait_for_exit(),
      systemctl.args(["--user", "--no-block", "try-restart", unit]),
    ) {
      Ok(status) => match status.code() {
        Some(0) => {}
        Some(_) | None => eprintln!("{WHO}: reloading {unit}: {status}"),
      },
      Err(fault) => eprintln!("{WHO}: reloading {unit}: {fault}"),
    }
  };

  Ok(())
}

fn draw(
  surface: &mut Surface,
  drawing: &Drawing,
  wearing: &Wearing,
  rendered: &mut Rendered,
) -> Result<(), Never> {
  let Ok(logical) = surface.logical();
  let logical_3 = match logical {
    Some(logical_2) => logical_2,
    None => return Ok(()),
  };
  let Ok(button) = drawing.button();
  let Ok(shapes) = render(&drawing.greeting, wearing, logical_3, button);

  let Ok(wanted) = rendered.wanted(shapes);

  paint(surface, logical_3, wanted)
}

fn paint(
  surface: &mut Surface,
  logical: Size<u32>,
  wanted: Option<&[console_panel_user_interface::ui::shapes::Shape]>,
) -> Result<(), Never> {
  match wanted {
    Some(shapes) => redraw(surface, logical, shapes),
    None => Ok(()),
  }
}

fn redraw(
  surface: &mut Surface,
  logical: Size<u32>,
  shapes: &[console_panel_user_interface::ui::shapes::Shape],
) -> Result<(), Never> {
  let Ok(()) = surface.resize(logical);
  let Ok(painting) = painter(logical, shapes, "settings-login-pattern");

  match surface.perform(Surface::redraw(painting)) {
    Ok(()) => {}
    Err(fault) => eprintln!("settings-login-pattern: drawing the pattern failed: {fault}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arguments::{Reason, ValidationError};

  #[test]
  fn off_forgets_nothing_chooses_and_it_refuses_anything_else() -> Result<(), ValidationError> {
    let choosing = read_with::<Pattern, &str>(&COMMAND, &[])?;
    let off = read_with::<Pattern, &str>(&COMMAND, &["off"])?;
    let twice = read_with::<Pattern, &str>(&COMMAND, &["off", "off"]);

    assert_eq!(choosing.subcommand(), Ok(None));
    assert_eq!(off.subcommand(), Ok(Some(Pattern::Off)));
    assert_eq!(
      twice.map_err(|refusal| refusal.reason),
      Err(Reason::ExtraArgument("off".to_string()))
    );

    Ok(())
  }
}
