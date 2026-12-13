//! A program with a window of its own rather than a card.
//!
//! Books and notes draw on `console-draw-surface` themselves, and each wrote
//! their own document drawing and input handling. The window driver shares
//! frame invalidation, waiting, and session reporting.

use console_core_places::session::LocalSessions;
use console_core_time::Duration;
use std::fmt::Display;
use std::os::fd::BorrowedFd;
use std::process::ExitCode;

use console_core_arguments::Command;
use console_core_atomic_writes::Unwritten;
use console_core_geometry::Size;
use console_core_internal_programs::InternalProgram;
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use console_draw_surface::{
  Closed, KeyPress, Keysym, PhysicalKeyPress, PointerEvent, Surface, SurfaceError,
};

use crate::card::refusal;
use crate::frame_target::{Frame, Request, Scene, Target};
use crate::keys::{Driving, Navigation, NavigationEffect, NavigationInput, NavigationKeys};
use crate::picker::{self, Alone};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update {
  None,
  Redraw,
  Exit,
}

pub trait Responder {
  fn key_pressed(&mut self, key: Keysym, room: Size<u32>) -> Result<Update, Never>;

  fn key_pressed_with_modifiers(
    &mut self,
    press: KeyPress,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    self.key_pressed(press.key, room)
  }

  fn physical_key_pressed(
    &mut self,
    press: PhysicalKeyPress,
    room: Size<u32>,
  ) -> Result<Update, Never> {
    self.key_pressed_with_modifiers(press.translated, room)
  }

  fn pointer_event(&mut self, event: PointerEvent, room: Size<u32>) -> Result<Update, Never>;
}

pub fn open<E: Display>(
  asked: &[String],
  program: InternalProgram,
  command: &Command,
  run: fn(&[String]) -> Result<(), E>,
) -> Result<ExitCode, Never> {
  let Ok(refusing) = refusal(command, asked);

  match refusing {
    Some(code) => return Ok(code),
    None => {}
  }

  let Ok(named) = program.name();
  let Ok(alone) = picker::alone_as(named, asked);

  match alone {
    Alone::Yes => {}
    Alone::No => return Ok(ExitCode::SUCCESS),
  }

  Ok(match run(asked) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("{named}: {fault}");

      ExitCode::FAILURE
    }
  })
}

#[doc = "Drive a window until its event handler or the application closes it."]
#[doc = "The presentation callback receives the resolved action on every turn, including exit."]
#[doc = "The event callback returns None when the window closes."]
pub fn drive<App>(
  app: &mut App,
  surface: &mut Surface,
  present: impl FnMut(&mut App, &mut Surface, Update) -> Result<(), Never>,
  events: impl FnMut(&mut App, &mut Surface) -> Result<Option<Update>, SurfaceError>,
) -> Result<(), SurfaceError> {
  let Ok(initial) = Frame::initialize(&None, None);
  let ended = iterate(
    (app, surface, present, events, Update::Redraw, initial.state),
    |(state, drawing, mut show, mut receive, update, frame)| {
      let scene = match update {
        Update::Exit => {
          let Ok(()) = show(state, drawing, Update::Exit);
          return Ok(Step::Halt(Ok(())));
        }
        Update::Redraw => Scene::Different,
        Update::None => Scene::Same,
      };
      let Ok(room) = logical_size(drawing);
      let Ok(target) = Target::at(drawing, room);
      let Ok(turn) = Frame::handle(frame, Request::Display(target, scene));
      let drawn = match turn.effect.is_none().then_some(Update::None) {
        None => {
          let context = (&mut *state, &mut *drawing, &mut show);
          let Ok(submitted) = Frame::submit(turn, context, |(content, canvas, paint), _| {
            paint(content, canvas, Update::Redraw)
          });
          submitted
        }
        Some(unchanged) => {
          let Ok(()) = show(state, drawing, unchanged);
          turn.state
        }
      };

      Ok(match receive(state, drawing) {
        Ok(Some(next)) => Step::Again((state, drawing, show, receive, next, drawn)),
        Ok(None) => Step::Halt(Ok(())),
        Err(fault) => Step::Halt(Err(fault)),
      })
    },
  );

  match ended {
    Ok(result) => result,
    Err(Endless) => Ok(()),
  }
}

pub fn wait(
  surface: &mut Surface,
  descriptors: &[BorrowedFd<'_>],
  timeout: Option<Duration>,
) -> Result<Option<Size<u32>>, SurfaceError> {
  surface.perform(Surface::wait(descriptors, timeout))?;

  match surface.closed() {
    Ok(Closed::Yes) => Ok(None),
    Ok(Closed::No) => {
      let Ok(size) = logical_size(surface);
      Ok(Some(size))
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

pub fn report_session(
  application: &str,
  reported: &mut Option<Vec<String>>,
  arguments: Vec<String>,
) -> Result<(), Unwritten> {
  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(reported.as_ref()),
    &::core::convert::identity(Some(&arguments)),
  ) {
    ::core::cmp::Ordering::Equal => return Ok(()),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {}
  }

  let words: Vec<_> = arguments.iter().map(String::as_str).collect();
  LocalSessions::run(console_core_places::session::publish(application, &words))?;
  *reported = Some(arguments);

  Ok(())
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
