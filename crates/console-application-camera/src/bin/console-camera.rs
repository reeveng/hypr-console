#![forbid(unsafe_code)]

use console_core_iteration::reject::*;
use console_core_time::Duration;
use std::convert::Infallible;
use std::error::Error;
use std::process::ExitCode;
use std::time::Instant;

use console_core_color::palette::Wearing;
use console_core_geometry::Size;
use console_core_internal_programs::InternalProgram;
use console_core_iteration::{Step, iterate};
use console_core_number_conversion::{fitted, index};
use console_core_time::{MonotonicClock, monotonic_time};
use console_panel_user_interface::keys::{self, Driving, Meaning};
use console_panel_user_interface::strip::{self, Stop};
use console_panel_user_interface::ui::shapes::Pixels;
use console_panel_user_interface::ui::surface::{
  Closed, Hover, Keysym, PointerCursor, PointerEvent, RepaintHover, Scale, Surface, SurfaceError,
  Window,
};
use console_panel_user_interface::ui::theme;

#[path = "console-camera/view.rs"]
mod view;

use console_operating_system::Effect;
use console_operating_system::camera::{self, LocalCamera, Source, Stream};
use console_operating_system::screen_capture::{Local, PictureKind, save_picture};
use console_operating_system::unix_stream::SystemMonotonicClock;
use view::{Action, Layout};

struct Camera {
  sources: Vec<Source>,
  selected: u32,
  stream: Option<Stream>,
  frame: Option<Pixels>,
  message: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refresh {
  Modified,
  Unchanged,
}

impl Camera {
  fn selected_source(&self) -> Result<Option<&Source>, Infallible> {
    let Ok(position) = index(self.selected);
    Ok(self.sources.get(position))
  }

  fn stop(&mut self) -> Result<(), Infallible> {
    match self.stream.take() {
      Some(stream) => {
        let Ok(()) = stream.close().run(&mut LocalCamera);
      }
      None => {}
    }

    self.frame = None;

    Ok(())
  }

  fn discover(&mut self) -> Result<(), Infallible> {
    let Ok(()) = self.stop();
    let Ok(selected) = self.selected_source();
    let previous = selected.map(|source| {
      let Ok(path) = source.path();

      path.to_path_buf()
    });
    self.sources = match camera::discover().run(&mut LocalCamera) {
      Ok(sources) => sources,
      Err(fault) => {
        self.sources.clear();
        self.selected = 0;
        return self.failed(
          "Couldn’t access a camera. Check its connection and permissions.",
          &fault,
        );
      }
    };
    self.selected = match self.sources.iter().position(|source| {
      let Ok(path) = source.path();

      Some(path) == previous.as_deref()
    }) {
      Some(found) => match u32::try_from(found) {
        Ok(index) => index,
        Err(_too_many_devices) => 0,
      },
      None => 0,
    };
    self.start()
  }

  fn start(&mut self) -> Result<(), Infallible> {
    let Ok(()) = self.stop();
    self.message.clear();

    let Ok(selected) = self.selected_source();
    let source = match selected {
      Some(source) => source,
      None => {
        self.message = "No camera found. Connect a USB camera, then press Retry.".to_owned();
        return Ok(());
      }
    };

    match Stream::open(source).run(&mut LocalCamera) {
      Ok(stream) => {
        self.stream = Some(stream);
        Ok(())
      }
      Err(fault) => self.failed("Couldn’t start the camera.", &fault),
    }
  }

  fn poll(&mut self, now: Instant) -> Result<Refresh, Infallible> {
    let stream = match &mut self.stream {
      Some(matched_stream) => matched_stream,
      None => return Ok(Refresh::Unchanged),
    };

    match Stream::frame(now).run(stream) {
      Ok(Some(frame)) => {
        match PreviewFrame::from(self.frame.is_none()) {
          PreviewFrame::Waiting => {
            self.message.clear();
          }
          PreviewFrame::Ready => {}
        }

        self.frame = Some(frame);
        Ok(Refresh::Modified)
      }
      Ok(None) => Ok(Refresh::Unchanged),
      Err(fault) => {
        let Ok(()) = self.failed(
          "Camera stopped. Check the connection or close other camera apps.",
          &fault,
        );
        Ok(Refresh::Modified)
      }
    }
  }

  fn failed(&mut self, message: &str, fault: &std::io::Error) -> Result<(), Infallible> {
    console_core_logging::warn!("camera: {fault}");
    let Ok(()) = self.stop();
    self.message = message.to_owned();
    Ok(())
  }

  fn act(&mut self, action: Action) -> Result<(), Infallible> {
    match action {
      Action::Source(index) => self.select_source(index),
      Action::Previous => self.switch_source(-1),
      Action::Next => self.switch_source(1),
      Action::Retry => self.discover(),
      Action::Take => self.take_photo(),
      Action::Close => Ok(()),
    }
  }

  fn switch_source(&mut self, step: i32) -> Result<(), Infallible> {
    let Ok(many) = console_core_number_conversion::fitted::<_, u32>(self.sources.len());
    let Ok(next) = strip::along(many, Stop::Tab(self.selected), step);

    match next {
      Stop::Tab(source) => self.select_source(source),
      Stop::Outside => Ok(()),
    }
  }

  fn select_source(&mut self, source: u32) -> Result<(), Infallible> {
    let Ok(index) = index(source);

    let selected_source_selection = match SourceSelection::from(self.selected != source) {
      SourceSelection::Switch => SourceSelection::from(self.sources.get(index).is_some()),
      SourceSelection::Retain => SourceSelection::Retain,
    };

    match selected_source_selection {
      SourceSelection::Switch => {
        self.selected = source;
        self.start()
      }
      SourceSelection::Retain => Ok(()),
    }
  }

  fn take_photo(&mut self) -> Result<(), Infallible> {
    let frame = match &self.frame {
      Some(frame) => frame,
      None => return Ok(()),
    };
    let Ok(size) = frame.size();
    let saved = console_application_camera::save_photo(size, &frame.bytes, |png| {
      save_picture(PictureKind::Photo, png).run(&mut Local)
    });
    self.message = match saved {
      Ok(path) => match path.file_name().and_then(|name| name.to_str()) {
        Some(name) => format!("Saved {name} to Pictures"),
        None => "Saved to Pictures".to_owned(),
      },
      Err(fault) => {
        console_core_logging::warn!("saving photo: {fault}");
        "Couldn’t save the photo".to_owned()
      }
    };
    Ok(())
  }
}

fn main() -> ExitCode {
  match open() {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::error!("console-application-camera: {fault}");
      ExitCode::FAILURE
    }
  }
}

fn open() -> Result<(), Box<dyn Error>> {
  let mut surface = Surface::run(Surface::connect())?;
  let Ok(name) = InternalProgram::Camera.name();
  let wearing = open_wearing(&mut surface, name)?;
  let mut camera = Camera {
    sources: Vec::new(),
    selected: 0,
    stream: None,
    frame: None,
    message: "Opening camera…".to_owned(),
  };
  let Ok(points) = surface.logical();

  match points {
    Some(size) => {
      let Ok(layout) = Layout::new(size, &camera, &wearing);
      view::paint(&mut surface, &layout, &camera, (&wearing, None))?;
    }
    None => {}
  }

  let Ok(()) = camera.discover();
  let outcome = run(&mut surface, &wearing, &mut camera, &SystemMonotonicClock);
  let Ok(()) = surface.perform(Surface::hide());
  let Ok(()) = camera.stop();

  outcome
}

fn open_wearing(surface: &mut Surface, name: &str) -> Result<Wearing, Box<dyn Error>> {
  surface.perform(Surface::request_window_sized(
    &Window {
      app_id: name.to_owned(),
      title: "Camera".to_owned(),
    },
    Size {
      width: 780,
      height: 560,
    },
  ))?;

  let wearing = theme::LocalPalette::run(theme::current())?;
  surface.perform(Surface::configured())?;
  Ok(wearing)
}

fn run(
  surface: &mut Surface,
  wearing: &Wearing,
  camera: &mut Camera,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> Result<(), Box<dyn Error>> {
  let drawing = WindowState {
    pressed: None,
    hover: Hover::default(),
    shown: Drawing::Pending,
    layout: None,
  };
  let result = iterate(
    (surface, camera, drawing),
    |(target, camera_2, mut window)| {
      Ok(match window.turn(target, camera_2, wearing, clock) {
        Ok(WindowChange::Continue) => Step::Again((target, camera_2, window)),
        Ok(WindowChange::Close) => Step::Halt(Ok(())),
        Err(fault) => Step::Halt(Err(fault)),
      })
    },
  )?;
  result.map_err(Box::from)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drawing {
  Pending,
  Ready { points: Size<u32>, scale: Scale },
}

enum WindowChange {
  Continue,
  Close,
}

struct WindowState {
  pressed: Option<Action>,
  hover: Hover<(console_panel_user_interface::canvas::Area, Action)>,
  shown: Drawing,
  layout: Option<Layout>,
}

impl WindowState {
  fn turn(
    &mut self,
    surface: &mut Surface,
    camera: &mut Camera,
    wearing: &Wearing,
    mut clock: &impl MonotonicClock<Instant = Instant>,
  ) -> Result<WindowChange, SurfaceError> {
    let Ok(closed) = surface.closed();

    match closed {
      Closed::Yes => return Ok(WindowChange::Close),
      Closed::No => {}
    }

    let Ok(points) = surface.logical();
    let Ok(scale) = surface.scale();

    match points {
      Some(size) => {
        match CameraLayout::from(self.layout.as_ref().map(|layout| layout.points) != Some(size)) {
          CameraLayout::Rebuild => {
            let Ok(layout) = Layout::new(size, camera, wearing);
            self.layout = Some(layout);
          }
          CameraLayout::Current => {}
        }
      }
      None => self.layout = None,
    }

    self.turn_layout(surface, camera, wearing, scale)?;

    let wait = camera.stream.as_ref().map(|_| Duration::from_millis(33));
    surface.perform(Surface::wait(&[], wait))?;
    let Ok(events) = surface.pointer_events();
    let Ok(keys) = surface.physical_key_presses();

    for event in events {
      let Ok(change) = self.pointer(camera, event);

      match change {
        WindowChange::Continue => {}
        WindowChange::Close => return Ok(WindowChange::Close),
      }
    }

    'keypress: for press in keys {
      let key = press.translated.key;
      let Ok(motion) = keys::tab_shortcut(press);
      let Ok(meaning) = keys::meaning(key, Driving::Panel);
      let action = match (motion, meaning, key) {
        (Some(tab_motion), _, _) => {
          let Ok(many) = fitted(camera.sources.len());
          let Ok(next) = strip::switched(many, Stop::Tab(camera.selected), tab_motion);

          match next {
            Some(source) => Action::Source(source),
            None => continue 'keypress,
          }
        }
        (None, Meaning::Close, _) | (None, _, Keysym::q) => return Ok(WindowChange::Close),
        (None, Meaning::Tab(-1) | Meaning::Nudge(-1), _) => Action::Previous,
        (None, Meaning::Tab(1) | Meaning::Nudge(1), _) => Action::Next,
        (None, _, Keysym::r) => Action::Retry,
        (None, Meaning::Choose, _) => match view::capture_action(camera) {
          Ok(Some(action)) => action,
          Ok(None) => continue 'keypress,
        },
        _ => continue 'keypress,
      };
      let Ok(()) = self.act(camera, action);
    }

    let Ok(now) = monotonic_time().run(&mut clock);
    let Ok(refresh) = camera.poll(now);

    self.turn_with_refresh(refresh)
  }

  fn turn_layout(
    &mut self,
    surface: &mut Surface,
    camera: &mut Camera,
    wearing: &Wearing,
    scale: Scale,
  ) -> Result<(), SurfaceError> {
    match &self.layout {
      Some(visible) => {
        let Ok(pointer) = surface.pointer_position();
        let target = pointer.and_then(|point| {
          let Ok(hit) = visible.hit(point, camera);

          hit
        });
        let Ok(feedback) = self.hover.observe(target);
        let cursor = target.map_or(PointerCursor::Default, |_| PointerCursor::Hand);
        let Ok(()) = surface.set_pointer_cursor(cursor);
        let current = Drawing::Ready {
          points: visible.points,
          scale,
        };

        match ((self.shown != current).then_some(()), feedback) {
          (Some(()), _) | (None, Some(RepaintHover)) => {
            view::paint(
              surface,
              visible,
              camera,
              (wearing, target.map(|(area, _)| area)),
            )?;
            self.shown = current;
          }
          (None, None) => {}
        }
      }
      None => {}
    }

    Ok(())
  }

  fn turn_with_refresh(&mut self, refresh: Refresh) -> Result<WindowChange, SurfaceError> {
    match refresh {
      Refresh::Modified => self.shown = Drawing::Pending,
      Refresh::Unchanged => {}
    }

    Ok(WindowChange::Continue)
  }

  fn act(&mut self, camera: &mut Camera, action: Action) -> Result<(), Infallible> {
    let Ok(()) = camera.act(action);
    self.shown = Drawing::Pending;

    match action {
      Action::Retry | Action::Previous | Action::Next | Action::Source(_) => self.layout = None,
      Action::Take | Action::Close => {}
    }

    Ok(())
  }

  fn pointer(
    &mut self,
    camera: &mut Camera,
    event: PointerEvent,
  ) -> Result<WindowChange, Infallible> {
    let at = |point| {
      self.layout.as_ref().and_then(|window_layout| {
        let Ok(action) = window_layout.action(point, camera);
        action
      })
    };

    match event {
      PointerEvent::Down { at: point } => self.pressed = at(point),
      PointerEvent::Moved { at: point } => {
        self.pressed = self.pressed.reject(|action| at(point) != Some(*action));
      }
      PointerEvent::Up => match self.pressed.take() {
        Some(Action::Close) => return Ok(WindowChange::Close),
        Some(action) => {
          let Ok(()) = self.act(camera, action);
        }
        None => {}
      },
      PointerEvent::Cancelled | PointerEvent::Left | PointerEvent::Pinched { .. } => {
        self.pressed = None;
      }
      PointerEvent::Scrolled { .. } => {}
    }

    Ok(WindowChange::Continue)
  }
}

enum PreviewFrame {
  Waiting,
  Ready,
}

impl From<bool> for PreviewFrame {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Waiting,
      false => Self::Ready,
    }
  }
}

enum SourceSelection {
  Switch,
  Retain,
}

impl From<bool> for SourceSelection {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Switch,
      false => Self::Retain,
    }
  }
}

enum CameraLayout {
  Rebuild,
  Current,
}

impl From<bool> for CameraLayout {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Rebuild,
      false => Self::Current,
    }
  }
}
