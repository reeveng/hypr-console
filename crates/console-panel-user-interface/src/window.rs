//! Document windows share launch, session reporting, frame invalidation and shutdown.
//! Applications restore their own documents and decide when their position changes.

use console_core_effect::portable::Effect;
use console_device_locations::LocalPlaces;
use console_device_locations::session::LocalSessions;
use console_core_time::Duration;
use std::fmt::Display;
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_core_arguments::{Command, CommandLine, NoSubcommand, read, run_main};
use console_core_color::Oklch;
use console_core_color::palette::{PaletteError, Wearing};
use console_core_geometry::{Point, Size};
use console_device_internal_programs::InternalProgram;
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::toward_zero_i32;
use console_core_shapes::{Edge, Panel, Round, Shape};
use console_core_state_machine::SingleEffectMachine;
use console_draw_surface::{
  Closed, KeyPress, Keysym, PhysicalKeyPress, PointerEvent, Surface, SurfaceError, Window,
  WindowCloseRequest,
};

use crate::frame_target::{Frame, Request, Scene, Target};
use crate::keys::{Driving, Navigation, NavigationEffect, NavigationInput, NavigationKeys};
use crate::page::{ActionOutcome, Aside, Handler, Page, Row, Rows};
use crate::picker::{self, Alone};
use crate::ui::{field, theme};

mod panel;
mod recovery;
pub mod session;
pub use console_operating_system::recovery::{Recovery, Review};
pub use console_program_contract::recovery::Policy;
pub use panel::{PanelCheckpoint, PanelLifetime};
pub use session::Session;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update {
  None,
  Redraw,
  Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edits {
  Saved,
  Unsaved,
}

#[doc = "Closing the prompt or declining confirmation preserves the recovery copy."]
pub fn review(modified: std::time::SystemTime) -> Result<Review, Never> {
  let Ok(age) = draft_age(modified);
  let (send, receive) = std::sync::mpsc::sync_channel(1);
  let Ok(()) = crate::surface::show_modal(move || {
    let mut rows = Vec::new();

    for (name, value) in [
      ("Review recovered draft", Review::Open),
      ("Later", Review::Later),
      ("Discard…", Review::Discard),
    ] {
      let choice = send.clone();
      let Ok(action) = Handler::call(move |_| {
        let _once = choice.try_send(value);
        ActionOutcome::Close
      });
      let Ok(row) = Row::new(name, Aside(""), action);
      rows.push(row);
    }

    let Ok(page) = Page::new(&format!("Recover unsaved work  {age}"), Rows::Fixed(rows));
    vec![page]
  });

  review_choice(receive.try_iter().next())
}

fn draft_age(modified: std::time::SystemTime) -> Result<String, Never> {
  use console_operating_system::wall_clock::{SystemWallClock, from_system_time, wall_time};

  let Ok(saved) = from_system_time(modified);
  let Ok(current) = console_operating_system::run_shared(wall_time(), &SystemWallClock);
  let Ok(age) = current.elapsed_since(saved);
  let minutes = age.and_then(|span| span.as_secs().checked_div(60));

  Ok(match minutes {
    Some(0) => "Just now".to_owned(),
    Some(count) => format!("{count} min ago"),
    None => String::new(),
  })
}

fn review_choice(choice: Option<Review>) -> Result<Review, Never> {
  Ok(match choice {
    Some(Review::Discard) => {
      let Ok(answer) = Edits::Unsaved.confirm_close();

      match answer {
        ActionOutcome::Close => Review::Discard,
        ActionOutcome::Stay => Review::Later,
      }
    }
    Some(Review::Open) => Review::Open,
    Some(Review::Later) | None => Review::Later,
  })
}

impl Edits {
  fn exit(self, document: &mut impl Document) -> Result<Update, Never> {
    let Ok(outcome) = self.confirm_close();

    Ok(match (outcome, self) {
      (ActionOutcome::Stay, _) => Update::Redraw,
      (ActionOutcome::Close, Edits::Saved) => Update::Exit,
      (ActionOutcome::Close, Edits::Unsaved) => match document.recovery().discard() {
        Ok(()) => Update::Exit,
        Err(fault) => {
          let Ok(()) = recovery::failed(document, "Could not discard recovery copy", fault);
          Update::Redraw
        }
      },
    })
  }

  #[doc = "Only an explicit choice to discard may abandon an edit that failed to save."]
  pub fn confirm_close(self) -> Result<ActionOutcome, Never> {
    match self {
      Self::Saved => return Ok(ActionOutcome::Close),
      Self::Unsaved => {}
    }

    let (discard, choice) = std::sync::mpsc::sync_channel(1);
    let build = move || {
      let Ok(cancel) = Handler::call(|_| ActionOutcome::Close);
      let Ok(accept) = Handler::call(move |_| {
        let _once = discard.try_send(ActionOutcome::Close);
        ActionOutcome::Close
      });
      let Ok(keep) = Row::new("Keep editing", Aside(""), cancel);
      let Ok(lose) = Row::new("Discard changes", Aside(""), accept);
      let Ok(page) = Page::new("Discard unsaved changes?", Rows::Fixed(vec![keep, lose]));
      vec![page]
    };
    let Ok(()) = crate::surface::show_modal(build);

    Ok(match choice.try_iter().next() {
      Some(answer) => answer,
      None => ActionOutcome::Stay,
    })
  }
}

pub trait Responder {
  fn key_pressed(&mut self, key: Keysym, room: Size<u32>) -> Result<Update, Never> {
    let Ok(press) = KeyPress::unmodified(key);

    self.key_pressed_with_modifiers(press, room)
  }

  fn key_pressed_with_modifiers(
    &mut self,
    press: KeyPress,
    room: Size<u32>,
  ) -> Result<Update, Never>;

  fn physical_key_pressed(
    &mut self,
    press: PhysicalKeyPress,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    self.key_pressed_with_modifiers(press.translated, room)
  }

  fn pointer_event(&mut self, event: PointerEvent, room: Size<u32>) -> Result<Update, Never>;
}

pub struct Launch {
  pub home: PathBuf,
  pub wearing: Wearing,
  pub line: CommandLine<NoSubcommand>,
}

pub trait Document: Responder + Sized {
  const TITLE: &'static str;
  type Snapshot: console_core_state_machine::RecoveryRecord + Clone;

  fn recovery(&mut self) -> &mut Recovery<Self::Snapshot>;

  #[doc = "Select the data for recovery. None means no outstanding draft."]
  fn snapshot(&self) -> Result<Option<Self::Snapshot>, Never>;

  fn position(&self) -> Result<Vec<String>, Never>;

  fn start(launch: Launch) -> Result<Self, Never>;

  fn clipboard(&self) -> Result<&field::clipboard::Clipboard, Never>;

  fn drive(&mut self, surface: &mut Surface, session: &mut Session) -> Result<(), SurfaceError>;

  fn edits(&self) -> Result<Edits, Never>;

  fn finish(&mut self) -> Result<(), Never>;
}

enum WindowError {
  NoHome(&'static str),
  Palette(PaletteError),
  Surface(SurfaceError),
}

impl Display for WindowError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::NoHome(title) => write!(to, "HOME is not set, so there is no {title} folder"),
      Self::Palette(fault) => write!(to, "{fault}"),
      Self::Surface(fault) => write!(to, "{fault}"),
    }
  }
}

pub fn open<App: Document>(
  arguments: &[String],
  program: InternalProgram,
  command: &Command,
) -> Result<ExitCode, Never> {
  let Ok(named) = program.name();
  let Ok(code) = run_main(
    command,
    arguments,
    |asked| read(command, asked),
    |line| launch::<App>(arguments, named, command, line),
  );
  let Ok(()) = LocalSessions::run(console_device_locations::session::forget());

  Ok(code)
}

fn launch<App: Document>(
  asked: &[String],
  named: &'static str,
  command: &Command,
  line: CommandLine<NoSubcommand>,
) -> Result<ExitCode, Never> {
  let Ok(alone) = picker::alone_as(named, asked);

  match alone {
    Alone::Yes => {}
    Alone::No => return Ok(ExitCode::SUCCESS),
  }

  let Ok(mut session) = Session::new(command.name);

  Ok(match run::<App>(named, line, &mut session) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("{named}: {fault}");
      ExitCode::FAILURE
    }
  })
}

fn run<App: Document>(
  named: &str,
  line: CommandLine<NoSubcommand>,
  session: &mut Session,
) -> Result<(), WindowError> {
  let Ok(location) = LocalPlaces::run(console_device_locations::home());
  let home = location.ok_or(WindowError::NoHome(App::TITLE))?;
  let mut surface = Surface::run(Surface::connect()).map_err(WindowError::Surface)?;
  let Ok(()) = surface.accept_context_presses();
  let window = Window {
    app_id: named.to_owned(),
    title: App::TITLE.to_owned(),
  };
  surface
    .perform(Surface::request_window(&window))
    .map_err(WindowError::Surface)?;

  let wearing = theme::LocalPalette::run(theme::current()).map_err(WindowError::Palette)?;
  let Ok(mut app) = App::start(Launch {
    home,
    wearing,
    line,
  });
  surface
    .perform(Surface::configured())
    .map_err(WindowError::Surface)?;

  let ended = app.drive(&mut surface, session);
  let Ok(()) = surface.perform(Surface::hide());
  let Ok(()) = app.finish();

  ended.map_err(WindowError::Surface)
}

impl Update {
  fn confirm_exit(self, document: &mut impl Document) -> Result<Self, Never> {
    match self {
      Self::None | Self::Redraw => Ok(self),
      Self::Exit => {
        let Ok(edits) = document.edits();
        edits.exit(document)
      }
    }
  }

  fn scene(self) -> Result<Option<Scene>, Never> {
    Ok(match self {
      Self::Exit => None,
      Self::Redraw => Some(Scene::Different),
      Self::None => Some(Scene::Same),
    })
  }
}

#[doc = "Drive a window until its event handler or the application closes it."]
#[doc = "The presentation callback receives the resolved action on every turn, including exit."]
#[doc = "The event callback receives physical input after each wakeup while the window is open."]
#[must_use = "the document runs when supplied a surface"]
pub fn drive<App: Document>(
  app: &mut App,
  session: &mut Session,
  timeout: Option<Duration>,
  present: impl FnMut(&mut App, &mut Surface, Update) -> Result<(), SurfaceError>,
  events: impl FnMut(&mut App, &mut Surface, Size<u32>, Update) -> Result<Update, Never>,
) -> impl Effect<(), SurfaceError, Surface> {
  move |surface: &mut Surface| {
    let Ok(recovery) = recovery::Driver::open();
    let mut context = (&mut *app, session, present, events);
    let result = drive_with(
      &mut context,
      |(state, _, show, _), drawing, update| show(state, drawing, update),
      |(owner, save, _, receive), drawing| {
        let state = &mut **owner;
        let Ok(delay) = recovery.turn(state, save);
        let Ok(clipboard) = state.clipboard();
        let Ok(descriptor) = clipboard.descriptor();
        let wake = recovery.wait(drawing, descriptor, timeout.into_iter().chain(delay).min())?;
        let update = match wake {
          Wake::Input(size) => {
            let Ok(input) = handle_input(state, drawing, size);
            let Ok(next) = receive(state, drawing, size, input);
            next
          }
          Wake::Close => Update::Exit,
          Wake::Ended => return Ok(None),
        };

        let Ok(confirmed) = update.confirm_exit(state);
        Ok(Some(confirmed))
      },
    )
    .run(surface);
    let Ok(()) = recovery.finish(app);
    result
  }
}

#[doc = "Drive a window whose owner waits on additional sources and handles close requests."]
#[doc = "Return None when the surface has gone away, or Exit for a final presentation."]
#[must_use = "the window runs when supplied a surface"]
pub fn drive_with<App>(
  app: &mut App,
  present: impl FnMut(&mut App, &mut Surface, Update) -> Result<(), SurfaceError>,
  events: impl FnMut(&mut App, &mut Surface) -> Result<Option<Update>, SurfaceError>,
) -> impl Effect<(), SurfaceError, Surface> {
  move |surface: &mut Surface| {
    let Ok(initial) = Frame::initialize(&None, None);
    let ended = iterate(
      (app, surface, present, events, Update::Redraw, initial.state),
      |(state, drawing, mut show, mut receive, update, frame)| {
        let Ok(scene) = update.scene();
        let scene_to_draw = match scene {
          None => return Ok(Step::Halt(show(state, drawing, Update::Exit))),
          Some(change) => change,
        };
        let Ok(room) = logical_size(drawing);
        let Ok(target) = Target::at(drawing, room);
        let context = (&mut *state, &mut *drawing, &mut show);
        let Ok(drawn) = present_frame(
          frame,
          target,
          scene_to_draw,
          context,
          |(content, canvas, paint), action| paint(content, canvas, action),
        );

        Ok(match receive(state, drawing) {
          Ok(Some(next)) => Step::Again((state, drawing, show, receive, next, drawn)),
          Ok(None) => Step::Halt(Ok(())),
          Err(fault) => Step::Halt(Err(fault)),
        })
      },
    );

    finish_driving(ended)
  }
}

fn finish_driving(ended: Result<Result<(), SurfaceError>, Endless>) -> Result<(), SurfaceError> {
  match ended {
    Ok(result) => result,
    Err(Endless) => Ok(()),
  }
}

fn present_frame<Context>(
  frame: Frame,
  target: Target,
  scene: Scene,
  context: Context,
  show: impl FnOnce(Context, Update) -> Result<(), SurfaceError>,
) -> Result<Frame, Never> {
  let Ok(turn) = Frame::handle(frame, Request::Display(target, scene));
  let shown = match turn.effect.is_none().then_some(Update::None) {
    Some(unchanged) => show(context, unchanged).map(|()| turn.state),
    None => Frame::submit(turn, context, |content, _| show(content, Update::Redraw)),
  };

  Ok(match shown {
    Ok(submitted) => submitted,
    Err(fault) => {
      console_core_logging::warn!("the document frame could not be drawn: {fault}");
      Frame::Waiting
    }
  })
}

pub enum Wake {
  Input(Size<u32>),
  Close,
  Ended,
}

pub fn wait_for_input(
  surface: &mut Surface,
  descriptors: &[BorrowedFd<'_>],
  timeout: Option<Duration>,
) -> Result<Wake, SurfaceError> {
  surface.perform(Surface::wait(descriptors, timeout))?;

  let Ok(request) = surface.take_window_close_request();

  match request {
    WindowCloseRequest::Pending => return Ok(Wake::Close),
    WindowCloseRequest::Absent => {}
  }

  match surface.closed() {
    Ok(Closed::Yes) => Ok(Wake::Ended),
    Ok(Closed::No) => {
      let Ok(size) = logical_size(surface);
      Ok(Wake::Input(size))
    }
  }
}

pub fn logical_size(surface: &Surface) -> Result<Size<u32>, Never> {
  let Ok(logical) = surface.logical();

  Ok(match logical {
    Some(size) => size,
    None => Size {
      width: 1280,
      height: 800,
    },
  })
}

pub fn session_path(path: &Path) -> Result<Option<String>, Never> {
  match std::path::absolute(path) {
    Ok(at) => Ok(at.to_str().map(str::to_owned)),
    Err(fault) => {
      console_core_logging::warn!("saving the session path {}: {fault}", path.display());
      Ok(None)
    }
  }
}

pub fn point_of(at: (f64, f64)) -> Result<Point<i32>, Never> {
  let Ok(across) = toward_zero_i32(at.0);
  let Ok(down) = toward_zero_i32(at.1);

  Ok(Point { x: across, y: down })
}

pub fn background(room: Size<u32>, fill: Oklch) -> Result<Shape, Never> {
  Ok(Shape::Panel(Panel {
    at: Point { x: 0, y: 0 },
    size: room,
    round: Round(0),
    fill,
    edge: Edge::None,
  }))
}

pub fn redraw(
  surface: &mut Surface,
  room: Size<u32>,
  shapes: &[Shape],
  who: &str,
) -> Result<(), SurfaceError> {
  let Ok(painting) = console_draw_painting::painter(room, shapes, who);

  surface.perform(Surface::redraw(painting))
}

pub fn handle_input(
  responder: &mut impl Responder,
  surface: &mut Surface,
  room: Size<u32>,
) -> Result<Update, Never> {
  let Ok(keys) = surface.physical_key_presses();
  let Ok(pointer) = surface.pointer_events();
  let mut outcome = Update::None;

  for press in keys {
    let Ok(update) = responder.physical_key_pressed(press, room);
    let Ok(merged) = merge(outcome, update);

    outcome = merged;
  }

  for event in pointer {
    let Ok(update) = responder.pointer_event(event, room);
    let Ok(merged) = merge(outcome, update);

    outcome = merged;
  }

  Ok(outcome)
}

pub fn navigation(
  state: &mut Navigation,
  key: PhysicalKeyPress,
) -> Result<Option<NavigationEffect>, Never> {
  let Ok(turn) = NavigationKeys::handle(
    *state,
    NavigationInput::Press {
      key,
      driving: Driving::Panel,
    },
  );
  *state = turn.state;

  Ok(turn.effect)
}

pub fn merge(was: Update, now: Update) -> Result<Update, Never> {
  Ok(match (was, now) {
    (Update::Exit, _) | (_, Update::Exit) => Update::Exit,
    (Update::Redraw, _) | (_, Update::Redraw) => Update::Redraw,
    (Update::None, Update::None) => Update::None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_failed_redraw_retries_even_without_another_change() {
    let target = Target::EXAMPLE;
    let Ok(failed) = present_frame(
      Frame::Submitted(target),
      target,
      Scene::Different,
      (),
      |(), action| {
        assert_eq!(action, Update::Redraw);
        Err(SurfaceError::Hung)
      },
    );
    let Ok(retried) = present_frame(failed, target, Scene::Same, (), |(), action| {
      assert_eq!(action, Update::Redraw);
      Ok(())
    });
    let Ok(quiet) = Frame::handle(retried, Request::Display(target, Scene::Same));
    assert!(quiet.effect.is_none());
  }
}
