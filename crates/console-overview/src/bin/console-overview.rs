use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use console_core_places::Locations;
use console_core_time::Duration;
use console_operating_system::{Effect, run_shared, unix_datagram};
use console_palette::worn;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_compositor::workspace_snapshot::{self, QueryPlan, Snapshot};
use console_compositor::{DispatchResult, Script, socket::Connection};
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
  Activation, Activity, Anchor, CachedFrame, Closed, Keyboard, KeyboardEvent, Keysym, Margin,
  PointerEvent, Room, Surface, SurfaceError, Under, Wanted,
};
use console_events_client::ipc::{Client, ConnectionService, Reply, Request, Trace, Workspace};
use console_onscreen::{OVERVIEW, OVERVIEW_EDGE};
use console_overview::{
  Choosing, Chose, Divider, Dragged, EDGE, Hit, Key, Measure, Overview, Painting, PlaceId, Scene,
  Stroke, Wandered, activate, carried, chose, chosen_window, compose, dropped, held_by_the_pad,
  hit, overview, places, resized,
};
use console_response_times::{Wait, Waiting};

#[path = "console-overview/host.rs"]
mod host;
#[path = "console-overview/motion.rs"]
mod motion;
#[path = "console-overview/previews.rs"]
mod previews;
#[path = "console-overview/workspaces.rs"]
mod workspaces;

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

type Opening = CachedFrame<(Overview, Option<PlaceId>)>;

struct Session {
  told: Option<UnixDatagram>,
  previews: Option<previews::Previews>,
  workspaces: Option<workspaces::Workspaces>,
  opening: Option<Opening>,
  motion: Option<motion::Motion>,
}

enum Touch {
  Lifted,
  Pressed { stroke: Stroke, on: Hit },
  Dragging(Dragged),
  Resizing { divider: Divider, stroke: Stroke },
}

enum Next {
  Stay,
  Open(Keyboard),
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
  let Ok(code) = launch::<LocalHost>(&words).provide_default().run(&mut ());

  code
}

#[must_use = "this effect does nothing until it is run"]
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

  let mut surface = match Surface::connect().run(services.surfaces()) {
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
  let previews = match previews::Previews::start(*wearing) {
    Ok(worker) => Some(worker),
    Err(fault) => {
      console_core_logging::warn!("starting overview previews: {fault}");
      None
    }
  };
  let Ok(native) = services.compositor().native_control();
  let workspaces = match native {
    Some(control) => match workspaces::Workspaces::start(&control) {
      Ok(watch) => Some(watch),
      Err(fault) => {
        console_core_logging::debug!("overview workspace subscription: {fault}");
        None
      }
    },
    None => None,
  };
  let mut session = Session {
    workspaces,
    told,
    previews,
    opening: None,
    motion: None,
  };

  let ran = console_core_iteration::iterate(
    (surface, showing, services, &mut session),
    |(board, current, host, state)| {
      let Ok(next) = turned(board, wearing, state, current, host);

      Ok(match next {
        Step::Again(after) => Step::Again((board, after, host, state)),
        Step::Halt(result) => Step::Halt(result),
      })
    },
  );

  match ran {
    Ok(ended) => ended,
    Err(_endless) => Err(SurfaceError::Hung),
  }
}

type Turned = Step<Showing, Result<(), SurfaceError>>;

fn wait(
  surface: &mut Surface,
  signals: [Option<BorrowedFd<'_>>; 3],
) -> Result<Activity, SurfaceError> {
  match signals {
    [Some(a), Some(b), Some(c)] => surface.perform(Surface::wait_with_activity(&[a, b, c], None)),
    [Some(a), Some(b), None] | [Some(a), None, Some(b)] | [None, Some(a), Some(b)] => {
      surface.perform(Surface::wait_with_activity(&[a, b], None))
    }
    [Some(one), None, None] | [None, Some(one), None] | [None, None, Some(one)] => {
      surface.perform(Surface::wait_with_activity(&[one], None))
    }
    [None, None, None] => surface.perform(Surface::wait_with_activity(&[], None)),
  }
}

fn turned(
  surface: &mut Surface,
  wearing: &Wearing,
  session: &mut Session,
  mut showing: Showing,
  services: &mut impl Services,
) -> Result<Turned, Never> {
  let subscription = match &showing {
    Showing::Edge { .. } => session
      .workspaces
      .as_ref()
      .map(|watch| watch.changes.as_fd()),
    Showing::Open { .. } => None,
  };
  let signals = session.told.as_ref().map(AsFd::as_fd);
  let previews = session.previews.as_ref().map(|worker| worker.wake.as_fd());
  let activity = match wait(surface, [signals, subscription, previews]) {
    Ok(wake) => wake,
    Err(fault) => return Ok(Step::Halt(Err(fault))),
  };

  match surface.closed() {
    Ok(Closed::Yes) => return Ok(Step::Halt(Err(SurfaceError::Hung))),
    Ok(Closed::No) => {}
  }

  let Ok(asked) = turned_asked(session, activity);
  let Ok(pointer) = surface.pointer_events();
  let Ok(keys) = surface.keyboard_events();
  let Ok(shown) = turned_shown(&showing, asked);
  let pressed = keys.into_iter().flat_map(|KeyboardEvent::Down { key }| {
    let Ok(pressed) = key_of(key);

    pressed
  });

  let Ok(mut nexts) = stepped(&mut showing, shown, pointer, pressed);

  let preview = match activity {
    Activity::Host => None,
    Activity::Descriptor(_) | Activity::General => {
      match (&showing, nexts.as_slice(), &mut session.workspaces) {
        (Showing::Edge { .. }, [], Some(watch)) => match watch.update() {
          Ok(()) => {}
          Err(fault) => {
            console_core_logging::debug!("overview workspace subscription ended: {fault}");
            session.workspaces = None;
          }
        },
        (Showing::Open { .. }, _, _) | (_, [_, ..], _) | (_, _, None) => {}
      }

      let Ok(frame) = session.receive(&mut showing, surface);
      frame
    }
  };

  match (nexts.as_slice(), preview) {
    ([], Some(frame)) => match surface.perform(Surface::present_prepared(&frame)) {
      Ok(console_draw_surface::Visible::Yes) => {}
      Ok(console_draw_surface::Visible::NotYet) => nexts.push(Next::Redraw),
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    },
    ([_, ..], _) | (_, None) => {}
  }

  for next in nexts {
    showing = match carry_out(surface, wearing, showing, next, session, services) {
      Ok(after) => after,
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    };
  }

  Ok(Step::Again(showing))
}

fn turned_asked(session: &mut Session, activity: Activity) -> Result<Command, Never> {
  match activity {
    Activity::Host => Ok(Command::None),
    Activity::Descriptor(_) | Activity::General => heard(session.told.as_ref()),
  }
}

fn turned_shown(showing: &Showing, asked: Command) -> Result<Option<Next>, Never> {
  Ok(match (asked, showing) {
    (Command::Show, Showing::Edge { .. }) => Some(Next::Open(Keyboard::Takes)),
    (Command::Show, Showing::Open { .. }) | (Command::None, _) => None,
  })
}

impl Session {
  fn receive(
    &mut self,
    showing: &mut Showing,
    surface: &Surface,
  ) -> Result<Option<console_draw_surface::standing::PreparedFrame>, Never> {
    let worker = match &mut self.previews {
      Some(worker) => worker,
      None => return Ok(None),
    };

    match worker.receive(showing, surface) {
      Ok(ready) => Ok(ready),
      Err(console_concurrency::WorkerStopped) => {
        self.previews = None;
        console_core_logging::warn!("overview preview worker stopped");
        Ok(None)
      }
    }
  }
}

fn stepped(
  showing: &mut Showing,
  shown: Option<Next>,
  pointer: Vec<PointerEvent>,
  pressed: impl Iterator<Item = Key>,
) -> Result<Vec<Next>, Never> {
  let mut nexts: Vec<Next> = shown.into_iter().collect();
  let mut repaint = None;

  for event in pointer {
    let Ok(next) = step(showing, event);
    let Ok(()) = queue(next, &mut nexts, &mut repaint);
  }

  for key in pressed {
    let Ok(next) = step_key(showing, key);
    let Ok(()) = queue(next, &mut nexts, &mut repaint);
  }

  match nexts.as_slice() {
    [] => nexts.extend(repaint),
    [_, ..] => {}
  }

  Ok(nexts)
}

#[doc = "Opening, closing and applying a command already paint the final state."]
fn queue(next: Next, commands: &mut Vec<Next>, repaint: &mut Option<Next>) -> Result<(), Never> {
  match next {
    Next::Stay => {}
    Next::Redraw => *repaint = Some(Next::Redraw),
    Next::Open(_) => match commands.as_slice() {
      [] => commands.push(next),
      [_, ..] => {}
    },
    Next::Ask(_) | Next::AskAndPutAway(_) | Next::PutAway => commands.push(next),
  }

  Ok(())
}

fn step_key(showing: &mut Showing, key: Key) -> Result<Next, Never> {
  let (laid, choosing) = match showing {
    Showing::Open { laid, choosing, .. } => (laid, choosing),
    Showing::Edge { .. } => return Ok(Next::Stay),
  };

  let Ok((after, did)) = chose(laid, choosing, key);

  **choosing = after;

  step_key_with_did(did)
}

fn step_key_with_did(did: Chose) -> Result<Next, Never> {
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
  session: &mut Session,
  services: &mut impl Services,
) -> Result<Showing, SurfaceError> {
  match &next {
    Next::Stay | Next::Redraw => {}
    Next::Ask(_) | Next::PutAway | Next::Open(_) | Next::AskAndPutAway(_) => {
      session.motion = None;
    }
  }

  match next {
    Next::Stay => Ok(showing),
    Next::Open(keyboard) => {
      let mut opened = open(surface, wearing, services, keyboard, session)?;

      match &mut session.previews {
        Some(worker) => {
          let Ok(()) = worker.opened(&mut opened, surface);
        }
        None => {}
      }

      Ok(opened)
    }
    Next::PutAway => edge(surface),
    Next::Redraw => {
      draw(
        surface,
        wearing,
        &showing,
        services.text(),
        &mut session.motion,
      )?;

      Ok(showing)
    }
    Next::Ask(lua) => {
      let Ok(()) = ask(&lua, services.compositor());

      refreshed(surface, wearing, showing, services, session)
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
  session: &mut Session,
) -> Result<Showing, SurfaceError> {
  let room = match surface.logical() {
    Ok(Some(room)) => room,
    Ok(None) => return Ok(showing),
  };

  let Ok(again) = looked(room, snapshot(Observation::Read, services));

  let mut showing_2 = match (showing, again) {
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

  draw(
    surface,
    wearing,
    &showing_2,
    services.text(),
    &mut session.motion,
  )?;
  let Ok(()) = refreshed_showing(surface, session, &mut showing_2);

  Ok(showing_2)
}

fn refreshed_showing(
  surface: &mut Surface,
  session: &mut Session,
  showing_2: &mut Showing,
) -> core::result::Result<(), Never> {
  let missing = match showing_2 {
    Showing::Open { pictures, .. } => pictures.is_empty(),
    Showing::Edge { .. } => false,
  };

  match session.previews.as_mut().reject(|_| !missing) {
    Some(worker) => {
      let Ok(()) = worker.opened(showing_2, surface);
    }
    None => {}
  }

  Ok(())
}

fn step(showing: &mut Showing, event: PointerEvent) -> Result<Next, Never> {
  match showing {
    Showing::Edge { from } => step_edge(from, event),
    Showing::Open { laid, touch, .. } => step_open(laid, touch, event),
  }
}

#[doc = "An edge swipe requests the keyboard on demand so a drop can focus another tile."]
fn step_edge(from: &mut Option<Point<f64>>, event: PointerEvent) -> Result<Next, Never> {
  Ok(match (&from, event) {
    (_, PointerEvent::Down { at }) => {
      *from = Some(Point { x: at.0, y: at.1 });

      Next::Stay
    }
    (Some(start), PointerEvent::Moved { at }) => {
      let Ok(direction) = swipe((start.x, start.y), at, EDGE_SWIPE);

      {
        let Ok(selected_direction) = step_edge_direction(from, direction);
        selected_direction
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

fn step_edge_direction(
  from: &mut Option<Point<f64>>,
  direction: Option<Swipe>,
) -> Result<Next, Never> {
  Ok(match direction {
    Some(Swipe::Up) => {
      *from = None;

      Next::Open(Keyboard::OnDemand)
    }
    Some(Swipe::Down | Swipe::Left | Swipe::Right) | None => Next::Stay,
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
      let Ok(moved) = pressed_moved(stroke, on, Point { x: at.0, y: at.1 });

      moved
    }
    (Touch::Pressed { on, .. }, PointerEvent::Up) => {
      let Ok(went) = tapped(&on);

      (Touch::Lifted, went)
    }
    (Touch::Dragging(mut held), PointerEvent::Moved { at }) => {
      held.stroke.at = Point { x: at.0, y: at.1 };

      (Touch::Dragging(held), Next::Redraw)
    }
    (Touch::Dragging(held), PointerEvent::Up | PointerEvent::Left) => {
      let Ok(landed) = dropped(laid, &held.address, held.stroke.at);
      let Ok(asked) = carried(&held.address, landed);

      (Touch::Lifted, asked.map_or(Next::Redraw, Next::Ask))
    }
    (Touch::Dragging(..), PointerEvent::Cancelled) => (Touch::Lifted, Next::Redraw),
    (
      Touch::Resizing {
        divider,
        mut stroke,
      },
      PointerEvent::Moved { at },
    ) => {
      stroke.at = Point { x: at.0, y: at.1 };
      (Touch::Resizing { divider, stroke }, Next::Redraw)
    }
    (Touch::Resizing { divider, stroke }, PointerEvent::Up) => {
      let Ok(script) = resized(laid, &divider, stroke);
      (Touch::Lifted, Next::Ask(script))
    }
    (Touch::Resizing { .. }, PointerEvent::Cancelled | PointerEvent::Left) => {
      (Touch::Lifted, Next::Redraw)
    }
    (
      Touch::Lifted | Touch::Pressed { .. },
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

fn pressed_moved(stroke: Stroke, on: Hit, at: Point<f64>) -> Result<(Touch, Next), Never> {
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
    (Wandered::Yes, Hit::Tile { address, frame, .. }) => (
      Touch::Dragging(Dragged {
        address,
        frame,
        stroke: stroke_2,
      }),
      Next::Redraw,
    ),
    (Wandered::Yes, Hit::Divider(divider)) => (
      Touch::Resizing {
        divider,
        stroke: stroke_2,
      },
      Next::Redraw,
    ),
    (Wandered::Yes, Hit::Card(_) | Hit::Close | Hit::None) => {
      let Ok(touch_next) = pressed_moved_swipe(swipe);
      touch_next
    }
  })
}

fn pressed_moved_swipe(swipe: Option<Swipe>) -> Result<(Touch, Next), Never> {
  Ok(match swipe {
    Some(Swipe::Down) => (Touch::Lifted, Next::PutAway),
    Some(Swipe::Up | Swipe::Left | Swipe::Right) | None => (Touch::Lifted, Next::Stay),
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
  let mut client = match Client::session(Trace::Disabled).run(relay) {
    Ok(client) => client,
    Err(_relay_unavailable) => return Ok(None),
  };
  let request = Request::GetWorkspace { max_age_ms: 2_000 };

  Ok(
    match Client::call(request, Duration::from_millis(35)).run(&mut client) {
      Ok(Reply::Workspace(Workspace::Fresh { snapshot, .. })) => Some(snapshot),
      Ok(Reply::Workspace(Workspace::Stale) | Reply::Pong | Reply::Failure(_)) => None,
      Err(_no_snapshot_before_the_deadline) => None,
    },
  )
}

fn snapshot(
  observation: Observation,
  services: &mut impl Services,
) -> Result<Snapshot, workspace_snapshot::Error> {
  let Ok(native) = services.compositor().native_control();

  match (observation, native) {
    (Observation::Recent, None) => {
      let Ok(recent) = recent_snapshot(services.relay());

      match recent {
        Some(snapshot) => Ok(snapshot),
        None => direct_snapshot(services.compositor()),
      }
    }
    (Observation::Read, _) | (Observation::Recent, Some(_)) => {
      direct_snapshot(services.compositor())
    }
  }
}

fn looked(
  room: Size<u32>,
  snapshot: Result<Snapshot, workspace_snapshot::Error>,
) -> Result<Option<(Overview, Option<PlaceId>)>, Never> {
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

fn overlay(keyboard: Keyboard) -> Result<Wanted, Never> {
  Ok(Wanted {
    namespace: OVERVIEW.to_string(),
    anchor: Anchor::Whole,
    size: Size {
      width: 0,
      height: 0,
    },
    margin: Margin::default(),
    keyboard,
    room: Room::Over,
    under: Under::None,
  })
}

fn edge(surface: &mut Surface) -> Result<Showing, SurfaceError> {
  let Ok(wanted) = Wanted::edge(OVERVIEW_EDGE, Anchor::Bottom, EDGE, Under::Anything);
  let Ok(panel) = overlay(Keyboard::OnDemand);
  surface.perform(Surface::show_edge(&wanted, panel))?;

  paint(surface, &Painting::default())?;

  Ok(Showing::Edge { from: None })
}

fn open(
  surface: &mut Surface,
  wearing: &Wearing,
  services: &mut impl Services,
  keyboard: Keyboard,
  session: &mut Session,
) -> Result<Showing, SurfaceError> {
  let Ok(mut waiting) = Waiting::here(Wait {
    who: OVERVIEW,
    what: "opening",
  })
  .run(services.timing());
  let Ok(cached) = open_cached(session);
  let Ok(wanted) = overlay(keyboard);
  surface.perform(Surface::request_replacement(&wanted))?;

  let observed = match cached {
    Some(observed) => Ok(observed),
    None => snapshot(Observation::Recent, services),
  };
  let Ok(()) = waiting.mark("compositor").run(services.timing());
  surface.perform(Surface::configured())?;
  let Ok(()) = waiting.mark("surface").run(services.timing());

  let room = match surface.logical() {
    Ok(Some(room)) => room,
    Ok(None) => return edge(surface),
  };

  let Ok(seen) = looked(room, observed);

  let (laid, front) = match seen {
    Some(seen_2) => seen_2,
    None => return edge(surface),
  };
  let Ok(()) = waiting.mark("layout").run(services.timing());
  let windows = laid
    .cards
    .iter()
    .flat_map(|card| card.tiles.iter())
    .fold(0_u64, |many, _| many.within_limits_add(1));
  let Ok(()) = waiting.counted("windows", windows);
  let key = (laid.clone(), front);
  let pictures = BTreeMap::new();
  let scene = Scene {
    overview: &laid,
    front,
    pictures: &pictures,
    wearing,
    held: None,
    landing: None,
    resizing: None,
    chosen: None,
  };

  surface.perform(CachedFrame::draw(
    &mut session.opening,
    key,
    |pixels, device, points| {
      let Ok(shapes) = compose(&scene, services.text());

      match shapes.paint(pixels, Frame { device, points }, Point::default()) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("console-overview: {fault}"),
      }

      Ok(())
    },
  ))?;
  let Ok(()) = waiting.mark("drawn").run(services.timing());
  let Ok(()) = waiting.finish().run(services.timing());

  let showing = Showing::Open {
    laid: Box::new(laid),
    front,
    touch: Touch::Lifted,
    choosing: Box::new(Choosing::Untouched),
    pictures,
  };

  Ok(showing)
}

fn open_cached(session: &mut Session) -> core::result::Result<Option<Snapshot>, Never> {
  Ok(match &mut session.workspaces {
    Some(watch) => {
      let Ok(observed) = watch.take();
      observed
    }
    None => None,
  })
}

fn draw(
  surface: &mut Surface,
  wearing: &Wearing,
  showing: &Showing,
  measure: &impl Measure,
  motion: &mut Option<motion::Motion>,
) -> Result<(), SurfaceError> {
  let (laid, front, pictures, touch, choosing) = match showing {
    Showing::Open {
      laid,
      touch,
      front,
      pictures,
      choosing,
    } => (laid, *front, pictures, touch, choosing),
    Showing::Edge { .. } => {
      *motion = None;
      return paint(surface, &Painting::default());
    }
  };
  let Ok(by_the_pad) = held_by_the_pad(laid, choosing);
  let Ok(chosen) = chosen_window(laid, choosing);
  let (held, landing, resizing) = match touch {
    Touch::Dragging(held) => {
      let Ok(target) = console_overview::landing(laid, held);
      (Some(held), target, None)
    }
    Touch::Resizing { divider, stroke } => (None, None, Some((divider, *stroke))),
    Touch::Lifted | Touch::Pressed { .. } => (by_the_pad.as_ref(), None, None),
  };
  let scene = Scene {
    overview: laid,
    front,
    pictures,
    wearing,
    chosen: chosen.as_deref(),
    resizing,
    held,
    landing,
  };

  match touch {
    Touch::Dragging(_) | Touch::Resizing { .. } => {
      let shown = motion::draw(surface, motion, &scene, measure)?;

      match shown {
        console_draw_surface::Visible::Yes => return Ok(()),
        console_draw_surface::Visible::NotYet => {}
      }
    }
    Touch::Lifted | Touch::Pressed { .. } => {}
  }

  *motion = None;
  let Ok(shapes) = compose(&scene, measure);
  paint(surface, &shapes)
}

fn paint(surface: &mut Surface, shapes: &Painting<'_>) -> Result<(), SurfaceError> {
  let points = match surface.logical() {
    Ok(Some(points)) => points,
    Ok(None) => return Ok(()),
  };

  surface.perform(Surface::replace_without_layer(|pixels, device, _scale| {
    match shapes.paint(pixels, Frame { device, points }, Point::default()) {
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
      .reject(|next| !matches!(next, Next::Open(Keyboard::OnDemand)))
      .map(|_| "open")
      .collect();

    assert_eq!(
      opened,
      ["open"],
      "every open hides the overview and shows it again, so a second one is a flicker"
    );
  }

  #[test]
  fn dragging_a_divider_only_commits_on_release() {
    let Ok(laid) = overview(
      &[],
      Size {
        width: 1280,
        height: 800,
      },
    );
    let divider = Divider {
      window: "first".to_string(),
      axis: console_overview::Axis::Height,
      band: laid.close,
    };
    let start = || Touch::Pressed {
      on: Hit::Divider(divider.clone()),
      stroke: Stroke {
        from: Point { x: 50.0, y: 50.0 },
        at: Point { x: 50.0, y: 50.0 },
      },
    };
    let mut touch = start();

    for at in [(52.0, 80.0), (54.0, 90.0)] {
      let Ok(motion) = step_open(&laid, &mut touch, PointerEvent::Moved { at });
      assert!(matches!(motion, Next::Redraw));
    }

    let Ok(cancelled) = step_open(&laid, &mut touch, PointerEvent::Cancelled);
    assert!(matches!(cancelled, Next::Redraw));
    assert!(matches!(touch, Touch::Lifted));

    let mut again = start();
    let Ok(motion) = step_open(&laid, &mut again, PointerEvent::Moved { at: (54.0, 90.0) });
    assert!(matches!(motion, Next::Redraw));
    let Ok(released) = step_open(&laid, &mut again, PointerEvent::Up);
    assert!(matches!(released, Next::Ask(_)));
    assert!(matches!(again, Touch::Lifted));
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
      .reject(|next| !matches!(next, Next::Redraw))
      .map(|_| "drawn")
      .collect();

    assert_eq!(
      drawn,
      ["drawn"],
      "every redraw paints the same last state, and a paint slower than the moves arriving falls further behind with each one"
    );
  }
}
