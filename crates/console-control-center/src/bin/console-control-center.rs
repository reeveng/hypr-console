use console_core_arithmetic::WithinLimitsAdd;
use std::os::fd::AsFd;
use std::os::unix::net::UnixDatagram;
use std::process::{ExitCode, Stdio};
use std::sync::mpsc::{SyncSender, TrySendError};

#[path = "console-control-center/capture.rs"]
mod capture;
#[path = "console-control-center/host.rs"]
mod host;

use console_control_center::selection::{
  self, CANCEL, CORNER_CONTROLS, Corners, Drag, Prompt, Purpose,
};
use console_control_center::{
  CAPTURE_TEXT, CLOSE, EDGE, Labels, SCREENSHOT, SCREENSHOT_AREA, Sheet, TASK_MANAGER, Tapped,
  hit_test, render, sheet,
};
use console_core_color::palette::Wearing;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_internal_programs::{InternalProgram, SELECT_SCREENSHOT_AREA};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_pointer::{EDGE_SWIPE, Swipe, swipe};
use console_core_shapes::{Covers, Edge, Shape, Weight, hover_indicator};
use console_draw_painting::Run;
use console_draw_surface::{
  Activation, Anchor, CachedFrame, Closed, Hover, Keyboard, KeyboardEvent, Keysym, Margin,
  PointerCursor, PointerEvent, RepaintHover, Room, Surface, SurfaceError, Under, Wanted,
};
use console_onscreen::{CONTROL_CENTER, CONTROL_CENTER_PANEL, focus};
use console_operating_system::Effect;
use console_palette::worn;

enum Showing {
  Edge {
    from: Option<(f64, f64)>,
  },
  Sheet {
    sheet: Box<Sheet>,
    at: Option<(f64, f64)>,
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

enum SelectionStart {
  AwaitDrag,
  PickCorners,
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum Next {
  Stay,
  Open,
  PutAway,
  TakeScreenshot,
  Select(Purpose),
  Capture(Purpose, Rectangle<i32>),
  Launch(InternalProgram),
  Repaint,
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
      eprintln!("console-control-center: no palette: {why}");

      return Ok(ExitCode::FAILURE);
    }
  };

  let mut surface = match Surface::connect().run(host.surfaces()) {
    Ok(surface) => surface,
    Err(why) => {
      eprintln!("console-control-center: {why}");

      return Ok(ExitCode::FAILURE);
    }
  };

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
      eprintln!("console-control-center: {why}");

      ExitCode::FAILURE
    }
  })
}

fn run(
  surface: &mut Surface,
  mut wearing: Wearing,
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
  let showing = edge(surface)?;
  let mut opening = None;

  let ran = iterate(
    (surface, showing, &mut wearing, host, &mut opening),
    |(surface_2, showing_2, wearing_2, host_2, cache)| {
      Ok(
        match round(
          surface_2,
          wearing_2,
          showing_2,
          capture,
          (requests.as_ref(), cache),
          host_2,
        ) {
          Ok(showing_3) => Step::Again((surface_2, showing_3, wearing_2, host_2, cache)),
          Err(fault) => Step::Halt(fault),
        },
      )
    },
  );

  run_ran(ran)
}

fn run_ran(ran: core::result::Result<SurfaceError, Endless>) -> Result<(), SurfaceError> {
  match ran {
    Ok(fault) => Err(fault),
    Err(Endless) => Ok(()),
  }
}

fn round(
  surface: &mut Surface,
  wearing: &mut Wearing,
  mut showing: Showing,
  capture: &SyncSender<capture::Request>,
  (requests, opening): (Option<&UnixDatagram>, &mut Option<CachedFrame<Wearing>>),
  host: &mut impl host::Services,
) -> Result<Showing, SurfaceError> {
  let waiting = requests.map(AsFd::as_fd);
  let activity = surface.perform(Surface::wait_with_activity(waiting.as_slice(), None))?;

  match surface.closed() {
    Ok(Closed::Yes) => return Err(SurfaceError::Hung),
    Ok(Closed::No) => {}
  }

  let Ok(events) = surface.pointer_events();
  let Ok(keys) = surface.keyboard_events();

  let shortcut = match activity {
    console_draw_surface::Activity::Host => None,
    console_draw_surface::Activity::Descriptor(_) | console_draw_surface::Activity::General => {
      requests
    }
  };

  match shortcut {
    Some(socket) => match console_operating_system::run_shared(focus::heard(), socket) {
      Ok(Some(focus::Request::Take)) => match showing {
        Showing::Selecting {
          purpose: Purpose::Screenshot,
          ..
        } => {}
        Showing::Edge { .. }
        | Showing::Sheet { .. }
        | Showing::Selecting {
          purpose: Purpose::Text,
          ..
        } => {
          return select(
            surface,
            wearing,
            Purpose::Screenshot,
            SelectionStart::PickCorners,
            host.palette(),
          );
        }
      },
      Err(fault) => console_core_logging::warn!("reading screenshot shortcut: {fault}"),
      Ok(Some(focus::Request::Release) | None) => {}
    },
    ::core::option::Option::None => {}
  }

  let mut repaint = None;

  for input in events
    .into_iter()
    .map(Input::Pointer)
    .chain(keys.into_iter().map(Input::Key))
  {
    let Ok(room) = surface.logical();
    let Ok(next) = match input {
      Input::Pointer(event) => step(&mut showing, event, room),
      Input::Key(KeyboardEvent::Down { key }) => keyed(&mut showing, key, room),
    };

    repaint = match &next {
      Next::Stay => repaint,
      Next::Repaint => Some(RepaintHover),
      Next::Open
      | Next::PutAway
      | Next::TakeScreenshot
      | Next::Select(_)
      | Next::Capture(_, _)
      | Next::Launch(_) => None,
    };

    showing = match next {
      Next::Stay | Next::Repaint => showing,
      Next::Open => open(surface, wearing, host.palette(), opening)?,
      Next::PutAway => edge(surface)?,
      Next::TakeScreenshot => {
        let put_away = edge(surface)?;
        let Ok(()) = send_capture(
          capture,
          capture::Request::Screenshot(None),
          host.capture_notices(),
        );

        put_away
      }
      Next::Select(purpose) => select(
        surface,
        wearing,
        purpose,
        SelectionStart::AwaitDrag,
        host.palette(),
      )?,
      Next::Capture(purpose, region) => submit_capture(surface, capture, purpose, region, host)?,
      Next::Launch(program) => {
        let put_away = edge(surface)?;
        let Ok(()) = start(program, host.programs());

        put_away
      }
    };
  }

  hover_showing(surface, wearing, &mut showing, repaint)?;

  Ok(showing)
}

fn hover_showing(
  surface: &mut Surface,
  wearing: &Wearing,
  showing: &mut Showing,
  repaint: Option<RepaintHover>,
) -> Result<(), SurfaceError> {
  let Ok(pointer) = surface.pointer_position();

  match showing {
    Showing::Sheet {
      sheet,
      focused,
      hover,
      ..
    } => {
      let target = pointer.and_then(|at| {
        let Ok(hit) = hit_test(sheet, (at.x, at.y));

        (hit != Tapped::Outside).then_some(hit)
      });
      let Ok(feedback) = hover.observe(target);
      let Ok(()) = control_cursor(surface, target);

      match feedback.or(repaint) {
        Some(RepaintHover) => paint_sheet(surface, wearing, sheet, (*focused, target)),
        None => Ok(()),
      }
    }
    Showing::Selecting {
      purpose,
      prompt,
      selection,
      hover,
    } => {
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

enum Input {
  Pointer(PointerEvent),
  Key(KeyboardEvent),
}

fn keyed(showing: &mut Showing, key: Keysym, room: Option<Size<u32>>) -> Result<Next, Never> {
  let (sheet, focused) = match showing {
    Showing::Sheet { sheet, focused, .. } => (sheet, focused),
    Showing::Selecting {
      purpose, selection, ..
    } => {
      return selection_key(*purpose, selection, key, room);
    }
    Showing::Edge { .. } => return Ok(Next::Stay),
  };

  let target = match key {
    Keysym::Left | Keysym::ISO_Left_Tab => {
      let Ok(tapped) = keyed_for_focused(focused);
      tapped
    }
    Keysym::Right | Keysym::Tab => {
      let Ok(tapped) = keyed_focused(focused);
      tapped
    }
    Keysym::Up => {
      let Ok(tapped) = keyed_for_up(focused);
      tapped
    }
    Keysym::Down => {
      let Ok(tapped) = keyed_for_down(focused);
      tapped
    }
    Keysym::Return | Keysym::KP_Enter | Keysym::space => {
      return activated(sheet, Activation::Focused, *focused);
    }
    Keysym::Escape => return Ok(Next::PutAway),
    _ => return Ok(Next::Stay),
  };

  *focused = target;
  Ok(Next::Repaint)
}

fn keyed_for_focused(focused: &mut Tapped) -> Result<Tapped, Never> {
  Ok(match *focused {
    Tapped::Screenshot | Tapped::Outside => Tapped::TaskManager,
    Tapped::ScreenshotArea => Tapped::Screenshot,
    Tapped::CaptureText => Tapped::ScreenshotArea,
    Tapped::Close => Tapped::CaptureText,
    Tapped::TaskManager => Tapped::Close,
  })
}

fn keyed_focused(focused: &mut Tapped) -> Result<Tapped, Never> {
  Ok(match *focused {
    Tapped::Screenshot => Tapped::ScreenshotArea,
    Tapped::ScreenshotArea => Tapped::CaptureText,
    Tapped::CaptureText => Tapped::Close,
    Tapped::Close => Tapped::TaskManager,
    Tapped::Outside | Tapped::TaskManager => Tapped::Screenshot,
  })
}

fn keyed_for_up(focused: &mut Tapped) -> Result<Tapped, Never> {
  Ok(match *focused {
    Tapped::Screenshot | Tapped::ScreenshotArea | Tapped::Outside => Tapped::TaskManager,
    Tapped::CaptureText => Tapped::Screenshot,
    Tapped::Close => Tapped::ScreenshotArea,
    Tapped::TaskManager => Tapped::CaptureText,
  })
}

fn keyed_for_down(focused: &mut Tapped) -> Result<Tapped, Never> {
  Ok(match *focused {
    Tapped::Screenshot | Tapped::Outside => Tapped::CaptureText,
    Tapped::ScreenshotArea => Tapped::Close,
    Tapped::CaptureText | Tapped::Close => Tapped::TaskManager,
    Tapped::TaskManager => Tapped::Screenshot,
  })
}

fn selection_key(
  purpose: Purpose,
  selection: &mut Selection,
  key: Keysym,
  room: Option<Size<u32>>,
) -> Result<Next, Never> {
  match key {
    Keysym::Escape => return Ok(Next::PutAway),
    _other => {}
  }

  let size = match (purpose, room) {
    (Purpose::Screenshot, Some(size)) => size,
    (Purpose::Screenshot, None) | (Purpose::Text, _) => return Ok(Next::Stay),
  };

  let mut corners = match selection {
    Selection::Corners(corners) => *corners,
    Selection::Ready => {
      let Ok(centered) = Corners::centered(size);

      centered
    }
    Selection::Dragging(_) => return Ok(Next::Stay),
  };

  let Ok(()) = match key {
    Keysym::Left => corners.move_by(Point { x: -1, y: 0 }, size),
    Keysym::Right => corners.move_by(Point { x: 1, y: 0 }, size),
    Keysym::Up => corners.move_by(Point { x: 0, y: -1 }, size),
    Keysym::Down => corners.move_by(Point { x: 0, y: 1 }, size),
    Keysym::Tab | Keysym::ISO_Left_Tab | Keysym::F18 => corners.toggle_fine(),
    Keysym::Return | Keysym::KP_Enter | Keysym::space => {
      let Ok(region) = corners.pick(size);

      match region {
        Some(region_2) => return Ok(Next::Capture(purpose, region_2)),
        None => Ok(()),
      }
    }
    _ => return Ok(Next::Stay),
  };

  *selection = Selection::Corners(corners);
  Ok(Next::Repaint)
}

fn activated(
  sheet: &Sheet,
  activation: Activation<(f64, f64)>,
  focused: Tapped,
) -> Result<Next, Never> {
  let Ok(target) = activated_resolve(sheet, activation, focused);

  Ok(match target {
    Some(Tapped::Screenshot) => Next::TakeScreenshot,
    Some(Tapped::ScreenshotArea) => Next::Select(Purpose::Screenshot),
    Some(Tapped::CaptureText) => Next::Select(Purpose::Text),
    Some(Tapped::Close) => Next::Launch(InternalProgram::PutAway),
    Some(Tapped::TaskManager) => Next::Launch(InternalProgram::TaskManager),
    Some(Tapped::Outside) => Next::PutAway,
    None => Next::Stay,
  })
}

fn activated_resolve(
  sheet: &Sheet,
  activation: Activation<(f64, f64)>,
  focused: Tapped,
) -> Result<Option<Tapped>, Never> {
  activation.resolve(
    || Some(focused),
    |point| match hit_test(sheet, point) {
      ::core::result::Result::Ok(_result_value) => ::core::option::Option::Some(_result_value),
      ::core::result::Result::Err(_impossible_variant) => match _impossible_variant {},
    },
  )
}

fn step(
  showing: &mut Showing,
  event: PointerEvent,
  room: Option<Size<u32>>,
) -> Result<Next, Never> {
  Ok(match (showing, event) {
    (
      Showing::Selecting {
        purpose,
        prompt,
        selection,
        ..
      },
      event_2,
    ) => {
      return selection_step(*purpose, **prompt, selection, event_2, room);
    }
    (Showing::Edge { from }, PointerEvent::Down { at }) => {
      *from = Some(at);

      Next::Stay
    }
    (Showing::Edge { from }, PointerEvent::Moved { at }) => {
      let start = match *from {
        Some(start) => start,
        None => return Ok(Next::Stay),
      };
      let Ok(direction) = swipe(start, at, EDGE_SWIPE);

      {
        let Ok(selected_direction) = step_for_direction(from, direction);
        selected_direction
      }
    }
    (Showing::Edge { from }, PointerEvent::Up | PointerEvent::Cancelled | PointerEvent::Left) => {
      *from = None;

      Next::Stay
    }
    (Showing::Edge { .. }, PointerEvent::Scrolled { .. } | PointerEvent::Pinched { .. }) => {
      Next::Stay
    }
    (Showing::Sheet { at, .. }, PointerEvent::Down { at: down }) => {
      *at = Some(down);

      Next::Stay
    }
    (
      Showing::Sheet {
        sheet, at, focused, ..
      },
      PointerEvent::Up,
    ) => match at.take() {
      Some(start) => return activated(sheet, Activation::At(start), *focused),
      None => Next::Stay,
    },
    (Showing::Sheet { at, .. }, PointerEvent::Cancelled | PointerEvent::Left) => {
      *at = None;

      Next::Stay
    }
    (Showing::Sheet { at: Some(from), .. }, PointerEvent::Moved { at }) => {
      let Ok(direction) = swipe(*from, at, EDGE_SWIPE);

      {
        let Ok(selected_direction) = step_direction(direction);
        selected_direction
      }
    }
    (Showing::Sheet { at: None, .. }, PointerEvent::Moved { .. })
    | (Showing::Sheet { .. }, PointerEvent::Scrolled { .. } | PointerEvent::Pinched { .. }) => {
      Next::Stay
    }
  })
}

fn step_for_direction(
  from: &mut Option<(f64, f64)>,
  direction: Option<Swipe>,
) -> Result<Next, Never> {
  Ok(match direction {
    Some(Swipe::Down) => {
      *from = None;

      Next::Open
    }
    Some(Swipe::Up | Swipe::Left | Swipe::Right) | None => Next::Stay,
  })
}

fn step_direction(direction: Option<Swipe>) -> Result<Next, Never> {
  Ok(match direction {
    Some(Swipe::Up) => Next::PutAway,
    Some(Swipe::Down | Swipe::Left | Swipe::Right) | None => Next::Stay,
  })
}

fn selection_step(
  purpose: Purpose,
  prompt: Prompt,
  selection: &mut Selection,
  event: PointerEvent,
  room: Option<Size<u32>>,
) -> Result<Next, Never> {
  Ok(match event {
    PointerEvent::Down { at: (x, y) } => {
      let point = Point { x, y };
      *selection = Selection::Dragging(Drag {
        from: point,
        at: point,
      });
      Next::Stay
    }
    PointerEvent::Moved { at: (x, y) } => match selection {
      Selection::Dragging(drag) => {
        drag.at = Point { x, y };
        Next::Repaint
      }
      Selection::Ready | Selection::Corners(_) => Next::Stay,
    },
    PointerEvent::Up => {
      let drag = match *selection {
        Selection::Dragging(drag) => drag,
        Selection::Ready | Selection::Corners(_) => return Ok(Next::Stay),
      };

      *selection = Selection::Ready;
      let region = room.and_then(|size| {
        let Ok(region) = drag.region(size);
        region
      });
      let Ok(cancel) = prompt.cancels(drag.from);
      let Ok(ended_on_cancel) = prompt.cancels(drag.at);

      {
        let Ok(selected) = selection_step_for_up(purpose, region, cancel, ended_on_cancel);
        selected
      }
    }
    PointerEvent::Cancelled | PointerEvent::Left | PointerEvent::Pinched { .. } => {
      match selection {
        Selection::Dragging(_) => {
          *selection = Selection::Ready;
          Next::Repaint
        }
        Selection::Ready | Selection::Corners(_) => Next::Stay,
      }
    }
    PointerEvent::Scrolled { .. } => Next::Stay,
  })
}

fn selection_step_for_up(
  purpose: Purpose,
  region: Option<Rectangle<i32>>,
  cancel: Covers,
  ended_on_cancel: Covers,
) -> Result<Next, Never> {
  Ok(match (region, cancel, ended_on_cancel) {
    (Some(region_2), _, _) => Next::Capture(purpose, region_2),
    (None, Covers::Yes, Covers::Yes) => Next::PutAway,
    (None, _, _) => Next::Repaint,
  })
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
  let Ok(frame) = console_onscreen::layer_state(&layers, namespace);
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

  Ok(Showing::Edge { from: None })
}

fn refresh_colors(
  wearing: &mut Wearing,
  palette: &mut impl console_palette::Sources,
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
  palette: &mut impl console_palette::Sources,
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
      let frame = console_draw_painting::Frame { device, points };

      match console_draw_painting::onto(pixels, frame, &shapes) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("console-control-center: {fault}"),
      }

      Ok(())
    },
  ))?;

  Ok(Showing::Sheet {
    sheet: Box::new(laid),
    at: None,
    focused,
    hover: Hover::default(),
  })
}

fn select(
  surface: &mut Surface,
  wearing: &mut Wearing,
  purpose: Purpose,
  start: SelectionStart,
  palette: &mut impl console_palette::Sources,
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
  let Ok(selection) = select_selection(start, room);
  paint_selection(surface, wearing, purpose, prompt, selection)?;
  Ok(Showing::Selecting {
    purpose,
    prompt: Box::new(prompt),
    selection,
    hover: Hover::default(),
  })
}

fn select_selection(
  start: SelectionStart,
  room: Size<u32>,
) -> core::result::Result<Selection, Never> {
  Ok(match start {
    SelectionStart::AwaitDrag => Selection::Ready,
    SelectionStart::PickCorners => {
      let Ok(corners) = Corners::centered(room);

      Selection::Corners(corners)
    }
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

  match focused {
    Tapped::Screenshot => laid.screenshot.edge = outline,
    Tapped::ScreenshotArea => laid.screenshot_area.edge = outline,
    Tapped::CaptureText => laid.capture_text.edge = outline,
    Tapped::Close => laid.close.edge = outline,
    Tapped::TaskManager => laid.task_manager.edge = outline,
    Tapped::Outside => {}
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
    Some(Tapped::Screenshot) => Some(laid.screenshot),
    Some(Tapped::ScreenshotArea) => Some(laid.screenshot_area),
    Some(Tapped::CaptureText) => Some(laid.capture_text),
    Some(Tapped::Close) => Some(laid.close),
    Some(Tapped::TaskManager) => Some(laid.task_manager),
    Some(Tapped::Outside) | None => None,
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
  let room = {
    let outcome_room = surface.logical();

    match outcome_room {
      Ok(Some(matched_room)) => matched_room,
      ::core::result::Result::Ok(::core::option::Option::None)
      | ::core::result::Result::Err(_) => return Ok(()),
    }
  };

  let (said, guides) = match selection {
    Selection::Dragging(drag) => {
      let Ok(region) = drag.region(room);

      match region {
        Some(region_2) => {
          let Ok(shapes) = selection::outline(region_2, wearing);
          return paint(surface, &shapes);
        }
        ::core::option::Option::None => {}
      }

      let Ok(instruction) = purpose.instruction();

      (instruction, Vec::new())
    }
    Selection::Corners(corners) => {
      let Ok(shapes) = corners.shapes(room, wearing);
      let Ok(instruction) = corners.instruction();

      (instruction, shapes)
    }
    Selection::Ready => {
      let Ok(instruction) = purpose.instruction();

      (instruction, Vec::new())
    }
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
  console_draw_painting::measure_text(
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

  let Ok(painting) = console_draw_painting::painter(points, shapes, "console-control-center");
  surface.perform(Surface::redraw(painting))
}

fn start(
  program: InternalProgram,
  programs: &mut impl console_core_internal_programs::InternalPrograms,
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
  use console_draw_surface::fingers::{Fingers, Touch};

  #[test]
  fn only_a_downward_swipe_opens_the_sheet_from_the_top_edge() {
    let mut showing = Showing::Edge { from: None };
    let press = PointerEvent::Down { at: (50.0, 3.0) };
    let events = [
      (press, Next::Stay),
      (PointerEvent::Up, Next::Stay),
      (press, Next::Stay),
      (PointerEvent::Moved { at: (110.0, 8.0) }, Next::Stay),
      (PointerEvent::Up, Next::Stay),
      (press, Next::Stay),
      (PointerEvent::Moved { at: (50.0, 30.0) }, Next::Stay),
      (PointerEvent::Moved { at: (50.0, 60.0) }, Next::Open),
      (PointerEvent::Moved { at: (50.0, 100.0) }, Next::Stay),
      (PointerEvent::Up, Next::Stay),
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
      Next::Stay,
      Next::Repaint,
      Next::Capture(
        purpose,
        Rectangle {
          origin: Point { x: 50, y: 70 },
          size: Size {
            width: 55,
            height: 20,
          },
        },
      ),
    ];
    for (touch, next) in touches.into_iter().zip(expected) {
      let Ok(event) = fingers.handle_touch(touch);
      let touch_event = event.ok_or("a drag should produce a pointer event")?;
      assert_eq!(step(&mut showing, touch_event, Some(room)), Ok(next));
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
      Keysym::Left,
      Keysym::Return,
      Keysym::Return,
      Keysym::Right,
      Keysym::Down,
      Keysym::F18,
      Keysym::Down,
    ] {
      assert_eq!(
        selection_key(purpose, &mut selecting, key, room),
        Ok(Next::Repaint)
      );
    }

    assert_eq!(
      selection_key(purpose, &mut selecting, Keysym::Return, room),
      Ok(Next::Capture(
        purpose,
        Rectangle {
          origin: Point { x: 368, y: 300 },
          size: Size {
            width: 32,
            height: 33
          }
        },
      ))
    );
    assert_eq!(
      selection_key(purpose, &mut selecting, Keysym::Escape, room),
      Ok(Next::PutAway)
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
      (laid.screenshot, Next::TakeScreenshot),
      (laid.screenshot_area, Next::Select(Purpose::Screenshot)),
      (laid.capture_text, Next::Select(Purpose::Text)),
      (laid.close, Next::Launch(InternalProgram::PutAway)),
      (
        laid.task_manager,
        Next::Launch(InternalProgram::TaskManager),
      ),
    ];
    let mut showing = Showing::Sheet {
      sheet: Box::new(laid),
      at: None,
      focused: Tapped::TaskManager,
      hover: Hover::default(),
    };

    for (panel, expected) in buttons {
      let Ok(focus) = keyed(&mut showing, Keysym::Tab, None);
      assert_eq!(focus, Next::Repaint);
      let Ok(chosen) = keyed(&mut showing, Keysym::Return, None);

      assert_eq!(chosen, expected);
      let at = (
        f64::from(panel.at.x) + f64::from(panel.size.width) / 2.0,
        f64::from(panel.at.y) + f64::from(panel.size.height) / 2.0,
      );
      let Ok(down) = step(&mut showing, PointerEvent::Down { at }, None);
      let Ok(up) = step(&mut showing, PointerEvent::Up, None);
      assert_eq!(down, Next::Stay);
      assert_eq!(up, expected);

      let Ok(second_press) = step(&mut showing, PointerEvent::Down { at }, None);
      let Ok(cancelled) = step(&mut showing, PointerEvent::Cancelled, None);
      let Ok(release_after_cancel) = step(&mut showing, PointerEvent::Up, None);
      assert_eq!(second_press, Next::Stay);
      assert_eq!(cancelled, Next::Stay);
      assert_eq!(release_after_cancel, Next::Stay);
    }

    Ok(())
  }
}
