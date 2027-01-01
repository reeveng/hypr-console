use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_device_locations::Locations;
use console_device_palette::worn;
use console_operating_system::{Effect, run_shared, unix_datagram};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_application_overview::{
  Choosing, Divider, Dragged, EDGE, Hit, Measure, Overview, Painting, PlaceId, Scene, Stroke,
  chosen_window, compose, held_by_the_pad, overview, places,
};
use console_compositor::workspace_snapshot;
use console_compositor::{DispatchResult, Script};
use console_core_arguments::{Operands, Presence, read};
use console_core_color::palette::Wearing;
use console_core_geometry::{Point, Size};
use console_core_iteration::Step;
use console_core_never::Never;
use console_device_events_client::ipc::{
  DesktopState, DesktopUpdate, current_desktop, recover_desktop,
};
use console_device_internal_programs::OVERVIEW_SHOW;
use console_device_visibility::{OVERVIEW, OVERVIEW_EDGE};
use console_operating_system_atomic_writes::filesystem;
use console_panel_user_interface::ui::painting::Frame;
use console_panel_user_interface::ui::shapes::Pixels;
use console_panel_user_interface::ui::surface::{
  Activity, Anchor, CachedFrame, Closed, Keyboard, Margin, Room, Surface, SurfaceError, Under,
  Wanted,
};
use console_program_response_times::{Wait, Waiting};

#[path = "console-overview/host.rs"]
mod host;
#[path = "console-overview/input.rs"]
mod input;
use input::stepped;
#[path = "console-overview/motion.rs"]
mod motion;
#[path = "console-overview/previews.rs"]
mod previews;
#[path = "console-overview/workspaces.rs"]
mod workspaces;

use host::{LocalHost, Services};

enum Showing {
  Edge {
    swipe: console_core_pointer::EdgeSwipe,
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
  keys: console_input_configuration::panel::Keys,
  told: Option<UnixDatagram>,
  previews: Option<previews::Previews>,
  workspaces: Option<workspaces::Workspaces>,
  opening: Option<Opening>,
  motion: Option<motion::Motion>,
}

#[derive(Default)]
enum Touch {
  #[default]
  Lifted,
  Pressed {
    stroke: Stroke,
    on: Hit,
  },
  Dragging(Dragged),
  Resizing {
    divider: Divider,
    stroke: Stroke,
  },
}

enum Next {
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
    Presence::Present => show(services),
    Presence::Absent => start(services),
  }
}

fn start(services: &mut impl Services) -> Result<ExitCode, Never> {
  let wearing = match worn().run(services.palette()) {
    Ok(wearing) => wearing,
    Err(why) => {
      eprintln!("console-overview: no palette: {why}");

      return Ok(ExitCode::FAILURE);
    }
  };

  connect(&wearing, services)
}

fn connect(wearing: &Wearing, services: &mut impl Services) -> Result<ExitCode, Never> {
  let mut surface = match Surface::connect().run(services.surfaces()) {
    Ok(surface) => surface,
    Err(why) => {
      eprintln!("console-overview: {why}");

      return Ok(ExitCode::FAILURE);
    }
  };

  Ok(match run(&mut surface, wearing, services) {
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
  let Ok(runtime) = console_device_locations::application_runtime().run(places);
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

  Ok(match bind_control(&at, services) {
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

fn bind_control(at: &Path, services: &mut impl Services) -> std::io::Result<UnixDatagram> {
  clear_socket(at, services.files())?;
  let socket = unix_datagram::bind(at).run(services.sockets())?;
  run_shared(unix_datagram::nonblocking(), &socket)?;
  Ok(socket)
}

fn clear_socket(at: &Path, files: &mut impl filesystem::FileSystem) -> std::io::Result<()> {
  match filesystem::remove_file(at).run(files) {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

fn heard(told: Option<&UnixDatagram>) -> Result<Command, Never> {
  let socket = match told {
    Some(socket) => socket,
    None => return Ok(Command::None),
  };
  read_commands(socket)
}

fn read_commands(socket: &UnixDatagram) -> Result<Command, Never> {
  let mut asked = Command::None;

  for _message in 0..DATAGRAMS_PER_TURN {
    let Ok(received) = receive_command(socket);

    match received {
      Step::Again(Some(command)) => asked = command,
      Step::Again(None) => {}
      Step::Halt(()) => break,
    }
  }

  Ok(asked)
}

fn receive_command(socket: &UnixDatagram) -> Result<Step<Option<Command>, ()>, Never> {
  let mut buffer = [0_u8; 16];
  let fault = match run_shared(unix_datagram::receive(&mut buffer), socket) {
    Ok(got) => {
      let Ok(end) = console_core_number_conversion::index(got);
      let requested = buffer.get(..end) == Some(SHOW.as_bytes());
      return Ok(Step::Again(requested.then_some(Command::Show)));
    }
    Err(fault) => fault,
  };

  receive_failure(fault)
}

fn receive_failure(fault: std::io::Error) -> Result<Step<Option<Command>, ()>, Never> {
  use std::io::ErrorKind;
  let kind = fault.kind();

  match kind.cmp(&ErrorKind::Interrupted) {
    Ordering::Equal => return Ok(Step::Again(None)),
    Ordering::Less | Ordering::Greater => {}
  }

  Ok(match kind.cmp(&ErrorKind::WouldBlock) {
    Ordering::Equal => Step::Halt(()),
    Ordering::Less | Ordering::Greater => {
      eprintln!("console-overview: the show socket could not be read: {fault}");
      Step::Halt(())
    }
  })
}

fn run(
  surface: &mut Surface,
  wearing: &Wearing,
  services: &mut impl Services,
) -> Result<(), SurfaceError> {
  let Ok(told) = listen(services);
  let showing = edge(surface)?;
  let Ok(keys) = services.shortcuts(OVERVIEW);
  let Ok(previews) = start_previews(*wearing);
  let Ok(workspaces) = watch_workspaces(services);
  let mut session = Session {
    keys,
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

fn start_previews(wearing: Wearing) -> Result<Option<previews::Previews>, Never> {
  Ok(match previews::Previews::start(wearing) {
    Ok(worker) => Some(worker),
    Err(fault) => {
      console_core_logging::warn!("starting overview previews: {fault}");
      None
    }
  })
}

fn watch_workspaces(
  services: &mut impl Services,
) -> Result<Option<workspaces::Workspaces>, Never> {
  Ok(match workspaces::Workspaces::start(services.relay()) {
    Ok(watch) => Some(watch),
    Err(fault) => {
      console_core_logging::debug!("overview workspace subscription: {fault}");
      None
    }
  })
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
  showing: Showing,
  services: &mut impl Services,
) -> Result<Turned, Never> {
  Ok(
    match advance(surface, wearing, session, showing, services) {
      Ok(after) => Step::Again(after),
      Err(fault) => Step::Halt(Err(fault)),
    },
  )
}

fn advance(
  surface: &mut Surface,
  wearing: &Wearing,
  session: &mut Session,
  mut showing: Showing,
  services: &mut impl Services,
) -> Result<Showing, SurfaceError> {
  let activity = wait_for_input(surface, session, &showing)?;
  let Ok(mut nexts) = commands(surface, session, &mut showing, activity);
  present_preview(surface, session, &mut showing, activity, &mut nexts)?;

  if matches!(
    (&showing, nexts.as_slice()),
    (
      Showing::Open {
        touch: Touch::Lifted,
        ..
      },
      []
    )
  ) {
    let Ok(update) = open_cached(session);
    if let Some(snapshot) = update {
      return refreshed(surface, wearing, showing, services, session, Ok(snapshot));
    }
  }

  for next in nexts {
    let after = carry_out((surface, wearing), showing, next, session, services)?;
    showing = after;
  }

  Ok(showing)
}

fn wait_for_input(
  surface: &mut Surface,
  session: &Session,
  showing: &Showing,
) -> Result<Activity, SurfaceError> {
  let subscription = match showing {
    Showing::Open {
      touch: Touch::Lifted,
      ..
    } => session.workspaces.as_ref().and_then(|watch| {
      let Ok(wake) = watch.wake();
      wake.map(AsFd::as_fd)
    }),
    Showing::Open { .. } | Showing::Edge { .. } => None,
  };
  let signals = session.told.as_ref().map(AsFd::as_fd);
  let previews = session.previews.as_ref().map(|worker| worker.wake.as_fd());
  let activity = wait(surface, [signals, subscription, previews])?;

  match surface.closed() {
    Ok(Closed::Yes) => return Err(SurfaceError::Hung),
    Ok(Closed::No) => {}
  }

  Ok(activity)
}

fn commands(
  surface: &mut Surface,
  session: &mut Session,
  showing: &mut Showing,
  activity: Activity,
) -> Result<Vec<Next>, Never> {
  let Ok(asked) = turned_asked(session, activity);
  let Ok(pointer) = surface.pointer_events();
  let Ok(keys) = surface.physical_key_presses();
  let pressed = keys.into_iter().flat_map(|press| {
    let Ok(pressed) = input::key(&session.keys, press);

    pressed
  });

  stepped(showing, asked, pointer, pressed)
}

fn present_preview(
  surface: &mut Surface,
  session: &mut Session,
  showing: &mut Showing,
  activity: Activity,
  nexts: &mut Vec<Next>,
) -> Result<(), SurfaceError> {
  match activity {
    Activity::Host => return Ok(()),
    Activity::Descriptor(_) | Activity::General => {}
  }

  let Ok(preview) = session.receive(showing, surface);

  match (nexts.as_slice(), preview) {
    ([], Some(frame)) => present_frame(surface, frame, nexts),
    ([_, ..], _) | (_, None) => Ok(()),
  }
}

fn present_frame(
  surface: &mut Surface,
  frame: console_panel_user_interface::ui::surface::standing::PreparedFrame,
  nexts: &mut Vec<Next>,
) -> Result<(), SurfaceError> {
  let visible = surface.perform(Surface::present_prepared(&frame))?;

  match visible {
    console_panel_user_interface::ui::surface::Visible::Yes => {}
    console_panel_user_interface::ui::surface::Visible::NotYet => nexts.push(Next::Redraw),
  }

  Ok(())
}

fn turned_asked(session: &mut Session, activity: Activity) -> Result<Command, Never> {
  match activity {
    Activity::Host => Ok(Command::None),
    Activity::Descriptor(_) | Activity::General => heard(session.told.as_ref()),
  }
}

impl Session {
  fn receive(
    &mut self,
    showing: &mut Showing,
    surface: &Surface,
  ) -> Result<Option<console_panel_user_interface::ui::surface::standing::PreparedFrame>, Never>
  {
    let worker = match &mut self.previews {
      Some(worker) => worker,
      None => return Ok(None),
    };

    match worker.receive(showing, surface) {
      Ok(ready) => Ok(ready),
      Err(console_operating_system_workers::WorkerStopped) => {
        self.previews = None;
        console_core_logging::warn!("overview preview worker stopped");
        Ok(None)
      }
    }
  }
}

fn carry_out(
  (surface, wearing): (&mut Surface, &Wearing),
  showing: Showing,
  next: Next,
  session: &mut Session,
  services: &mut impl Services,
) -> Result<Showing, SurfaceError> {
  match next {
    Next::Redraw => redraw(surface, wearing, showing, services, session),
    Next::Open(keyboard) => open_with_previews(surface, wearing, services, keyboard, session),
    Next::PutAway => {
      session.motion = None;
      edge(surface)
    }
    Next::Ask(lua) => {
      session.motion = None;
      let Ok(()) = ask(&lua, services.compositor());
      match &mut session.workspaces {
        Some(watch) => match watch.take() {
          Ok(Some(DesktopUpdate::Fresh(observation))) => refreshed(
            surface,
            wearing,
            showing,
            services,
            session,
            Ok(observation.state),
          ),
          Ok(None) => redraw(surface, wearing, showing, services, session),
          Ok(Some(DesktopUpdate::Stale)) => {
            recover_layout(surface, wearing, showing, services, session)
          }
        },
        None => recover_layout(surface, wearing, showing, services, session),
      }
    }
    Next::AskAndPutAway(lua) => {
      session.motion = None;
      edge_and_ask(surface, services, &lua)
    }
  }
}

fn edge_and_ask(
  surface: &mut Surface,
  services: &mut impl Services,
  script: &Script,
) -> Result<Showing, SurfaceError> {
  let put_away = edge(surface)?;
  let Ok(()) = ask(script, services.compositor());
  Ok(put_away)
}

fn redraw(
  surface: &mut Surface,
  wearing: &Wearing,
  showing: Showing,
  services: &impl Services,
  session: &mut Session,
) -> Result<Showing, SurfaceError> {
  draw(
    surface,
    wearing,
    &showing,
    services.text(),
    &mut session.motion,
  )?;
  Ok(showing)
}

fn open_with_previews(
  surface: &mut Surface,
  wearing: &Wearing,
  services: &mut impl Services,
  keyboard: Keyboard,
  session: &mut Session,
) -> Result<Showing, SurfaceError> {
  session.motion = None;
  let mut opened = open(surface, wearing, services, keyboard, session)?;

  match &mut session.previews {
    Some(worker) => {
      let Ok(()) = worker.opened(&mut opened, surface);
    }
    None => {}
  }

  Ok(opened)
}

fn recover_layout(
  surface: &mut Surface,
  wearing: &Wearing,
  showing: Showing,
  services: &mut impl Services,
  session: &mut Session,
) -> Result<Showing, SurfaceError> {
  let snapshot = recover_desktop().run(services.compositor());
  refreshed(surface, wearing, showing, services, session, snapshot)
}

fn refreshed(
  surface: &mut Surface,
  wearing: &Wearing,
  showing: Showing,
  services: &mut impl Services,
  session: &mut Session,
  snapshot: Result<DesktopState, workspace_snapshot::Error>,
) -> Result<Showing, SurfaceError> {
  let room = match surface.logical() {
    Ok(Some(room)) => room,
    Ok(None) => return Ok(showing),
  };

  let Ok(again) = looked(room, snapshot);

  let Ok(mut showing_2) = updated_layout(showing, again);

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

fn updated_layout(
  showing: Showing,
  again: Option<(Overview, Option<PlaceId>)>,
) -> Result<Showing, Never> {
  Ok(match (showing, again) {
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
  })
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

fn looked(
  room: Size<u32>,
  snapshot: Result<DesktopState, workspace_snapshot::Error>,
) -> Result<Option<(Overview, Option<PlaceId>)>, Never> {
  let DesktopState {
    windows: clients,
    outputs: monitors,
    focus,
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

  Ok(Some((
    laid,
    focus.workspace.map(|workspace| PlaceId(workspace.id)),
  )))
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

  Ok(Showing::default())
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

  let Ok(observed) = opening_snapshot(cached, services);
  let Ok(()) = waiting.mark("compositor").run(services.timing());
  surface.perform(Surface::configured())?;
  let Ok(()) = waiting.mark("surface").run(services.timing());

  show_opening(surface, wearing, services, session, (waiting, observed))
}

fn opening_snapshot(
  cached: Option<DesktopState>,
  services: &mut impl Services,
) -> Result<Result<DesktopState, workspace_snapshot::Error>, Never> {
  Ok(match cached {
    Some(observed) => Ok(observed),
    None => match current_desktop(Duration::from_millis(35)).run(services.relay()) {
      Ok(DesktopUpdate::Fresh(observation)) => Ok(observation.state),
      Ok(DesktopUpdate::Stale) | Err(_) => recover_desktop().run(services.compositor()),
    },
  })
}

fn show_opening(
  surface: &mut Surface,
  wearing: &Wearing,
  services: &mut impl Services,
  session: &mut Session,
  (mut waiting, observed): (Waiting, Result<DesktopState, workspace_snapshot::Error>),
) -> Result<Showing, SurfaceError> {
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

  paint_opening(surface, &mut session.opening, key, &scene, services.text())?;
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

fn paint_opening(
  surface: &mut Surface,
  opening: &mut Option<Opening>,
  key: (Overview, Option<PlaceId>),
  scene: &Scene<'_>,
  measure: &impl Measure,
) -> Result<(), SurfaceError> {
  surface.perform(CachedFrame::draw(opening, key, |pixels, device, points| {
    let Ok(shapes) = compose(scene, measure);

    match shapes.paint(pixels, Frame { device, points }, Point::default()) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("console-overview: {fault}"),
    }

    Ok(())
  }))
}

fn open_cached(session: &mut Session) -> core::result::Result<Option<DesktopState>, Never> {
  Ok(match &mut session.workspaces {
    Some(watch) => {
      let Ok(observed) = watch.latest();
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
      let Ok(target) = console_application_overview::landing(laid, held);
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

  draw_scene(surface, motion, &scene, touch, measure)
}

fn draw_scene(
  surface: &mut Surface,
  motion: &mut Option<motion::Motion>,
  scene: &Scene<'_>,
  touch: &Touch,
  measure: &impl Measure,
) -> Result<(), SurfaceError> {
  match touch {
    Touch::Dragging(_) | Touch::Resizing { .. } => {
      let shown = motion::draw(surface, motion, scene, measure)?;

      match shown {
        console_panel_user_interface::ui::surface::Visible::Yes => return Ok(()),
        console_panel_user_interface::ui::surface::Visible::NotYet => {}
      }
    }
    Touch::Lifted | Touch::Pressed { .. } => {}
  }

  *motion = None;
  let Ok(shapes) = compose(scene, measure);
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
  use console_application_overview::Key;
  use console_core_state_machine::SingleEffectMachine;
  use console_panel_user_interface::ui::surface::PointerEvent;

  fn step_open(
    laid: &Overview,
    touch: &mut Touch,
    event: PointerEvent,
  ) -> Result<Option<Next>, Never> {
    input::Gesture::apply_to(touch, (laid, event))
  }

  #[test]
  fn one_swipe_up_opens_the_overview_once_however_many_moves_it_arrives_in() {
    let mut showing = Showing::default();
    let pointer = vec![
      PointerEvent::Down { at: (500.0, 790.0) },
      PointerEvent::Moved { at: (500.0, 600.0) },
      PointerEvent::Moved { at: (500.0, 500.0) },
      PointerEvent::Moved { at: (500.0, 400.0) },
    ];
    let Ok(nexts) = stepped(&mut showing, Command::None, pointer, std::iter::empty());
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
  fn an_interrupted_swipe_cannot_open_from_a_later_move() {
    for end in [
      PointerEvent::Up,
      PointerEvent::Left,
      PointerEvent::Cancelled,
    ] {
      let mut showing = Showing::default();
      let pointer = vec![
        PointerEvent::Down { at: (500.0, 790.0) },
        end,
        PointerEvent::Moved { at: (500.0, 500.0) },
      ];
      let Ok(nexts) = stepped(
        &mut showing,
        Command::None,
        pointer,
        [Key::Choose].into_iter(),
      );
      assert!(nexts.is_empty());
      assert!(matches!(showing, Showing::Edge { .. }));
    }
  }

  #[test]
  fn explicit_show_keeps_keyboard_focus_over_a_simultaneous_swipe() {
    let mut showing = Showing::default();
    let pointer = vec![
      PointerEvent::Down { at: (500.0, 790.0) },
      PointerEvent::Moved { at: (500.0, 500.0) },
    ];
    let Ok(nexts) = stepped(&mut showing, Command::Show, pointer, std::iter::empty());
    assert!(matches!(nexts.as_slice(), [Next::Open(Keyboard::Takes)]));
  }

  #[test]
  fn leaving_the_surface_drops_the_window_but_cancelling_only_redraws() -> Result<(), &'static str>
  {
    for end in [PointerEvent::Left, PointerEvent::Cancelled] {
      let place = console_application_overview::Place {
        id: PlaceId(1),
        windows: Vec::new(),
      };
      let Ok(mut laid) = overview(
        &[place],
        Size {
          width: 1280,
          height: 800,
        },
      );
      let card = laid.cards.first_mut().ok_or("missing workspace")?;
      let frame = card.frame;
      card.tiles.push(console_application_overview::Tile {
        address: "first".to_string(),
        class: String::new(),
        frame,
      });
      let start = (
        frame.at.x + frame.size.width * 0.5,
        frame.at.y + frame.size.height * 0.5,
      );
      let pointer = vec![
        PointerEvent::Down { at: start },
        PointerEvent::Moved { at: (start.0, 1.0) },
        end,
        PointerEvent::Up,
      ];
      let mut showing = Showing::Open {
        laid: Box::new(laid),
        front: None,
        touch: Touch::Lifted,
        choosing: Box::new(Choosing::Untouched),
        pictures: BTreeMap::new(),
      };
      let Ok(nexts) = stepped(&mut showing, Command::None, pointer, std::iter::empty());
      assert!(matches!(
        showing,
        Showing::Open {
          touch: Touch::Lifted,
          ..
        }
      ));
      assert!(matches!(
        (end, nexts.as_slice()),
        (PointerEvent::Left, [Next::Ask(_)]) | (PointerEvent::Cancelled, [Next::Redraw])
      ));
    }

    Ok(())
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
      axis: console_application_overview::Axis::Height,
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
      assert!(matches!(motion, Some(Next::Redraw)));
    }

    let Ok(cancelled) = step_open(&laid, &mut touch, PointerEvent::Cancelled);
    assert!(matches!(cancelled, Some(Next::Redraw)));
    assert!(matches!(touch, Touch::Lifted));

    let mut leaving = start();
    let Ok(_) = step_open(
      &laid,
      &mut leaving,
      PointerEvent::Moved { at: (54.0, 90.0) },
    );
    let Ok(left) = step_open(&laid, &mut leaving, PointerEvent::Left);
    assert!(matches!(left, Some(Next::Redraw)));
    assert!(matches!(leaving, Touch::Lifted));

    let mut again = start();
    let Ok(motion) = step_open(&laid, &mut again, PointerEvent::Moved { at: (54.0, 90.0) });
    assert!(matches!(motion, Some(Next::Redraw)));
    let Ok(released) = step_open(&laid, &mut again, PointerEvent::Up);
    assert!(matches!(released, Some(Next::Ask(_))));
    assert!(matches!(again, Touch::Lifted));
  }

  #[test]
  fn a_tap_precedes_keyboard_commands_and_suppresses_redundant_redraws()
  -> Result<(), &'static str> {
    let Ok(laid) = overview(
      &[],
      Size {
        width: 1280,
        height: 800,
      },
    );
    let card = laid.cards.first().ok_or("missing new workspace")?;
    let frame = card.frame;
    let at = (
      frame.at.x + frame.size.width * 0.5,
      frame.at.y + frame.size.height * 0.5,
    );
    let mut showing = Showing::Open {
      laid: Box::new(laid),
      front: None,
      touch: Touch::Lifted,
      choosing: Box::new(Choosing::Untouched),
      pictures: BTreeMap::new(),
    };
    let pointer = vec![
      PointerEvent::Down { at },
      PointerEvent::Up,
      PointerEvent::Up,
    ];
    let keys = [Key::Right, Key::Back];
    let Ok(nexts) = stepped(&mut showing, Command::Show, pointer, keys.into_iter());
    assert!(matches!(
      nexts.as_slice(),
      [Next::AskAndPutAway(_), Next::PutAway]
    ));
    Ok(())
  }

  #[test]
  fn moves_that_arrive_together_are_drawn_once() {
    let Ok(laid) = console_application_overview::overview(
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
    let Ok(after) = stepped(&mut showing, Command::None, Vec::new(), keys.into_iter());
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
