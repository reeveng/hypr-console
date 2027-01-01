#![forbid(unsafe_code)]

use console_core_state_machine::SingleEffectMachine;
use console_core_time::Duration;
use std::convert::Infallible;
use std::error::Error;
use std::process::ExitCode;

use console_core_color::palette::Wearing;
use console_core_geometry::Size;
use console_device_internal_programs::InternalProgram;
use console_core_iteration::{Step, iterate};
use console_core_number_conversion::{fitted, index};
use console_core_time::{MonotonicClock, monotonic_time};
use console_panel_user_interface::strip::{self, Stop};
use console_panel_user_interface::ui::shapes::Pixels;
use console_panel_user_interface::ui::surface::{
  Closed, Hover, PhysicalKeyPress, PointerCursor, PointerEvent, RepaintHover, Scale, Surface,
  SurfaceError, Window,
};
use console_panel_user_interface::ui::theme;
use console_panel_user_interface::ui::{self, preview::Controls};

#[cfg(test)]
#[path = "console-camera/press.rs"]
mod press;
#[path = "console-camera/preview.rs"]
mod preview;
#[path = "console-camera/view.rs"]
mod view;

use console_operating_system::Effect;
use console_operating_system::camera::{self, LocalCamera, Source, Stream};
use console_operating_system::screen_capture::{Local, PictureKind, save_picture};
use console_operating_system::unix_stream::SystemMonotonicClock;
use console_panel_user_interface::ui::press::Press;
use preview::{Preview, Problem, Release, Request, Reset};
use view::{Action, Layout};

type Instant = <SystemMonotonicClock as MonotonicClock>::Instant;

#[derive(Default)]
struct Camera {
  sources: Vec<Source>,
  selected: u32,
  preview: Preview<Stream, Pixels>,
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

  fn send(&mut self, request: Request<Stream, Pixels>) -> Result<(), Infallible> {
    let Ok(release) = Preview::apply_to(&mut self.preview, request);

    match release {
      Some(Release(stream)) => {
        let Ok(()) = stream.close().run(&mut LocalCamera);
      }
      None => {}
    }

    Ok(())
  }

  fn discover(&mut self) -> Result<(), Infallible> {
    let Ok(()) = self.send(Request::Reset(Reset::Restart));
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
        return self.failed(Problem::Discovery, &fault);
      }
    };
    let Ok(()) = self.restore_selection(previous.as_deref());
    self.open_selected()
  }

  fn restore_selection(&mut self, previous: Option<&std::path::Path>) -> Result<(), Infallible> {
    self.selected = match self.sources.iter().position(|source| {
      let Ok(path) = source.path();

      Some(path) == previous
    }) {
      Some(found) => match u32::try_from(found) {
        Ok(index) => index,
        Err(_too_many_devices) => 0,
      },
      None => 0,
    };
    Ok(())
  }

  fn open_selected(&mut self) -> Result<(), Infallible> {
    let Ok(selected) = self.selected_source();
    let source = match selected {
      Some(source) => source,
      None => return self.send(Request::Reset(Reset::Failed(Problem::Missing))),
    };

    match Stream::open(source).run(&mut LocalCamera) {
      Ok(stream) => self.send(Request::Opened(stream)),
      Err(fault) => self.failed(Problem::Start, &fault),
    }
  }

  fn poll(&mut self, now: Instant) -> Result<Refresh, Infallible> {
    let Ok(active) = self.preview.stream();
    let stream = match active {
      Some(stream) => stream,
      None => return Ok(Refresh::Unchanged),
    };

    let Ok(()) = match Stream::frame(now).run(stream) {
      Ok(Some(frame)) => self.send(Request::Frame(frame)),
      Ok(None) => return Ok(Refresh::Unchanged),
      Err(fault) => self.failed(Problem::Interrupted, &fault),
    };

    Ok(Refresh::Modified)
  }

  fn failed(&mut self, problem: Problem, fault: &std::io::Error) -> Result<(), Infallible> {
    console_core_logging::warn!("camera: {fault}");
    self.send(Request::Reset(Reset::Failed(problem)))
  }

  fn act(&mut self, action: Action) -> Result<(), Infallible> {
    match action {
      Action::Source(index) => self.select_source(index),
      Action::Step(by) => self.switch_source(by),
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
        let Ok(()) = self.send(Request::Reset(Reset::Restart));
        self.open_selected()
      }
      SourceSelection::Retain => Ok(()),
    }
  }

  fn take_photo(&mut self) -> Result<(), Infallible> {
    let Ok(current) = self.preview.frame();
    let frame = match current {
      Some(frame) => frame,
      None => return Ok(()),
    };
    let Ok(size) = frame.size();
    let saved = console_application_camera::save_photo(size, &frame.bytes, |png| {
      save_picture(PictureKind::Photo, png).run(&mut Local)
    });
    let message = match saved {
      Ok(path) => {
        let Ok(notice) = saved_notice(&path);
        notice
      }
      Err(fault) => {
        console_core_logging::warn!("saving photo: {fault}");
        "Couldn’t save the photo".to_owned()
      }
    };
    self.send(Request::Photo(message))
  }
}

fn saved_notice(path: &std::path::Path) -> Result<String, Infallible> {
  Ok(match path.file_name().and_then(|name| name.to_str()) {
    Some(name) => format!("Saved {name} to Pictures"),
    None => "Saved to Pictures".to_owned(),
  })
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
  let mut camera = Camera::default();
  let Ok(points) = surface.logical();

  match points {
    Some(size) => {
      let Ok(layout) = Layout::new(size, &camera, &wearing);
      view::paint(&mut surface, &layout, &camera, (&wearing, None))?;
    }
    None => {}
  }

  let Ok(()) = camera.discover();
  let Ok(controls) = Controls::for_application(name);
  let outcome = run(
    &mut surface,
    &wearing,
    &mut camera,
    controls,
    &SystemMonotonicClock,
  );
  let Ok(()) = surface.perform(Surface::hide());
  let Ok(()) = camera.send(Request::Reset(Reset::Close));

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
  controls: Controls,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> Result<(), Box<dyn Error>> {
  let drawing = WindowState {
    controls,
    pressed: Press::default(),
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
  controls: Controls,
  pressed: Press<Action>,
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
    clock: &impl MonotonicClock<Instant = Instant>,
  ) -> Result<WindowChange, SurfaceError> {
    let Ok(closed) = surface.closed();

    match closed {
      Closed::Yes => return Ok(WindowChange::Close),
      Closed::No => {}
    }

    self.prepare(surface, camera, wearing)?;
    let change = self.wait_for_input(surface, camera)?;
    let Ok(after) = self.after_input(change, camera, clock);
    Ok(after)
  }

  fn prepare(
    &mut self,
    surface: &mut Surface,
    camera: &mut Camera,
    wearing: &Wearing,
  ) -> Result<(), SurfaceError> {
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

    self.turn_layout(surface, camera, wearing, scale)
  }

  fn wait_for_input(
    &mut self,
    surface: &mut Surface,
    camera: &mut Camera,
  ) -> Result<WindowChange, SurfaceError> {
    let Ok(active) = camera.preview.stream();
    let wait = active.map(|_| Duration::from_millis(33));
    surface.perform(Surface::wait(&[], wait))?;
    let Ok(events) = surface.pointer_events();
    let Ok(keys) = surface.physical_key_presses();

    for event in events {
      let Ok(action) = self.pointer(camera, event);
      let Ok(change) = self.perform(camera, action);

      match change {
        WindowChange::Continue => {}
        WindowChange::Close => return Ok(WindowChange::Close),
      }
    }

    let Ok(change) = self.keys(camera, keys);
    Ok(change)
  }

  fn keys(
    &mut self,
    camera: &mut Camera,
    keys: Vec<PhysicalKeyPress>,
  ) -> Result<WindowChange, Infallible> {
    for press in keys {
      let Ok(command) = self.controls.action(press);
      let Ok(action) = key_action(camera, command);
      let Ok(change) = self.perform(camera, action);

      match change {
        WindowChange::Continue => {}
        WindowChange::Close => return Ok(WindowChange::Close),
      }
    }

    Ok(WindowChange::Continue)
  }

  fn perform(
    &mut self,
    camera: &mut Camera,
    action: Option<Action>,
  ) -> Result<WindowChange, Infallible> {
    match action {
      Some(Action::Close) => Ok(WindowChange::Close),
      Some(other) => {
        let Ok(()) = self.act(camera, other);
        Ok(WindowChange::Continue)
      }
      None => Ok(WindowChange::Continue),
    }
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

  fn after_input(
    &mut self,
    change: WindowChange,
    camera: &mut Camera,
    mut clock: &impl MonotonicClock<Instant = Instant>,
  ) -> Result<WindowChange, Infallible> {
    match change {
      WindowChange::Close => return Ok(WindowChange::Close),
      WindowChange::Continue => {}
    }

    let Ok(now) = monotonic_time().run(&mut clock);
    let Ok(refresh) = camera.poll(now);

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
      Action::Retry | Action::Step(_) | Action::Source(_) => self.layout = None,
      Action::Take | Action::Close => {}
    }

    Ok(())
  }

  fn pointer(
    &mut self,
    camera: &Camera,
    event: PointerEvent,
  ) -> Result<Option<Action>, console_core_state_machine::Never> {
    self.pressed.event(event, |at| {
      self.layout.as_ref().and_then(|layout| {
        let Ok(action) = layout.action(at, camera);
        action
      })
    })
  }
}

fn key_action(
  camera: &Camera,
  command: Option<ui::preview::Action>,
) -> Result<Option<Action>, Infallible> {
  match command {
    Some(action) => preview_action(camera, action),
    None => Ok(None),
  }
}

fn preview_action(
  camera: &Camera,
  command: ui::preview::Action,
) -> Result<Option<Action>, Infallible> {
  match command {
    ui::preview::Action::Switch(motion) => {
      let Ok(many) = fitted(camera.sources.len());
      let Ok(next) = strip::switched(many, Stop::Tab(camera.selected), motion);
      Ok(next.map(Action::Source))
    }
    ui::preview::Action::Close => Ok(Some(Action::Close)),
    ui::preview::Action::Step(by) => Ok(Some(Action::Step(by))),
    ui::preview::Action::Retry => Ok(Some(Action::Retry)),
    ui::preview::Action::Activate => view::capture_action(camera),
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
