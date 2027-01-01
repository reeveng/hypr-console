use console_core_arithmetic::WithinLimitsAdd;
use std::os::fd::AsFd;
use std::os::unix::net::UnixDatagram;
use std::process::{ExitCode, Stdio};
use std::sync::mpsc::{SyncSender, TrySendError};

#[path = "console-control-center/capture.rs"]
mod capture;
#[path = "console-control-center/host.rs"]
mod host;
#[path = "console-control-center/input.rs"]
mod input;
use input::Input;

use console_application_control_center::selection::{
  self, CANCEL, CORNER_CONTROLS, Corners, Drag, Prompt, Purpose,
};
use console_application_control_center::{
  CAPTURE_TEXT, CLOSE, EDGE, Labels, SCREENSHOT, SCREENSHOT_AREA, Sheet, TASK_MANAGER, Tapped,
  hit_test, render, sheet,
};
use console_core_color::palette::Wearing;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Rectangle, Size};
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::{InternalProgram, SELECT_SCREENSHOT_AREA};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_pointer::EdgeSwipe;
use console_panel_user_interface::ui::shapes::{Covers, Edge, Shape, Weight, hover_indicator};
use console_core_state_machine::SingleEffectMachine;
use console_panel_user_interface::ui::painting::Run;
use console_panel_user_interface::ui::surface::{
  Anchor, CachedFrame, Closed, Hover, Keyboard, Margin, PointerCursor, PointerEvent,
  RepaintHover, Room, Surface, SurfaceError, Under, Wanted,
};
use console_device_visibility::{CONTROL_CENTER, CONTROL_CENTER_PANEL, focus};
use console_operating_system::Effect;
use console_device_palette::worn;
use console_panel_user_interface::layer_input::{Action, Controls};

enum Showing {
  Edge {
    swipe: EdgeSwipe,
  },
  Sheet {
    sheet: Box<Sheet>,
    swipe: EdgeSwipe,
    focused: Tapped,
    hover: Hover<Tapped>,
  },
  Selecting {
    purpose: Purpose,
    prompt: Box<Prompt>,
    selection: Selection,
    hover: Hover<()>,
  },
}

#[derive(Clone, Copy)]
enum Selection {
  Ready,
  Dragging(Drag),
  Corners(Corners),
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum SelectionStart {
  AwaitDrag,
  PickCorners,
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum Next {
  Open,
  Dismiss(After),
  Select(Purpose, SelectionStart),
  Capture(Purpose, Rectangle<i32>),
  Repaint,
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum After {
  Nothing,
  TakeScreenshot,
  Launch(InternalProgram),
}

enum Intent {
  Serve,
  SelectArea,
}

fn main() -> ExitCode {
  const SCREENSHOT_AREA_ARGUMENT: &str = SELECT_SCREENSHOT_AREA.spelling;

  let mut args = std::env::args().skip(1);
  let intent = match (args.next().as_deref(), args.next()) {
    (Some(SCREENSHOT_AREA_ARGUMENT), None) => Intent::SelectArea,
    _ => Intent::Serve,
  };
  let Ok(exit) = launch::<host::LocalHost>(intent)
    .provide_default()
    .run(&mut ());

  exit
}

#[must_use = "this effect does nothing until it is run"]
fn launch<Host: host::Services>(intent: Intent) -> impl Effect<ExitCode, Never, Host> {
  move |host: &mut Host| match intent {
    Intent::SelectArea => Ok(match host.request_selection() {
      Ok(()) => ExitCode::SUCCESS,
      Err(fault) => {
        console_core_logging::error!("opening screenshot area: {fault}");
        ExitCode::FAILURE
      }
    }),
    Intent::Serve => serve(host),
  }
}

fn serve(host: &mut impl host::Services) -> Result<ExitCode, Never> {
  let wearing = match worn().run(host.palette()) {
    Ok(wearing) => wearing,
    Err(why) => {
      console_core_logging::error!("no palette: {why}");

      return Ok(ExitCode::FAILURE);
    }
  };

  let surface = match Surface::connect().run(host.surfaces()) {
    Ok(surface) => surface,
    Err(why) => {
      console_core_logging::error!("{why}");

      return Ok(ExitCode::FAILURE);
    }
  };

  serve_surface(host, surface, wearing)
}

fn serve_surface(
  host: &mut impl host::Services,
  mut surface: Surface,
  wearing: Wearing,
) -> Result<ExitCode, Never> {
  let Ok(worker_host) = host.capture_worker();
  let capture = match capture::worker(worker_host).run(host.threads()) {
    Ok(capture) => capture,
    Err(fault) => {
      console_core_logging::error!("couldn’t start screen capture: {fault}");
      return Ok(ExitCode::FAILURE);
    }
  };

  Ok(match run(&mut surface, wearing, &capture, host) {
    Ok(()) => ExitCode::SUCCESS,
    Err(why) => {
      console_core_logging::error!("{why}");

      ExitCode::FAILURE
    }
  })
}

fn run(
  surface: &mut Surface,
  wearing: Wearing,
  capture: &SyncSender<capture::Request>,
  host: &mut impl host::Services,
) -> Result<(), SurfaceError> {
  let requests = match host.listen_for_selection() {
    Ok(socket) => Some(socket),
    Err(fault) => {
      console_core_logging::warn!("couldn’t listen for screenshot shortcuts: {fault}");
      None
    }
  };
  let Ok(controls) = Controls::for_application(CONTROL_CENTER);
  let showing = edge(surface)?;
  let panel = Panel {
    surface,
    wearing,
    capture,
    requests,
    opening: None,
    host,
  };
  let ran = iterate((panel, showing), |(mut driver, current)| {
    Ok(match driver.round(current, &controls) {
      Ok(visible) => Step::Again((driver, visible)),
      Err(fault) => Step::Halt(fault),
    })
  });

  run_ran(ran)
}

fn run_ran(ran: core::result::Result<SurfaceError, Endless>) -> Result<(), SurfaceError> {
  match ran {
    Ok(fault) => Err(fault),
    Err(Endless) => Ok(()),
  }
}

struct Panel<'a, H> {
  surface: &'a mut Surface,
  wearing: Wearing,
  capture: &'a SyncSender<capture::Request>,
  requests: Option<UnixDatagram>,
  opening: Option<CachedFrame<Wearing>>,
  host: &'a mut H,
}

impl<H: host::Services> Panel<'_, H> {
  fn round(
    &mut self,
    mut showing: Showing,
    controls: &Controls,
  ) -> Result<Showing, SurfaceError> {
    let waiting = self.requests.as_ref().map(AsFd::as_fd);
    let activity = self
      .surface
      .perform(Surface::wait_with_activity(waiting.as_slice(), None))?;

    match self.surface.closed() {
      Ok(Closed::Yes) => return Err(SurfaceError::Hung),
      Ok(Closed::No) => {}
    }

    let Ok(events) = self.surface.pointer_events();
    let Ok(keys) = self.surface.physical_key_presses();
    let Ok(request) = self.shortcut(activity, &mut showing);

    match request {
      Some(next) => self.apply(showing, next).map(|(visible, _)| visible),
      None => {
        let commands = keys.into_iter().flat_map(|press| {
          let Ok(action) = controls.action(press);
          action
        });
        self.inputs(showing, events, commands)
      }
    }
  }

  fn shortcut(
    &self,
    activity: console_panel_user_interface::ui::surface::Activity,
    showing: &mut Showing,
  ) -> Result<Option<Next>, Never> {
    let socket = match (activity, &self.requests) {
      (console_panel_user_interface::ui::surface::Activity::Host, _) | (_, None) => return Ok(None),
      (_, Some(socket)) => socket,
    };

    match console_operating_system::run_shared(focus::heard(), socket) {
      Ok(Some(focus::Request::Take)) => Showing::apply_to(showing, (Input::Shortcut, None)),
      Ok(Some(focus::Request::Release) | None) => Ok(None),
      Err(fault) => {
        console_core_logging::warn!("reading screenshot shortcut: {fault}");
        Ok(None)
      }
    }
  }

  fn inputs(
    &mut self,
    mut showing: Showing,
    events: Vec<PointerEvent>,
    keys: impl Iterator<Item = Action>,
  ) -> Result<Showing, SurfaceError> {
    let inputs = events
      .into_iter()
      .map(Input::Pointer)
      .chain(keys.map(Input::Key));
    let mut repaint = None;

    for input in inputs {
      let Ok(room) = self.surface.logical();
      let Ok(next) = Showing::apply_to(&mut showing, (input, room));

      match next {
        None => {}
        Some(command) => {
          let (after, pending) = self.apply(showing, command)?;
          showing = after;
          repaint = pending;
        }
      }
    }

    hover_showing(self.surface, &self.wearing, &mut showing, repaint)?;
    Ok(showing)
  }

  fn apply(
    &mut self,
    showing: Showing,
    next: Next,
  ) -> Result<(Showing, Option<RepaintHover>), SurfaceError> {
    let changed = match next {
      Next::Open => open(
        self.surface,
        &mut self.wearing,
        self.host.palette(),
        &mut self.opening,
      ),
      Next::Select(purpose, start) => select(
        self.surface,
        &mut self.wearing,
        purpose,
        start,
        self.host.palette(),
      ),
      Next::Capture(purpose, region) => {
        submit_capture(self.surface, self.capture, purpose, region, self.host)
      }
      Next::Dismiss(after) => self.dismiss(after),
      Next::Repaint => return Ok((showing, Some(RepaintHover))),
    };
    changed.map(|visible| (visible, None))
  }

  fn dismiss(&mut self, after: After) -> Result<Showing, SurfaceError> {
    let hidden = edge(self.surface)?;
    let Ok(()) = match after {
      After::Nothing => Ok(()),
      After::TakeScreenshot => send_capture(
        self.capture,
        capture::Request::Screenshot(None),
        self.host.capture_notices(),
      ),
      After::Launch(program) => start(program, self.host.programs()),
    };

    Ok(hidden)
  }
}

fn hover_showing(
  surface: &mut Surface,
  wearing: &Wearing,
  showing: &mut Showing,
  repaint: Option<RepaintHover>,
) -> Result<(), SurfaceError> {
  match showing {
    Showing::Sheet {
      sheet,
      focused,
      hover,
      ..
    } => hover_sheet(surface, wearing, sheet, (*focused, hover), repaint),
    Showing::Selecting {
      purpose,
      prompt,
      selection,
      hover,
    } => {
      let Ok(pointer) = surface.pointer_position();
      let Ok(over) = cancel_hover(**prompt, *selection, pointer);
      let Ok(target) = hover_showing_for_selecting(over);
      let Ok(feedback) = hover.observe(target);
      let Ok(()) = control_cursor(surface, target);

      match feedback.or(repaint) {
        Some(RepaintHover) => paint_selection(surface, wearing, *purpose, **prompt, *selection),
        None => Ok(()),
      }
    }
    Showing::Edge { .. } => Ok(()),
  }
}

fn hover_sheet(
  surface: &mut Surface,
  wearing: &Wearing,
  sheet: &Sheet,
  (focused, hover): (Tapped, &mut Hover<Tapped>),
  repaint: Option<RepaintHover>,
) -> Result<(), SurfaceError> {
  let Ok(pointer) = surface.pointer_position();
  let target = pointer.and_then(|at| {
    let Ok(hit) = hit_test(sheet, (at.x, at.y));
    (hit != Tapped::Outside).then_some(hit)
  });
  let Ok(feedback) = hover.observe(target);
  let Ok(()) = control_cursor(surface, target);

  match feedback.or(repaint) {
    Some(RepaintHover) => paint_sheet(surface, wearing, sheet, (focused, target)),
    None => Ok(()),
  }
}

fn hover_showing_for_selecting(over: Covers) -> core::result::Result<Option<()>, Never> {
  Ok(match over {
    Covers::Yes => Some(()),
    Covers::No => None,
  })
}

fn control_cursor<T>(surface: &mut Surface, target: Option<T>) -> Result<(), Never> {
  let cursor = target
    .as_ref()
    .map_or(PointerCursor::Default, |_| PointerCursor::Hand);

  surface.set_pointer_cursor(cursor)
}

fn cancel_hover(
  prompt: Prompt,
  selection: Selection,
  pointer: Option<Point<f64>>,
) -> Result<Covers, Never> {
  match (selection, pointer) {
    (Selection::Ready | Selection::Corners(_), Some(at)) => prompt.cancels(at),
    (Selection::Dragging(_), _) | (_, None) => Ok(Covers::No),
  }
}

fn submit_capture(
  surface: &mut Surface,
  capture: &SyncSender<capture::Request>,
  purpose: Purpose,
  region: Rectangle<i32>,
  host: &mut impl host::Services,
) -> Result<Showing, SurfaceError> {
  let located = screen_region(region, host.compositor());
  let put_away = edge(surface)?;

  let Ok(()) = match located {
    Ok(at) => send_capture(
      capture,
      match purpose {
        Purpose::Text => capture::Request::Text(at),
        Purpose::Screenshot => capture::Request::Screenshot(Some(at)),
      },
      host.capture_notices(),
    ),
    Err(fault) => {
      console_core_logging::warn!("screen selection: {fault}");
      capture::notify("Couldn’t capture the selection").run(host.capture_notices())
    }
  };

  Ok(put_away)
}

fn send_capture(
  capture: &SyncSender<capture::Request>,
  request: capture::Request,
  notices: &mut impl capture::Services,
) -> Result<(), Never> {
  match capture.try_send(request) {
    Ok(()) => Ok(()),
    Err(TrySendError::Full(_)) => capture::notify("Screen capture is busy").run(notices),
    Err(TrySendError::Disconnected(_)) => {
      capture::notify("Screen capture is unavailable").run(notices)
    }
  }
}

fn screen_region(
  region: Rectangle<i32>,
  compositor: &mut impl console_compositor::socket::Connection,
) -> Result<Rectangle<i64>, std::io::Error> {
  let layers = console_compositor::ask(console_compositor::Layers)
    .run(compositor)
    .map_err(std::io::Error::other)?;
  let Ok(namespace) = focus::Layer::ScreenSelection.namespace();
  let Ok(frame) = console_device_visibility::layer_state(&layers, namespace);
  let frame_2 =
    frame.ok_or_else(|| std::io::Error::other("the selection surface disappeared"))?;
  let Ok(size) = region.size.map(i64::from);
  Ok(Rectangle {
    origin: Point {
      x: frame_2.x.within_limits_add(i64::from(region.origin.x)),
      y: frame_2.y.within_limits_add(i64::from(region.origin.y)),
    },
    size,
  })
}

fn overlay(namespace: &str) -> Result<Wanted, Never> {
  Ok(Wanted {
    namespace: namespace.to_string(),
    anchor: Anchor::Whole,
    size: Size {
      width: 0,
      height: 0,
    },
    margin: Margin::default(),
    keyboard: Keyboard::Takes,
    room: Room::Over,
    under: Under::None,
  })
}

fn edge(surface: &mut Surface) -> Result<Showing, SurfaceError> {
  let Ok(wanted) = Wanted::edge(CONTROL_CENTER, Anchor::Top, EDGE, Under::None);
  let Ok(panel) = overlay(CONTROL_CENTER_PANEL);
  surface.perform(Surface::show_edge(&wanted, panel))?;

  paint(surface, &[])?;

  Ok(Showing::default())
}

fn refresh_colors(
  wearing: &mut Wearing,
  palette: &mut impl console_device_palette::Sources,
) -> Result<(), Never> {
  match worn().run(palette) {
    Ok(current) => *wearing = current,
    Err(fault) => {
      console_core_logging::warn!("console-control-center: refreshing theme: {fault}")
    }
  }

  Ok(())
}

fn open(
  surface: &mut Surface,
  wearing: &mut Wearing,
  palette: &mut impl console_device_palette::Sources,
  opening: &mut Option<CachedFrame<Wearing>>,
) -> Result<Showing, SurfaceError> {
  request_overlay(surface, CONTROL_CENTER_PANEL)?;
  let Ok(()) = refresh_colors(wearing, palette);
  surface.perform(Surface::configured())?;
  open_room(surface, wearing, opening)
}

fn open_room(
  surface: &mut Surface,
  wearing: &mut Wearing,
  opening: &mut Option<CachedFrame<Wearing>>,
) -> Result<Showing, SurfaceError> {
  let room = match surface.logical() {
    Ok(Some(room)) => room,
    Ok(None) => return edge(surface),
  };

  let Ok(laid) = sheet(room, wearing);
  let focused = Tapped::Screenshot;
  surface.perform(CachedFrame::draw(
    opening,
    *wearing,
    |pixels, device, points| {
      let Ok(shapes) = sheet_shapes(wearing, &laid, (focused, None));
      let frame = console_panel_user_interface::ui::painting::Frame { device, points };

      match console_panel_user_interface::ui::painting::onto(pixels, frame, &shapes) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("console-control-center: {fault}"),
      }

      Ok(())
    },
  ))?;

  Ok(Showing::Sheet {
    sheet: Box::new(laid),
    swipe: EdgeSwipe::default(),
    focused,
    hover: Hover::default(),
  })
}

fn select(
  surface: &mut Surface,
  wearing: &mut Wearing,
  purpose: Purpose,
  start: SelectionStart,
  palette: &mut impl console_device_palette::Sources,
) -> Result<Showing, SurfaceError> {
  let Ok(namespace) = focus::Layer::ScreenSelection.namespace();
  request_overlay(surface, namespace)?;
  surface.perform(Surface::configured())?;
  let room = match surface.logical() {
    Ok(Some(room)) => room,
    Ok(None) => return edge(surface),
  };

  let Ok(()) = refresh_colors(wearing, palette);
  let Ok(prompt) = selection::prompt(room, wearing);
  let Ok(initial) = Selection::initialize(&(start, room), None);
  let selection = initial.state;
  paint_selection(surface, wearing, purpose, prompt, selection)?;
  Ok(Showing::Selecting {
    purpose,
    prompt: Box::new(prompt),
    selection,
    hover: Hover::default(),
  })
}

fn request_overlay(surface: &mut Surface, namespace: &str) -> Result<(), SurfaceError> {
  let Ok(wanted) = overlay(namespace);
  surface.perform(Surface::request_replacement(&wanted))
}

fn paint_sheet(
  surface: &mut Surface,
  wearing: &Wearing,
  sheet: &Sheet,
  (focused, hover): (Tapped, Option<Tapped>),
) -> Result<(), SurfaceError> {
  let Ok(shapes) = sheet_shapes(wearing, sheet, (focused, hover));
  paint(surface, &shapes)
}

fn sheet_shapes(
  wearing: &Wearing,
  sheet: &Sheet,
  (focused, hover): (Tapped, Option<Tapped>),
) -> Result<Vec<Shape>, Never> {
  let mut laid = sheet.clone();
  let outline = Edge::Of {
    wide: 2,
    color: wearing.pink,
  };

  let Ok(focus) = laid.button_mut(focused);

  match focus {
    Some(button) => button.edge = outline,
    None => {}
  }

  let Ok(screenshot) = measure_label(SCREENSHOT, laid.screenshot.size.width);
  let Ok(screenshot_area) = measure_label(SCREENSHOT_AREA, laid.screenshot_area.size.width);
  let Ok(capture_text) = measure_label(CAPTURE_TEXT, laid.capture_text.size.width);
  let Ok(close) = measure_label(CLOSE, laid.close.size.width);
  let Ok(task_manager) = measure_label(TASK_MANAGER, laid.task_manager.size.width);
  let Ok(mut shapes) = render(
    &laid,
    Labels {
      screenshot,
      screenshot_area,
      capture_text,
      close,
      task_manager,
    },
    wearing,
  );

  let target = match hover {
    Some(action) => {
      let Ok(button) = laid.button_mut(action);
      button.copied()
    }
    None => None,
  };

  match target {
    Some(panel) => {
      let Ok(indicator) = hover_indicator(panel.at, panel.size, (wearing.pink, wearing.night));
      shapes.extend(indicator);
    }
    None => {}
  }

  Ok(shapes)
}

fn paint_selection(
  surface: &mut Surface,
  wearing: &Wearing,
  purpose: Purpose,
  prompt: Prompt,
  selection: Selection,
) -> Result<(), SurfaceError> {
  let Ok(available) = surface.logical();
  let room = match available {
    Some(room) => room,
    None => return Ok(()),
  };
  let Ok(view) = selection_view(selection, room, wearing, purpose);
  let (said, guides) = match view {
    SelectionView::Outline(shapes) => return paint(surface, &shapes),
    SelectionView::Prompt(said, guides) => (said, guides),
  };
  let Ok(instruction) = measure_label(said, prompt.instruction.size.width);
  let Ok(cancel) = measure_label(CANCEL, prompt.cancel.size.width);
  let Ok(header) = prompt.shapes(said, instruction, cancel, wearing);
  let Ok(mut shapes) = paint_shapes(wearing, purpose, prompt, header);

  shapes.extend(guides);
  let Ok(pointer) = surface.pointer_position();
  let Ok(hovered) = cancel_hover(prompt, selection, pointer);

  paint_hovered(surface, wearing, prompt, &mut shapes, hovered)
}

enum SelectionView {
  Outline([Shape; 4]),
  Prompt(&'static str, Vec<Shape>),
}

fn selection_view(
  selection: Selection,
  room: Size<u32>,
  wearing: &Wearing,
  purpose: Purpose,
) -> Result<SelectionView, Never> {
  match selection {
    Selection::Dragging(drag) => {
      let Ok(region) = drag.region(room);

      match region {
        Some(area) => {
          let Ok(shapes) = selection::outline(area, wearing);
          return Ok(SelectionView::Outline(shapes));
        }
        None => {}
      }
    }
    Selection::Corners(corners) => {
      let Ok(shapes) = corners.shapes(room, wearing);
      let Ok(instruction) = corners.instruction();
      return Ok(SelectionView::Prompt(instruction, shapes));
    }
    Selection::Ready => {}
  }

  let Ok(instruction) = purpose.instruction();
  Ok(SelectionView::Prompt(instruction, Vec::new()))
}

fn paint_shapes(
  wearing: &Wearing,
  purpose: Purpose,
  prompt: Prompt,
  header: [Shape; 4],
) -> core::result::Result<Vec<Shape>, Never> {
  let mut shapes = Vec::from(header);

  match purpose {
    Purpose::Screenshot => {
      let Ok(measured) = measure_label(CORNER_CONTROLS, prompt.controls.size.width);
      let Ok(controls) = prompt.control_shapes(measured, wearing);
      shapes.extend(controls);
    }
    Purpose::Text => {}
  }

  Ok(shapes)
}

fn paint_hovered(
  surface: &mut Surface,
  wearing: &Wearing,
  prompt: Prompt,
  shapes: &mut Vec<Shape>,
  hovered: Covers,
) -> Result<(), SurfaceError> {
  match hovered {
    Covers::Yes => {
      let Ok(indicator) = hover_indicator(
        prompt.cancel.at,
        prompt.cancel.size,
        (wearing.pink, wearing.night),
      );
      shapes.extend(indicator);
    }
    Covers::No => {}
  }

  paint(surface, shapes)
}

fn measure_label(said: &str, width: u32) -> Result<Size<u32>, Never> {
  let Ok(font) = TextStyle::Headline.font();
  console_panel_user_interface::ui::painting::measure_text(
    Run {
      said,
      weight: Weight::Bold,
      width,
    },
    &font,
  )
}

fn paint(surface: &mut Surface, shapes: &[Shape]) -> Result<(), SurfaceError> {
  let points = match surface.logical() {
    Ok(Some(points)) => points,
    Ok(None) => return Ok(()),
  };

  let Ok(painting) = console_panel_user_interface::ui::painting::painter(points, shapes, "console-control-center");
  surface.perform(Surface::redraw(painting))
}

fn start(
  program: InternalProgram,
  programs: &mut impl console_device_internal_programs::InternalPrograms,
) -> Result<(), Never> {
  let Ok(mut starting) = program.command().run(programs);
  let Ok(named) = program.name();

  let _ = starting.stdout(Stdio::null());

  match console_program_lifetime::Effect::run(console_program_lifetime::let_go(), &mut starting) {
    Ok(_it_outlives_the_sheet) => {}
    Err(why) => eprintln!("console-control-center: {named}: {why}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_color::palette;
  use console_panel_user_interface::ui::surface::fingers::{Fingers, Touch};
  use console_panel_user_interface::layer_input::Direction;

  fn step(
    showing: &mut Showing,
    event: PointerEvent,
    room: Option<Size<u32>>,
  ) -> Result<Option<Next>, Never> {
    Showing::apply_to(showing, (Input::Pointer(event), room))
  }

  fn keyed(
    showing: &mut Showing,
    key: Action,
    room: Option<Size<u32>>,
  ) -> Result<Option<Next>, Never> {
    Showing::apply_to(showing, (Input::Key(key), room))
  }

  fn selection_key(
    purpose: Purpose,
    selection: &mut Selection,
    key: Action,
    room: Option<Size<u32>>,
  ) -> Result<Option<Next>, Never> {
    selection.observe((purpose, input::Pick::Key(key), room))
  }

  #[test]
  fn only_a_downward_swipe_opens_the_sheet_from_the_top_edge() {
    let mut showing = Showing::default();
    let press = PointerEvent::Down { at: (50.0, 3.0) };
    let events = [
      (press, None),
      (PointerEvent::Up, None),
      (press, None),
      (PointerEvent::Moved { at: (110.0, 8.0) }, None),
      (PointerEvent::Up, None),
      (press, None),
      (PointerEvent::Moved { at: (50.0, 30.0) }, None),
      (PointerEvent::Moved { at: (50.0, 60.0) }, Some(Next::Open)),
      (PointerEvent::Moved { at: (50.0, 100.0) }, None),
      (PointerEvent::Up, None),
    ];

    for (event, expected) in events {
      assert_eq!(step(&mut showing, event, None), Ok(expected));
    }
  }

  #[test]
  fn lifting_a_finger_submits_its_dragged_region() -> Result<(), Box<dyn std::error::Error>> {
    let Ok(colors) = palette::read(include_str!(
      "../../../../files/usr/local/lib/console/palette.sh"
    ));
    let wearing = Wearing::out_of(&colors)?;
    let room = Size {
      width: 800,
      height: 600,
    };
    let Ok(prompt) = selection::prompt(room, &wearing);
    let purpose = Purpose::Screenshot;
    let mut showing = Showing::Selecting {
      purpose,
      prompt: Box::new(prompt),
      selection: Selection::Ready,
      hover: Hover::default(),
    };
    let mut fingers = Fingers::default();

    let touches = [
      Touch::Down {
        id: 1,
        at: (50.0, 70.0),
      },
      Touch::Moved {
        id: 1,
        at: (105.0, 90.0),
      },
      Touch::Up { id: 1 },
    ];
    let expected = [
      None,
      Some(Next::Repaint),
      Some(Next::Capture(
        purpose,
        Rectangle {
          origin: Point { x: 50, y: 70 },
          size: Size {
            width: 55,
            height: 20,
          },
        },
      )),
    ];
    for (touch, next) in touches.into_iter().zip(expected) {
      let Ok(event) = fingers.handle_touch(touch);
      let touch_event = event.ok_or("a drag should produce a pointer event")?;
      assert_eq!(step(&mut showing, touch_event, Some(room)), Ok(next));
    }

    Ok(())
  }

  #[test]
  fn a_shortcut_replaces_text_selection_but_preserves_a_screenshot_drag()
  -> Result<(), palette::PaletteError> {
    let Ok(colors) = palette::read(include_str!(
      "../../../../files/usr/local/lib/console/palette.sh"
    ));
    let wearing = Wearing::out_of(&colors)?;
    let room = Size {
      width: 800,
      height: 600,
    };
    let Ok(prompt) = selection::prompt(room, &wearing);

    for purpose in [Purpose::Screenshot, Purpose::Text] {
      let mut showing = Showing::Selecting {
        purpose,
        prompt: Box::new(prompt),
        selection: Selection::Ready,
        hover: Hover::default(),
      };
      let down = PointerEvent::Down { at: (40.0, 60.0) };
      assert_eq!(step(&mut showing, down, Some(room)), Ok(None));
      assert_eq!(
        keyed(&mut showing, Action::Move(Direction::Right), Some(room)),
        Ok(None)
      );
      let Ok(next) = Showing::apply_to(&mut showing, (Input::Shortcut, None));

      match purpose {
        Purpose::Screenshot => {
          assert_eq!(next, None);
          assert!(matches!(
            showing,
            Showing::Selecting {
              selection: Selection::Dragging(_),
              ..
            }
          ));
        }
        Purpose::Text => assert_eq!(
          next,
          Some(Next::Select(
            Purpose::Screenshot,
            SelectionStart::PickCorners
          ))
        ),
      }
    }

    Ok(())
  }

  #[test]
  fn an_interrupted_drag_cannot_submit_on_release() -> Result<(), palette::PaletteError> {
    let Ok(colors) = palette::read(include_str!(
      "../../../../files/usr/local/lib/console/palette.sh"
    ));
    let wearing = Wearing::out_of(&colors)?;
    let room = Size {
      width: 800,
      height: 600,
    };
    let Ok(prompt) = selection::prompt(room, &wearing);
    let mut showing = Showing::Selecting {
      purpose: Purpose::Text,
      prompt: Box::new(prompt),
      selection: Selection::Ready,
      hover: Hover::default(),
    };

    for event in [
      PointerEvent::Left,
      PointerEvent::Cancelled,
      PointerEvent::Pinched { by: 1.0 },
    ] {
      let down = PointerEvent::Down { at: (50.0, 75.0) };
      let moved = PointerEvent::Moved { at: (120.0, 160.0) };
      assert_eq!(step(&mut showing, down, Some(room)), Ok(None));
      assert_eq!(
        step(&mut showing, moved, Some(room)),
        Ok(Some(Next::Repaint))
      );
      assert_eq!(
        step(&mut showing, event, Some(room)),
        Ok(Some(Next::Repaint))
      );
      assert_eq!(step(&mut showing, PointerEvent::Up, Some(room)), Ok(None));
      assert_eq!(keyed(&mut showing, Action::Activate, Some(room)), Ok(None));
    }

    Ok(())
  }

  #[test]
  fn the_shared_keyboard_and_pad_keys_pick_two_corners_and_allow_fine_movement() {
    let room = Some(Size {
      width: 800,
      height: 600,
    });
    let purpose = Purpose::Screenshot;
    let mut selecting = Selection::Ready;

    for key in [
      Action::Move(Direction::Left),
      Action::Activate,
      Action::Activate,
      Action::Move(Direction::Right),
      Action::Move(Direction::Down),
      Action::More,
      Action::Move(Direction::Down),
    ] {
      assert_eq!(
        selection_key(purpose, &mut selecting, key, room),
        Ok(Some(Next::Repaint))
      );
    }

    assert_eq!(
      selection_key(purpose, &mut selecting, Action::Activate, room),
      Ok(Some(Next::Capture(
        purpose,
        Rectangle {
          origin: Point { x: 368, y: 300 },
          size: Size {
            width: 32,
            height: 33
          }
        },
      )))
    );
    assert_eq!(
      selection_key(purpose, &mut selecting, Action::Cancel, room),
      Ok(Some(Next::Dismiss(After::Nothing)))
    );
  }

  #[test]
  fn each_button_can_be_tapped_or_selected() -> Result<(), palette::PaletteError> {
    let Ok(colors) = palette::read(include_str!(
      "../../../../files/usr/local/lib/console/palette.sh"
    ));
    let wearing = Wearing::out_of(&colors)?;
    let Ok(laid) = sheet(
      Size {
        width: 800,
        height: 600,
      },
      &wearing,
    );
    let buttons = [
      (laid.screenshot, Next::Dismiss(After::TakeScreenshot)),
      (
        laid.screenshot_area,
        Next::Select(Purpose::Screenshot, SelectionStart::AwaitDrag),
      ),
      (
        laid.capture_text,
        Next::Select(Purpose::Text, SelectionStart::AwaitDrag),
      ),
      (
        laid.close,
        Next::Dismiss(After::Launch(InternalProgram::PutAway)),
      ),
      (
        laid.task_manager,
        Next::Dismiss(After::Launch(InternalProgram::TaskManager)),
      ),
    ];
    let mut showing = Showing::Sheet {
      sheet: Box::new(laid),
      swipe: EdgeSwipe::default(),
      focused: Tapped::TaskManager,
      hover: Hover::default(),
    };

    for (panel, expected) in buttons {
      let Ok(focus) = keyed(&mut showing, Action::Next, None);
      assert_eq!(focus, Some(Next::Repaint));
      let Ok(chosen) = keyed(&mut showing, Action::Activate, None);

      assert_eq!(chosen.as_ref(), Some(&expected));
      let at = (
        f64::from(panel.at.x) + f64::from(panel.size.width) / 2.0,
        f64::from(panel.at.y) + f64::from(panel.size.height) / 2.0,
      );
      let Ok(down) = step(&mut showing, PointerEvent::Down { at }, None);
      let Ok(up) = step(&mut showing, PointerEvent::Up, None);
      assert_eq!(down, None);
      assert_eq!(up, Some(expected));

      let Ok(second_press) = step(&mut showing, PointerEvent::Down { at }, None);
      let Ok(cancelled) = step(&mut showing, PointerEvent::Cancelled, None);
      let Ok(release_after_cancel) = step(&mut showing, PointerEvent::Up, None);
      assert_eq!(second_press, None);
      assert_eq!(cancelled, None);
      assert_eq!(release_after_cancel, None);
    }

    Ok(())
  }
}
