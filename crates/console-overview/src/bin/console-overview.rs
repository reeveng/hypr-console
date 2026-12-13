use console_core_computer_concepts::Equality;
use console_core_places::Locations;
use console_core_time::Duration;
use console_operating_system_linux::{Effect, run_shared, unix_datagram};
use console_palette::worn;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_compositor::workspace_snapshot::{self, QueryPlan, Snapshot};
use console_compositor::{DispatchResult, Script};
use console_core_arguments::{Operands, Presence, read};
use console_core_atomic_writes::filesystem;
use console_core_color::palette::Wearing;
use console_core_geometry::{Point, Size};
use console_core_internal_programs::OVERVIEW_SHOW;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_pointer::{EDGE_SWIPE, Swipe, swipe};
use console_core_shapes::Pixels;
use console_draw_painting::Frame;
use console_draw_surface::{
  Activation, Anchor, Closed, Keyboard, KeyboardEvent, Keysym, Margin, PointerEvent, Room,
  Surface, SurfaceError, Under, Wanted,
};
use console_events::ipc::{Client, ConnectionService, Reply, Request, Trace, Workspace};
use console_onscreen::{OVERVIEW, OVERVIEW_EDGE};
use console_overview::{
  Choosing, Chose, Dragged, EDGE, Hit, HorizontalPixels, Key, Measure, Overview, PlaceId, Scene,
  Stroke, Wandered, activate, carried, chose, chosen_window, dropped, held_by_the_pad, hit,
  overview, places, render, resized,
};
use console_response_times::{Wait, Waiting};

#[path = "console-overview/host.rs"]
mod host;

use host::{LocalHost, Services};

enum Showing {
  Edge {
    from: Option<Point<f64>>,
  },
  Open {
    laid: Box<Overview>,
    front: Option<PlaceId>,
    touch: Touch,
    choosing: Box<Choosing>,
    pictures: BTreeMap<String, Pixels>,
  },
}

const PICTURE_WIDEST: u32 = 480;

enum Touch {
  Lifted,
  Pressed { stroke: Stroke, on: Hit },
  Dragging(Dragged, PlaceId),
  Resizing { left: String, last: Point<f64> },
}

enum Next {
  Stay,
  Open,
  PutAway,
  Redraw,
  Ask(Script),
  AskAndPutAway(Script),
}

const SHOW: &str = "show";

const DATAGRAMS_PER_TURN: u32 = 32;

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-overview",
  about: "every workspace and its windows at once, waiting at the screen's edge until it is opened",
  flags: &[OVERVIEW_SHOW],
  operands: Operands::None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
  Show,
  None,
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = launch(&words).run(&mut LocalHost::default());

  code
}

#[must_use]
fn launch<Dependency: Services>(words: &[String]) -> impl Effect<ExitCode, Never, Dependency> {
  move |services: &mut Dependency| launch_with(words, services)
}

fn launch_with(words: &[String], services: &mut impl Services) -> Result<ExitCode, Never> {
  let line = match read(&COMMAND, words) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return Ok(ExitCode::from(code));
    }
  };
  let Ok(showing) = line.presence(OVERVIEW_SHOW);

  match showing {
    Presence::Present => {
      return show(services);
    }
    Presence::Absent => {}
  }

  let wearing = match worn().run(services.palette()) {
    Ok(wearing) => wearing,
    Err(why) => {
      eprintln!("console-overview: no palette: {why}");

      return Ok(ExitCode::FAILURE);
    }
  };

  let mut surface = match Surface::connect().run(services.wayland()) {
    Ok(surface) => surface,
    Err(why) => {
      eprintln!("console-overview: {why}");

      return Ok(ExitCode::FAILURE);
    }
  };

  Ok(match run(&mut surface, &wearing, services) {
    Ok(()) => ExitCode::SUCCESS,
    Err(why) => {
      eprintln!("console-overview: {why}");

      ExitCode::FAILURE
    }
  })
}

#[must_use]
fn show(services: &mut impl Services) -> Result<ExitCode, Never> {
  let Ok(socket_path) = socket(services.places());

  let at = match socket_path {
    Some(path) => path,
    None => {
      eprintln!("console-overview: there is no session or no compositor to show the overview in");

      return Ok(ExitCode::FAILURE);
    }
  };

  let sent = unix_datagram::unbound()
    .run(services.sockets())
    .and_then(|sending| run_shared(unix_datagram::send_to(SHOW.as_bytes(), &at), &sending));

  Ok(match sent {
    Ok(()) => ExitCode::SUCCESS,
    Err(why) => {
      eprintln!("console-overview: {}: {why}", at.display());

      ExitCode::FAILURE
    }
  })
}

struct SocketName(String);

impl SocketName {
  fn for_instance(instance: &str) -> Result<Option<Self>, Never> {
    Ok(match (instance, instance.find(['/', '\0'])) {
      ("", _) | (_, Some(_)) => None,
      (name, None) => Some(Self(format!("{OVERVIEW}-{name}.sock"))),
    })
  }
}

impl AsRef<Path> for SocketName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn socket(places: &mut impl Locations) -> Result<Option<PathBuf>, Never> {
  let Ok(runtime) = console_core_places::application_runtime().run(places);
  let Ok(signature) = console_compositor::instance().run(places);

  Ok(runtime.zip(signature).and_then(|(folder, instance)| {
    let Ok(name) = SocketName::for_instance(&instance);

    name.map(|name_2| folder.join(name_2))
  }))
}

fn listen(services: &mut impl Services) -> Result<Option<UnixDatagram>, Never> {
  let Ok(socket_path) = socket(services.places());

  let at = match socket_path {
    Some(path) => path,
    None => return Ok(None),
  };

  match filesystem::remove_file(&at).run(services.files()) {
    Ok(()) => {}
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => {}
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        eprintln!(
          "console-overview: could not prepare {}: {fault}",
          at.display()
        );

        return Ok(None);
      }
    },
  }

  let bound = unix_datagram::bind(&at)
    .run(services.sockets())
    .and_then(|told| {
      run_shared(unix_datagram::nonblocking(), &told)?;

      Ok(told)
    });

  Ok(match bound {
    Ok(told) => Some(told),
    Err(why) => {
      eprintln!(
        "console-overview: {}: {why}; the pad cannot open the overview",
        at.display()
      );

      None
    }
  })
}

fn heard(told: Option<&UnixDatagram>) -> Result<Command, Never> {
  let told_3 = match told {
    Some(told_2) => told_2,
    None => return Ok(Command::None),
  };

  let mut buffer = [0_u8; 16];
  let mut asked = Command::None;

  for _message in 0..DATAGRAMS_PER_TURN {
    match run_shared(unix_datagram::receive(&mut buffer), told_3) {
      Ok(got) => match Equality::from(buffer.get(..got) == Some(SHOW.as_bytes())) {
        Equality::Equal => asked = Command::Show,
        Equality::Unequal => {}
      },
      Err(fault) => {
        let kind = fault.kind();

        match (
          kind.cmp(&std::io::ErrorKind::WouldBlock),
          kind.cmp(&std::io::ErrorKind::Interrupted),
        ) {
          (Ordering::Equal, _) => break,
          (Ordering::Less | Ordering::Greater, Ordering::Equal) => continue,
          (Ordering::Less | Ordering::Greater, Ordering::Less | Ordering::Greater) => {
            eprintln!("console-overview: the show socket could not be read: {fault}");

            break;
          }
        }
      }
    }
  }

  Ok(asked)
}

fn key_of(key: Keysym) -> Result<Option<Key>, Never> {
  Ok(match key {
    Keysym::Left => Some(Key::Left),
    Keysym::Right => Some(Key::Right),
    Keysym::Up => Some(Key::Up),
    Keysym::Down => Some(Key::Down),
    Keysym::Return | Keysym::KP_Enter => Some(Key::Choose),
    Keysym::F18 => Some(Key::More),
    Keysym::Escape => Some(Key::Back),
    _any_other_key => None,
  })
}

fn run(
  surface: &mut Surface,
  wearing: &Wearing,
  services: &mut impl Services,
) -> Result<(), SurfaceError> {
  let Ok(told) = listen(services);
  let showing = edge(surface)?;

  let ran =
    console_core_iteration::iterate((surface, showing, services), |(board, current, host)| {
      let Ok(next) = turned(board, wearing, told.as_ref(), current, host);

      Ok(match next {
        Step::Again(after) => Step::Again((board, after, host)),
        Step::Halt(result) => Step::Halt(result),
      })
    });

  match ran {
    Ok(ended) => ended,
    Err(_endless) => Err(SurfaceError::Hung),
  }
}

type Turned = Step<Showing, Result<(), SurfaceError>>;

fn turned(
  surface: &mut Surface,
  wearing: &Wearing,
  told: Option<&UnixDatagram>,
  mut showing: Showing,
  services: &mut impl Services,
) -> Result<Turned, Never> {
  let waiting: Vec<BorrowedFd<'_>> = told.iter().map(|told_2| told_2.as_fd()).collect();

  match surface.perform(Surface::wait(&waiting, None)) {
    Ok(()) => {}
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  }

  match surface.closed() {
    Ok(Closed::Yes) => return Ok(Step::Halt(Err(SurfaceError::Hung))),
    Ok(Closed::No) => {}
  }

  let Ok(asked) = heard(told);
  let Ok(pointer) = surface.pointer_events();
  let Ok(keys) = surface.keyboard_events();
  let shown = match (asked, &showing) {
    (Command::Show, Showing::Edge { .. }) => Some(Next::Open),
    (Command::Show, Showing::Open { .. }) | (Command::None, _) => None,
  };
  let pressed = keys.into_iter().filter_map(|KeyboardEvent::Down { key }| {
    let Ok(pressed) = key_of(key);

    pressed
  });

  let Ok(nexts) = stepped(&mut showing, shown, pointer, pressed);

  for next in nexts {
    showing = match carry_out(surface, wearing, showing, next, services) {
      Ok(after) => after,
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    };
  }

  Ok(Step::Again(showing))
}

fn stepped(
  showing: &mut Showing,
  shown: Option<Next>,
  pointer: Vec<PointerEvent>,
  pressed: impl Iterator<Item = Key>,
) -> Result<Vec<Next>, Never> {
  let mut nexts: Vec<Next> = shown.into_iter().collect();

  for event in pointer {
    let Ok(next) = step(showing, event);

    nexts.push(next);
  }

  for key in pressed {
    let Ok(next) = step_key(showing, key);

    nexts.push(next);
  }

  let (redraws, mut once): (Vec<Next>, Vec<Next>) = nexts
    .into_iter()
    .partition(|next| matches!(next, Next::Redraw));

  match redraws.len() {
    0 => {}
    1.. => once.push(Next::Redraw),
  }

  Ok(once)
}

fn step_key(showing: &mut Showing, key: Key) -> Result<Next, Never> {
  let (laid, choosing) = match showing {
    Showing::Open { laid, choosing, .. } => (laid, choosing),
    Showing::Edge { .. } => return Ok(Next::Stay),
  };

  let Ok((after, did)) = chose(laid, choosing, key);

  **choosing = after;

  Ok(match did {
    Chose::Stay => Next::Redraw,
    Chose::Ask(lua) => Next::Ask(lua),
    Chose::AskAndPutAway(lua) => Next::AskAndPutAway(lua),
    Chose::PutAway => Next::PutAway,
  })
}

fn carry_out(
  surface: &mut Surface,
  wearing: &Wearing,
  showing: Showing,
  next: Next,
  services: &mut impl Services,
) -> Result<Showing, SurfaceError> {
  match next {
    Next::Stay => Ok(showing),
    Next::Open => open(surface, wearing, services),
    Next::PutAway => edge(surface),
    Next::Redraw => {
      draw(surface, wearing, &showing, services.text())?;

      Ok(showing)
    }
    Next::Ask(lua) => {
      let Ok(()) = ask(&lua, services.compositor());

      refreshed(surface, wearing, showing, services)
    }
    Next::AskAndPutAway(lua) => {
      let put_away = edge(surface)?;
      let Ok(()) = ask(&lua, services.compositor());

      Ok(put_away)
    }
  }
}

fn refreshed(
  surface: &mut Surface,
  wearing: &Wearing,
  showing: Showing,
  services: &mut impl Services,
) -> Result<Showing, SurfaceError> {
  let room = match surface.logical() {
    Ok(Some(room)) => room,
    Ok(None) => return Ok(showing),
  };

  let Ok(again) = looked(room, Observation::Read, services);

  let showing_2 = match (showing, again) {
    (
      Showing::Open {
        touch,
        choosing,
        pictures,
        ..
      },
      Some((laid, front)),
    ) => Showing::Open {
      laid: Box::new(laid),
      front,
      touch,
      choosing,
      pictures,
    },
    (open @ Showing::Open { .. }, None) => open,
    (edge @ Showing::Edge { .. }, Some(_) | None) => edge,
  };

  draw(surface, wearing, &showing_2, services.text())?;

  Ok(showing_2)
}

fn step(showing: &mut Showing, event: PointerEvent) -> Result<Next, Never> {
  match showing {
    Showing::Edge { from } => step_edge(from, event),
    Showing::Open { laid, touch, .. } => step_open(laid, touch, event),
  }
}

fn step_edge(from: &mut Option<Point<f64>>, event: PointerEvent) -> Result<Next, Never> {
  Ok(match (&from, event) {
    (_, PointerEvent::Down { at }) => {
      *from = Some(Point { x: at.0, y: at.1 });

      Next::Stay
    }
    (Some(start), PointerEvent::Moved { at }) => {
      let Ok(direction) = swipe((start.x, start.y), at, EDGE_SWIPE);

      match direction {
        Some(Swipe::Up) => {
          *from = None;

          Next::Open
        }
        Some(Swipe::Down | Swipe::Left | Swipe::Right) | None => Next::Stay,
      }
    }
    (_, PointerEvent::Up | PointerEvent::Cancelled | PointerEvent::Left) => {
      *from = None;

      Next::Stay
    }
    (None, PointerEvent::Moved { .. })
    | (_, PointerEvent::Scrolled { .. } | PointerEvent::Pinched { .. }) => Next::Stay,
  })
}

fn step_open(laid: &Overview, touch: &mut Touch, event: PointerEvent) -> Result<Next, Never> {
  let lifted = std::mem::replace(touch, Touch::Lifted);

  let (after, next) = match (lifted, event) {
    (Touch::Lifted, PointerEvent::Down { at }) => {
      let at_2 = Point { x: at.0, y: at.1 };
      let Ok(on) = hit(laid, at_2);

      (
        Touch::Pressed {
          stroke: Stroke {
            from: at_2,
            at: at_2,
          },
          on,
        },
        Next::Stay,
      )
    }
    (Touch::Pressed { stroke, on }, PointerEvent::Moved { at }) => {
      let Ok(moved) = pressed_moved(laid, stroke, on, Point { x: at.0, y: at.1 });

      moved
    }
    (Touch::Pressed { on, .. }, PointerEvent::Up) => {
      let Ok(went) = tapped(&on);

      (Touch::Lifted, went)
    }
    (Touch::Dragging(mut held, from), PointerEvent::Moved { at }) => {
      held.stroke.at = Point { x: at.0, y: at.1 };

      (Touch::Dragging(held, from), Next::Redraw)
    }
    (Touch::Dragging(held, from), PointerEvent::Up | PointerEvent::Left) => {
      let Ok(landed) = dropped(laid, from, held.stroke.at);
      let Ok(asked) = carried(&held.address, landed);

      (Touch::Lifted, asked.map_or(Next::Redraw, Next::Ask))
    }
    (Touch::Dragging(..), PointerEvent::Cancelled) => (Touch::Lifted, Next::Redraw),
    (Touch::Resizing { left, last }, PointerEvent::Moved { at }) => {
      let at_3 = Point { x: at.0, y: at.1 };
      let Ok(lua) = resized(laid, &left, HorizontalPixels(at_3.x - last.x));

      (Touch::Resizing { left, last: at_3 }, Next::Ask(lua))
    }
    (
      Touch::Lifted | Touch::Pressed { .. } | Touch::Resizing { .. },
      PointerEvent::Up | PointerEvent::Cancelled | PointerEvent::Left,
    ) => (Touch::Lifted, Next::Stay),
    (
      still,
      PointerEvent::Down { .. }
      | PointerEvent::Moved { .. }
      | PointerEvent::Scrolled { .. }
      | PointerEvent::Pinched { .. },
    ) => (still, Next::Stay),
  };

  *touch = after;

  Ok(next)
}

fn pressed_moved(
  laid: &Overview,
  stroke: Stroke,
  on: Hit,
  at: Point<f64>,
) -> Result<(Touch, Next), Never> {
  let stroke_2 = Stroke {
    from: stroke.from,
    at,
  };
  let Ok(wandered) = stroke_2.wandered();
  let Ok(swipe) = stroke_2.swipe();

  Ok(match (wandered, on) {
    (Wandered::No, on_2) => (
      Touch::Pressed {
        stroke: stroke_2,
        on: on_2,
      },
      Next::Stay,
    ),
    (
      Wandered::Yes,
      Hit::Tile {
        address,
        from,
        frame,
      },
    ) => (
      Touch::Dragging(
        Dragged {
          address,
          frame,
          stroke: stroke_2,
        },
        from,
      ),
      Next::Redraw,
    ),
    (Wandered::Yes, Hit::Divider { left }) => {
      let Ok(lua) = resized(laid, &left, HorizontalPixels(at.x - stroke_2.from.x));

      (Touch::Resizing { left, last: at }, Next::Ask(lua))
    }
    (Wandered::Yes, Hit::Card(_) | Hit::Close | Hit::None) => match swipe {
      Some(Swipe::Down) => (Touch::Lifted, Next::PutAway),
      Some(Swipe::Up | Swipe::Left | Swipe::Right) | None => (Touch::Lifted, Next::Stay),
    },
  })
}

fn tapped(on: &Hit) -> Result<Next, Never> {
  let Ok(went) = activate(Activation::At(on), None);

  Ok(match went {
    Chose::Stay => Next::Stay,
    Chose::Ask(lua) => Next::Ask(lua),
    Chose::AskAndPutAway(lua) => Next::AskAndPutAway(lua),
    Chose::PutAway => Next::PutAway,
  })
}

enum Observation {
  Recent,
  Read,
}

fn recent_snapshot(relay: &mut impl ConnectionService) -> Result<Option<Snapshot>, Never> {
  let mut client = match Client::session(Trace::Quiet).run(relay) {
    Ok(client) => client,
    Err(_relay_unavailable) => return Ok(None),
  };
  let request = Request::GetWorkspace { max_age_ms: 2_000 };

  Ok(
    match Client::call(request, Duration::from_millis(35)).run(&mut client) {
      Ok(Reply::Workspace(Workspace::Fresh { snapshot, .. })) => Some(snapshot),
      Ok(Reply::Workspace(Workspace::Stale) | Reply::Pong | Reply::Fault(_)) => None,
      Err(_no_snapshot_before_the_deadline) => None,
    },
  )
}

fn looked(
  room: Size<u32>,
  observation: Observation,
  services: &mut impl Services,
) -> Result<Option<(Overview, Option<PlaceId>)>, Never> {
  let snapshot = match observation {
    Observation::Recent => {
      let Ok(recent) = recent_snapshot(services.relay());

      match recent {
        Some(snapshot) => Ok(snapshot),
        None => direct_snapshot(services.compositor()),
      }
    }
    Observation::Read => direct_snapshot(services.compositor()),
  };
  let Snapshot {
    clients,
    monitors,
    front,
    ..
  } = match snapshot {
    Ok(snapshot_2) => snapshot_2,
    Err(why) => {
      eprintln!("console-overview: {why}");

      return Ok(None);
    }
  };

  let screen = monitors.iter().find_map(|screen| {
    let Ok(logical) = screen.logical();

    logical
  });

  let Ok(grouped) = places(clients);
  let Ok(laid) = overview(
    &grouped,
    match screen {
      Some(screen_2) => screen_2,
      None => room,
    },
  );

  Ok(Some((laid, front.map(|workspace| PlaceId(workspace.id)))))
}

fn direct_snapshot(
  compositor: &mut impl console_compositor::socket::Connection,
) -> Result<Snapshot, workspace_snapshot::Error> {
  match workspace_snapshot::capture_with(QueryPlan::Batch).run(compositor) {
    Ok(snapshot) => Ok(snapshot),
    Err(_batch_failed) => workspace_snapshot::capture_with(QueryPlan::Separate).run(compositor),
  }
}

fn ask(
  script: &Script,
  compositor: &mut impl console_compositor::socket::Connection,
) -> Result<(), Never> {
  let Ok(answered) = script.run().run(compositor);

  match answered {
    DispatchResult::Success => {}
    DispatchResult::Failure(why) => eprintln!("console-overview: {script}: {why}"),
  }

  Ok(())
}

fn edge(surface: &mut Surface) -> Result<Showing, SurfaceError> {
  let Ok(()) = surface.perform(Surface::hide());

  surface.perform(Surface::show(&Wanted {
    namespace: OVERVIEW_EDGE.to_string(),
    anchor: Anchor::Bottom,
    size: Size {
      width: 0,
      height: EDGE,
    },
    margin: Margin::default(),
    keyboard: Keyboard::Declines,
    room: Room::Over,
    under: Under::Anything,
  }))?;

  paint(surface, &[])?;

  Ok(Showing::Edge { from: None })
}

fn open(
  surface: &mut Surface,
  wearing: &Wearing,
  services: &mut impl Services,
) -> Result<Showing, SurfaceError> {
  let Ok(mut waiting) = Waiting::here(Wait {
    who: OVERVIEW,
    what: "opening",
  })
  .run(services.timing());
  let Ok(()) = surface.perform(Surface::hide());

  surface.perform(Surface::show(&Wanted {
    namespace: OVERVIEW.to_string(),
    anchor: Anchor::Whole,
    size: Size {
      width: 0,
      height: 0,
    },
    margin: Margin::default(),
    keyboard: Keyboard::Takes,
    room: Room::Over,
    under: Under::None,
  }))?;

  let Ok(()) = waiting.mark("surface").run(services.timing());

  let room = match surface.logical() {
    Ok(Some(room)) => room,
    Ok(None) => return edge(surface),
  };

  let Ok(seen) = looked(room, Observation::Recent, services);

  let (laid, front) = match seen {
    Some(seen_2) => seen_2,
    None => return edge(surface),
  };
  let Ok(()) = waiting.mark("compositor").run(services.timing());
  let windows = laid
    .cards
    .iter()
    .flat_map(|card| card.tiles.iter())
    .fold(0_u64, |many, _| many.saturating_add(1));
  let Ok(()) = waiting.counted("windows", windows);
  let mut showing = Showing::Open {
    laid: Box::new(laid),
    front,
    touch: Touch::Lifted,
    choosing: Box::new(Choosing::Untouched),
    pictures: BTreeMap::new(),
  };

  draw(surface, wearing, &showing, services.text())?;

  let Ok(()) = waiting.mark("drawn").run(services.timing());

  let taken = match console_overview::pictures::capture(PICTURE_WIDEST).run(services.wayland()) {
    Ok(taken) => taken,
    Err(why) => {
      eprintln!("console-overview: {why}");

      let Ok(()) = waiting.finish().run(services.timing());

      return Ok(showing);
    }
  };

  let Ok(()) = waiting.mark("pictures").run(services.timing());

  match &mut showing {
    Showing::Open { pictures, .. } => {
      pictures.extend(taken.into_iter().map(|one| (one.address, one.pixels)))
    }
    Showing::Edge { .. } => {}
  }

  draw(surface, wearing, &showing, services.text())?;

  let Ok(()) = waiting.mark("pictured").run(services.timing());
  let Ok(()) = waiting.finish().run(services.timing());

  Ok(showing)
}

fn draw(
  surface: &mut Surface,
  wearing: &Wearing,
  showing: &Showing,
  measure: &impl Measure,
) -> Result<(), SurfaceError> {
  let shapes = match showing {
    Showing::Edge { .. } => Vec::new(),
    Showing::Open {
      laid,
      front,
      touch,
      choosing,
      pictures,
    } => {
      let Ok(by_the_pad) = held_by_the_pad(laid, choosing);
      let Ok(chosen) = chosen_window(laid, choosing);
      let (held, landing) = match touch {
        Touch::Dragging(held, _) => {
          let Ok(landing) = console_overview::landing(laid, held);

          (Some(held), landing)
        }
        Touch::Lifted | Touch::Pressed { .. } | Touch::Resizing { .. } => {
          (by_the_pad.as_ref(), None)
        }
      };
      let drawn = Scene {
        overview: laid,
        front: *front,
        held,
        landing,
        chosen: chosen.as_deref(),
        pictures,
        wearing,
      };
      let Ok(shapes) = render(&drawn, measure);

      shapes
    }
  };

  paint(surface, &shapes)
}

fn paint(
  surface: &mut Surface,
  shapes: &[console_core_shapes::Shape],
) -> Result<(), SurfaceError> {
  let points = match surface.logical() {
    Ok(Some(points)) => points,
    Ok(None) => return Ok(()),
  };

  surface.perform(Surface::redraw(|pixels, device, _scale| {
    match console_draw_painting::onto(pixels, Frame { device, points }, shapes) {
      Ok(()) => {}
      Err(why) => eprintln!("console-overview: {why}"),
    }

    Ok(())
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn one_swipe_up_opens_the_overview_once_however_many_moves_it_arrives_in() {
    let mut showing = Showing::Edge { from: None };
    let pointer = vec![
      PointerEvent::Down { at: (500.0, 790.0) },
      PointerEvent::Moved { at: (500.0, 600.0) },
      PointerEvent::Moved { at: (500.0, 500.0) },
      PointerEvent::Moved { at: (500.0, 400.0) },
    ];
    let Ok(nexts) = stepped(&mut showing, None, pointer, std::iter::empty());
    let opened: Vec<&str> = nexts
      .iter()
      .filter(|next| matches!(next, Next::Open))
      .map(|_| "open")
      .collect();

    assert_eq!(
      opened,
      ["open"],
      "every open hides the overview and shows it again, so a second one is a flicker"
    );
  }

  #[test]
  fn moves_that_arrive_together_are_drawn_once() {
    let Ok(laid) = console_overview::overview(
      &[],
      Size {
        width: 1000,
        height: 1600,
      },
    );
    let mut showing = Showing::Open {
      laid: Box::new(laid),
      front: None,
      touch: Touch::Lifted,
      choosing: Box::new(Choosing::Untouched),
      pictures: BTreeMap::new(),
    };
    let keys = [Key::Right, Key::Left, Key::Right, Key::Left];
    let Ok(after) = stepped(&mut showing, None, Vec::new(), keys.into_iter());
    let drawn: Vec<&str> = after
      .iter()
      .filter(|next| matches!(next, Next::Redraw))
      .map(|_| "drawn")
      .collect();

    assert_eq!(
      drawn,
      ["drawn"],
      "every redraw paints the same last state, and a paint slower than the moves arriving falls further behind with each one"
    );
  }
}
