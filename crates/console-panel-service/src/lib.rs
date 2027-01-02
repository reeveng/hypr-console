//! The resident host for shared Console panels. Private panels draw in their
//! installed processes and never contribute frames to the resident cache.
//!
//! The controller and status bar can request a panel directly. The host holds
//! the picker lease for that opening. Stand-in launchers also use the host
//! and keep their existing close and completion protocol. The host closes
//! a resident request socket after handling the toggle so the bar can
//! check the resulting compositor state.
//!
//! Each opening rebuilds its live page and action handlers. The host retains
//! up to 48 MiB of first-frame pixels. An identical card at the same geometry
//! can attach its prepared buffer while the page continues with live inputs.
//! The host prepares one font catalogue for the next opening while the
//! current panel draws. A closed panel has no surface, active subscriptions,
//! or render loop.
//!
//! When switching panels, the incoming panel draws before the outgoing panel
//! closes. Closing waits for the drawing thread before calling its finalizer.
//! A surface that outlives the close deadline keeps its finalizer uncalled.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_time::DurationArithmetic;
use console_core_time::ElapsedTime;
use console_core_time::{Duration, MonotonicClock, monotonic_time};
use console_operating_system::descriptor_wait::{self, Polling, Wake};
use console_operating_system::unix_stream::{self, Connector, Listeners};
use console_operating_system::{Effect, run_shared};
use console_program_response_times::LocalTiming;
use console_operating_system_waiting::clock::Instant;
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};

use console_operating_system_descriptors::{Conditions, WatchSource};

use closing::{Closing, Finish};
use console_operating_system_workers::{Worker, Workers};
use console_core_arguments::{Command, Operands};
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_core_bounded_reads::{Line, LineEnding, LinePart, ReadError};
use console_device_internal_programs::InternalProgram;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_device_locations::Locations;
use console_panel_user_interface::card::{Card, Door, Finalizer, refusal};
use console_panel_user_interface::completion::Progress;
use console_panel_user_interface::handoff::{
  self, CLOSE, HostRequest, Placement, REQUEST_BYTES, Request,
};
use console_panel_user_interface::left_open::{self, Journal, LeftOpen};
use console_panel_user_interface::picker::{self, Again, ResidentLease};
use console_panel_user_interface::surface;
use console_panel_user_interface::tasks::{self, InProgress};
use host::{DrawingLifetime, Host};
use intake::Inbox;

mod closing;
mod connection;
mod intake;
#[doc = "Uses no services."]
mod opening;
use console_core_state_machine::SingleEffectMachine;
use opening::Opening;
pub mod host;

const ACCEPTS_PER_TURN: u8 = 16;
const PENDING_REQUESTS: u64 = 32;
const REQUEST_TIME: Duration = Duration::from_secs(1);
const CLOSE_BYTES: u32 = 256;

const PREPARED_BYTES: u64 = 48 * 1024 * 1024;

const CLOSE_PATIENCE: Duration = Duration::from_secs(2);

pub struct Panel {
  pub who: &'static str,
  pub command: Command,
  pub card: fn(&[String]) -> Result<Card, Never>,
  pub door: fn(&[String]) -> Result<Door, Never>,
  pub program: InternalProgram,
}

pub const COMMAND: Command = Command {
  name: "console-panels",
  about: "the program that holds every panel; with nothing after it, the host, and with a panel named, that panel drawn here and then gone",
  flags: &[],
  operands: Operands::Verbatim("PANEL"),
};

pub const PANELS: &[Panel] = &[
  Panel {
    who: console_application_device_launcher::WHO,
    command: console_application_device_launcher::COMMAND,
    card: console_application_device_launcher::card,
    door: console_application_device_launcher::door,
    program: InternalProgram::Launcher,
  },
  Panel {
    who: console_application_settings::WHO,
    command: console_application_settings::COMMAND,
    card: console_application_settings::card,
    door: console_application_settings::door,
    program: InternalProgram::SettingsPanel,
  },
  Panel {
    who: console_application_music::WHO,
    command: console_application_music::COMMAND,
    card: console_application_music::card,
    door: console_application_music::door,
    program: InternalProgram::MusicPanel,
  },
  Panel {
    who: console_application_notifications::WHO,
    command: console_application_notifications::COMMAND,
    card: console_application_notifications::card,
    door: console_application_notifications::door,
    program: InternalProgram::NotificationsPanel,
  },
  Panel {
    who: console_application_clipboard::WHO,
    command: console_application_clipboard::COMMAND,
    card: console_application_clipboard::card,
    door: console_application_clipboard::door,
    program: InternalProgram::Clipboard,
  },
  Panel {
    who: console_application_task_manager::WHO,
    command: console_application_task_manager::COMMAND,
    card: console_application_task_manager::card,
    door: console_application_task_manager::door,
    program: InternalProgram::TaskManager,
  },
  Panel {
    who: console_input_mapping::WHO,
    command: console_input_mapping::COMMAND,
    card: console_input_mapping::card,
    door: console_input_mapping::door,
    program: InternalProgram::MappingPanel,
  },
  Panel {
    who: console_application_calculator::WHO,
    command: console_application_calculator::COMMAND,
    card: console_application_calculator::local::card,
    door: console_application_calculator::door,
    program: InternalProgram::Calculator,
  },
  Panel {
    who: console_application_calendar::WHO,
    command: console_application_calendar::COMMAND,
    card: console_application_calendar::card,
    door: console_application_calendar::door,
    program: InternalProgram::CalendarPanel,
  },
  Panel {
    who: console_application_forecast::WHO,
    command: console_application_forecast::COMMAND,
    card: console_application_forecast::card,
    door: console_application_forecast::door,
    program: InternalProgram::ForecastPanel,
  },
  Panel {
    who: console_deployment_device::update_menu::WHO,
    command: console_deployment_device::update_menu::COMMAND,
    card: console_deployment_device::update_menu::card,
    door: console_deployment_device::update_menu::door,
    program: InternalProgram::Update,
  },
];

pub fn one(who: &str) -> Result<Option<&'static Panel>, Never> {
  Ok(PANELS.iter().find(|panel| panel.who == who))
}

struct Up {
  who: String,
  shut: surface::Close,
  drawing: Worker,
  owner: Owner,
  while_it_is_up: OwnedFd,
  done: Option<Finalizer>,
}

enum Owner {
  StandIn {
    writer: UnixStream,
    reader: BufReader<UnixStream>,
    closing: Line,
  },
  Resident {
    lease: ResidentLease,
    door: Door,
  },
}

impl Owner {
  fn kind(&self) -> Result<opening::Owner, Never> {
    Ok(match self {
      Owner::Resident { .. } => opening::Owner::Resident,
      Owner::StandIn { .. } => opening::Owner::StandIn,
    })
  }

  fn reader(&self) -> Result<Option<&BufReader<UnixStream>>, Never> {
    Ok(match self {
      Self::StandIn { reader, .. } => Some(reader),
      Self::Resident { .. } => None,
    })
  }

  fn report(&mut self, progress: Progress) -> Result<(), Never> {
    match self {
      Self::StandIn { writer, .. } => say(writer, progress),
      Self::Resident { lease, door } => match progress {
        Progress::Visible => Self::report_for_visible(lease, door),
        Progress::Accepted | Progress::Gone | Progress::Failed => Ok(()),
      },
    }
  }

  fn report_for_visible(lease: &mut ResidentLease, door: &mut Door) -> Result<(), Never> {
    match lease.visible(&door.name) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("recording the resident picker: {fault}"),
    }

    Ok(())
  }
}

struct PanelResources<'host, Service> {
  tasks: InProgress,
  calendar: console_application_calendar::card::Months,
  fonts: surface::FontCatalogue,
  next_fonts: Option<surface::FontCatalogue>,
  journal: Option<Journal>,
  prepared: VecDeque<(&'static str, surface::PreparedCard)>,
  connection: Option<connection::Spare>,
  host: &'host mut Service,
}

impl<Service> PanelResources<'_, Service> {
  fn bar_ready(&mut self) -> Result<(), Never> {
    match self.connection.as_mut() {
      Some(spare) => {
        self.prepared.clear();
        spare.prepare()
      }
      None => Ok(()),
    }
  }

  fn take_fonts(&mut self) -> Result<surface::FontCatalogue, Never> {
    match self.next_fonts.take() {
      Some(ready) => Ok(ready),
      None => self.fonts.for_draw_thread(),
    }
  }

  fn take_prepared(&mut self, who: &str) -> Result<Option<surface::PreparedCard>, Never> {
    match self.prepared.iter().position(|(known, _)| *known == who) {
      Some(at) => Ok(self.prepared.remove(at).map(|(_, frame)| frame)),
      None => Ok(None),
    }
  }

  #[doc = "Keep one frame per panel even when a live opening finishes before startup preparation."]
  fn keep_prepared(
    &mut self,
    who: &'static str,
    frame: surface::PreparedCard,
  ) -> Result<(), Never> {
    self.prepared.retain(|(known, _)| *known != who);
    self.prepared.push_back((who, frame));
    let fitting = self
      .prepared
      .iter()
      .rev()
      .scan(0_u64, |occupied, (_, cached)| {
        let Ok(bytes) = cached.pixel_bytes();
        *occupied = occupied.within_limits_add(bytes);
        (*occupied <= PREPARED_BYTES).then_some(())
      });
    drop(
      self
        .prepared
        .drain(..self.prepared.len().within_limits_subtract(fitting.count())),
    );

    Ok(())
  }

  fn remember(&self, open: Option<&LeftOpen>) -> Result<(), Never> {
    match self.journal.as_ref() {
      Some(journal) => left_open::LocalNotes::run(journal.remember(open)),
      None => left_open::LocalNotes::run(left_open::remember_directly(open, || {})),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn serve<
  Sockets: Connector + Listeners,
  Places: Locations,
  Files: FileSystem,
  Service: Host,
>() -> impl Effect<(), Never, (Sockets, Places, Files, Service)> {
  |(sockets, places, files, host): &mut (Sockets, Places, Files, Service)| {
    serve_with(sockets, places, files, host)
  }
}

fn spare_connection(
  startup_fonts: surface::FontCatalogue,
  startup_tasks: InProgress,
  workers: &mut impl Workers<StartError = io::Error>,
) -> Result<Option<connection::Spare>, Never> {
  Ok(
    match connection::Spare::start(
      || surface::Connected::run(surface::Connected::open()),
      move |connection| {
        let Ok(catalogue) = startup_fonts.for_draw_thread();
        connection.prepare_fixed(
          catalogue,
          startup_tasks.clone(),
          &[
            (console_application_device_launcher::WHO, console_application_device_launcher::card),
            (
              console_application_task_manager::WHO,
              console_application_task_manager::card,
            ),
          ],
        )
      },
    )
    .run(workers)
    {
      Ok(spare) => Some(spare),
      Err(fault) => {
        console_core_logging::warn!("could not start the spare panel connection: {fault}");

        None
      }
    },
  )
}

fn panel_address(places: &mut impl Locations) -> Result<Option<std::path::PathBuf>, Never> {
  let Ok(address) = handoff::where_().run(places);

  match address {
    Some(at) => Ok(Some(at)),
    None => {
      console_core_logging::warn!("XDG_RUNTIME_DIR names nothing, so there is nowhere to listen");
      Ok(None)
    }
  }
}

fn serve_with(
  sockets: &mut (impl Connector + Listeners),
  places: &mut impl Locations,
  files: &mut impl FileSystem,
  host: &mut impl Host,
) -> Result<(), Never> {
  let Ok(address) = panel_address(places);
  let Ok(bound) = listen_at(address, sockets, files);
  let (at, listening) = match bound {
    Some(socket) => socket,
    None => return Ok(()),
  };
  let Ok(stopping) = host.shutdown_signal();

  let kept = match console_core_concurrency_actors::boot::<tasks::Tasks, _>(()).run(host.workers()) {
    Ok(kept) => kept,
    Err(fault) => {
      console_core_logging::warn!("nothing to keep what a press starts in: {fault}");

      return clean_socket(&at, files);
    }
  };
  let Ok(fonts) = surface::LocalFontEnvironment::run(surface::prepare_fonts());
  let Ok(record_worker) = serve_record_worker();
  let Ok(next_fonts) = fonts.for_draw_thread();
  let Ok(startup_fonts) = fonts.for_draw_thread();
  let startup_tasks = kept.actor.clone();
  let Ok(spare) = spare_connection(startup_fonts, startup_tasks, host.workers());
  let mut resources = PanelResources {
    tasks: kept.actor.clone(),
    calendar: console_application_calendar::card::Months::default(),
    fonts,
    next_fonts: Some(next_fonts),
    journal: record_worker,
    prepared: VecDeque::new(),
    connection: spare,
    host,
  };
  let Ok(resident_address) = handoff::resident_where().run(places);
  let Ok(resident) = listen_at(resident_address, sockets, files);

  console_core_logging::info!("holding the panels, listening at {}", at.display());

  let Ok(()) = put_back();
  let session = PanelSession {
    main: &listening,
    resident: resident.as_ref().map(|(_, socket)| socket),
    stopping: stopping.as_ref(),
    up: None,
    pending: Inbox::default(),
  };
  let Ok(()) = session.run(&mut resources, sockets);
  let Ok(()) = clean_socket(&at, files);

  for (path, _socket) in resident.as_slice() {
    let Ok(()) = clean_socket(path, files);
  }

  let Ok(()) = close_journal(resources.journal);
  let Ok(()) = close_spare(resources.connection, resources.host);
  kept.scope.close().run(resources.host.workers())
}

fn close_spare(connection: Option<connection::Spare>, host: &mut impl Host) -> Result<(), Never> {
  match connection {
    Some(spare) => spare.close(CLOSE_PATIENCE).run(host),
    None => Ok(()),
  }
}

fn serve_record_worker() -> Result<Option<Journal>, Never> {
  Ok(match left_open::LocalNotes::run(Journal::start()) {
    Ok(journal) => Some(journal),
    Err(fault) => {
      console_core_logging::warn!(
        "console-panels: could not start the panel record worker: {fault}"
      );
      None
    }
  })
}

fn serve_held_until_stopped(
  held_until_stopped: core::result::Result<(), console_core_iteration::Endless>,
) -> Result<(), Never> {
  match held_until_stopped {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("the panel listener ended unexpectedly: {fault}"),
  }

  Ok(())
}

fn close_journal(journal: Option<Journal>) -> Result<(), Never> {
  match journal {
    Some(worker) => worker.close(),
    None => Ok(()),
  }
}

struct PanelSession<'a> {
  main: &'a UnixListener,
  resident: Option<&'a UnixListener>,
  stopping: Option<&'a OwnedFd>,
  up: Option<Up>,
  pending: Inbox<Incoming>,
}

impl PanelSession<'_> {
  fn run(
    self,
    resources: &mut PanelResources<'_, impl Host>,
    sockets: &mut impl Listeners,
  ) -> Result<(), Never> {
    let stopped = console_core_iteration::iterate(
      (self, resources, sockets),
      |(mut session, held, listeners)| {
        let Ok(request) = session.wait(held.host);

        match request {
          PanelRequest::ToStop => {
            let Ok(()) = nothing_is_up(&mut session.up, held.host);
            return Ok(Step::Halt(()));
          }
          PanelRequest::Accept(source) => {
            let Ok(()) = session.accept(source, listeners, held.host);
          }
          PanelRequest::Incoming(position) => {
            let Ok(()) = read_incoming(&mut session.pending, &mut session.up, position, held);
          }
          PanelRequest::Panel(event) => {
            let Ok(()) = session.report(event, held);
          }
          PanelRequest::None => {}
        }

        Ok(Step::Again((session, held, listeners)))
      },
    );
    serve_held_until_stopped(stopped)
  }

  fn wait(&mut self, host: &mut impl Host) -> Result<PanelRequest, Never> {
    let active = self.up.as_ref().map(|up| {
      let Ok(reader) = up.owner.reader();

      Descriptors {
        panel: reader.map(|connection| connection.get_ref().as_fd()),
        gone: up.while_it_is_up.as_fd(),
        pending: reader.map_or(&[], BufReader::buffer),
      }
    });
    wait_for_request(
      (self.main, self.resident),
      self.stopping,
      active,
      &mut self.pending,
    )
    .run(host)
  }

  fn accept(
    &mut self,
    source: Listener,
    sockets: &mut impl Listeners,
    host: &impl Host,
  ) -> Result<(), Never> {
    let socket = match source {
      Listener::Main => self.main,
      Listener::Resident => match self.resident {
        Some(socket) => socket,
        None => return Ok(()),
      },
    };
    accept_pending(&mut self.pending, socket, sockets, host)
  }

  fn report(
    &mut self,
    event: PanelEvent,
    resources: &mut PanelResources<'_, impl Host>,
  ) -> Result<(), Never> {
    match event {
      PanelEvent::Gone => {
        let Ok(()) = nothing_is_up(&mut self.up, resources.host);
        resources.remember(None)
      }
      PanelEvent::Message => {
        let Ok(word) = a_word(&mut self.up);

        match word {
          Word::Close | Word::Closed => nothing_is_up(&mut self.up, resources.host),
          Word::None => Ok(()),
        }
      }
    }
  }
}

fn listen_at(
  address: Option<std::path::PathBuf>,
  sockets: &mut (impl Connector + Listeners),
  files: &mut impl FileSystem,
) -> Result<Option<(std::path::PathBuf, UnixListener)>, Never> {
  let at = match address {
    Some(at) => at,
    None => return Ok(None),
  };

  Ok(match bind_available(&at, sockets, files) {
    Ok(Some(listener)) => Some((at, listener)),
    Ok(None) => {
      console_core_logging::info!("{} is answering already", at.display());
      None
    }
    Err(fault) => {
      console_core_logging::warn!("listening at {}: {fault}", at.display());
      None
    }
  })
}

fn bind_available(
  at: &Path,
  sockets: &mut (impl Connector + Listeners),
  files: &mut impl FileSystem,
) -> io::Result<Option<UnixListener>> {
  let free = no_one_is_there(at, sockets, files)?;

  match free {
    Free::Occupied => return Ok(None),
    Free::Yes => {}
  }

  let listening = unix_stream::bind(at).run(sockets)?;
  nonblocking(at, listening, sockets, files).map(Some)
}

fn nonblocking(
  at: &Path,
  listener: UnixListener,
  sockets: &mut impl Listeners,
  files: &mut impl FileSystem,
) -> io::Result<UnixListener> {
  match unix_stream::listener_mode(&listener, unix_stream::Mode::Nonblocking).run(sockets) {
    Ok(()) => Ok(listener),
    Err(fault) => {
      let Ok(()) = clean_socket(at, files);
      Err(fault)
    }
  }
}

fn put_back() -> Result<(), Never> {
  match picker::try_picker() {
    Ok(picker::Took::Not) => return Ok(()),
    Ok(picker::Took::It) => {}
    Err(fault) => {
      console_core_logging::warn!("checking the picker before restoring a panel: {fault}");
      return Ok(());
    }
  }

  let Ok(left) = left_open::LocalNotes::run(console_panel_user_interface::left_open::load());

  let left_3 = match left {
    Some(left_2) => left_2,
    None => return Ok(()),
  };

  restore_panel(left_3)
}

fn restore_panel(saved: left_open::LeftOpen) -> Result<(), Never> {
  let Ok(known) = one(&saved.who);

  match known {
    Some(known_2) => {
      let Ok(route) = handoff::placement_for(known_2.program, &saved.arguments);

      match route {
        Some(Placement::Resident | Placement::OwnProcess) => {
          left_open::run_launch(left_open::started(known_2.program, saved.arguments))
        }
        None => Ok(()),
      }
    }
    None => {
      console_core_logging::warn!("{:?} was left open and nothing here draws it", saved.who);

      Ok(())
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelRequest {
  Accept(Listener),
  Incoming(u64),
  Panel(PanelEvent),
  ToStop,
  None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Listener {
  Main,
  Resident,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelEvent {
  Message,
  Gone,
}

#[derive(Default)]
struct RequestWatch<'a> {
  sources: Vec<WatchSource<'a>>,
  requests: Vec<PanelRequest>,
}

impl<'a> RequestWatch<'a> {
  fn push(&mut self, descriptor: BorrowedFd<'a>, request: PanelRequest) -> Result<(), Never> {
    self
      .sources
      .push(WatchSource::from((descriptor, Conditions::READABLE)));
    self.requests.push(request);
    Ok(())
  }

  fn lifecycle(
    &mut self,
    stopping: Option<&'a OwnedFd>,
    up: Option<Descriptors<'a>>,
  ) -> Result<(), Never> {
    for signal in stopping.as_slice() {
      let Ok(()) = self.push((*signal).as_fd(), PanelRequest::ToStop);
    }

    for active in up.as_slice() {
      let Ok(()) = self.push(active.gone, PanelRequest::Panel(PanelEvent::Gone));

      for panel in active.panel.as_slice() {
        let Ok(()) = self.push(*panel, PanelRequest::Panel(PanelEvent::Message));
      }
    }

    Ok(())
  }

  fn connections(
    &mut self,
    pending: &'a Inbox<Incoming>,
    (main, resident): (&'a UnixListener, Option<&'a UnixListener>),
  ) -> Result<(), Never> {
    let Ok(peers) = pending.peers();

    for (at, request) in peers.enumerate() {
      let Ok(position) = fixed_index(at);
      let Ok(()) = self.push(
        request.reader.get_ref().as_fd(),
        PanelRequest::Incoming(position),
      );
    }

    let Ok(capacity) = pending.capacity();

    match capacity {
      intake::Capacity::Full => return Ok(()),
      intake::Capacity::Available => {}
    }

    let Ok(()) = self.push(main.as_fd(), PanelRequest::Accept(Listener::Main));

    for socket in resident.as_slice() {
      let Ok(()) = self.push((*socket).as_fd(), PanelRequest::Accept(Listener::Resident));
    }

    Ok(())
  }

  fn wait(
    mut self,
    timeout: Option<Duration>,
    host: &mut impl Polling,
  ) -> Result<PanelRequest, Never> {
    match descriptor_wait::wait(&mut self.sources, timeout).run(host) {
      Ok(Wake::Ready) => {}
      Ok(Wake::TimedOut | Wake::Interrupted) => return Ok(PanelRequest::None),
      Err(fault) => {
        console_core_logging::warn!("waiting: {fault}");

        return Ok(PanelRequest::ToStop);
      }
    }

    Ok(
      self
        .sources
        .iter()
        .zip(self.requests)
        .find(|(source, _)| source.observed != Conditions::EMPTY)
        .map_or(PanelRequest::None, |(_, request)| request),
    )
  }
}

struct Descriptors<'a> {
  panel: Option<BorrowedFd<'a>>,
  gone: BorrowedFd<'a>,
  pending: &'a [u8],
}

struct Incoming {
  reader: BufReader<UnixStream>,
  frame: Line,
}

#[must_use = "this effect does nothing until it is run"]
fn wait_for_request<'wait, Dependency: MonotonicClock<Instant = Instant> + Polling>(
  listeners: (&'wait UnixListener, Option<&'wait UnixListener>),
  stopping: Option<&'wait OwnedFd>,
  up: Option<Descriptors<'wait>>,
  pending: &'wait mut Inbox<Incoming>,
) -> impl Effect<PanelRequest, Never, Dependency> {
  move |host: &mut Dependency| wait_for_request_with(listeners, stopping, up, pending, host)
}

fn wait_for_request_with(
  (listening, resident): (&UnixListener, Option<&UnixListener>),
  stopping: Option<&OwnedFd>,
  up: Option<Descriptors<'_>>,
  pending: &mut Inbox<Incoming>,
  host: &mut (impl MonotonicClock<Instant = Instant> + Polling),
) -> Result<PanelRequest, Never> {
  let Ok(now) = run_shared(monotonic_time(), host);
  let Ok(_) = Inbox::apply_to(pending, intake::Request::Expire(now));

  let buffered = up.as_ref().and_then(|link| {
    link
      .pending
      .contains(&b'\n')
      .then_some(PanelRequest::Panel(PanelEvent::Message))
  });

  match buffered {
    Some(request) => return Ok(request),
    None => {}
  }

  let mut watch = RequestWatch::default();
  let Ok(()) = watch.lifecycle(stopping, up);
  let Ok(()) = watch.connections(pending, (listening, resident));
  let Ok(timeout) = pending.timeout(now);
  watch.wait(timeout, host)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Free {
  Yes,
  Occupied,
}

fn no_one_is_there(
  at: &Path,
  sockets: &mut impl Connector,
  files: &mut impl FileSystem,
) -> io::Result<Free> {
  match unix_stream::connect(at).run(sockets) {
    Ok(_answered) => Ok(Free::Occupied),
    Err(fault) => match (
      fault.kind() == io::ErrorKind::NotFound,
      fault.kind() == io::ErrorKind::ConnectionRefused,
    ) {
      (true, _) => Ok(Free::Yes),
      (false, true) => remove_socket(at, files).map(|()| Free::Yes),
      (false, false) => Err(fault),
    },
  }
}

enum SocketEntry {
  Socket,
  Other,
}

impl From<bool> for SocketEntry {
  fn from(socket: bool) -> Self {
    match socket {
      true => Self::Socket,
      false => Self::Other,
    }
  }
}

fn remove_socket(at: &Path, files: &mut impl FileSystem) -> io::Result<()> {
  let about = match filesystem::link_metadata(at).run(files) {
    Ok(about) => about,
    Err(fault) => return missing_is_gone(fault),
  };

  match SocketEntry::from(about.file_type().is_socket()) {
    SocketEntry::Socket => filesystem::remove_file(at)
      .run(files)
      .or_else(missing_is_gone),
    SocketEntry::Other => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "expected a panel socket",
    )),
  }
}

use console_operating_system_atomic_writes::filesystem::missing_is_gone;

fn clean_socket(at: &Path, files: &mut impl FileSystem) -> Result<(), Never> {
  match remove_socket(at, files) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("removing {}: {fault}", at.display()),
  }

  Ok(())
}

fn accept_pending(
  pending: &mut Inbox<Incoming>,
  listening: &UnixListener,
  sockets: &mut impl Listeners,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> Result<(), Never> {
  let Ok(started) = Inbox::apply_to(pending, intake::Request::Begin);
  let result =
    console_core_iteration::iterate((pending, sockets, started), |(queue, service, work)| {
      match work {
        Some(intake::Work::Accept) => {
          let Ok(attempt) = accept_one(listening, service, clock);
          let Ok(next) = Inbox::apply_to(queue, intake::Request::Attempted(attempt));
          Ok(Step::Again((queue, service, next)))
        }
        None | Some(intake::Work::Read(_) | intake::Work::Dispatch(_)) => Ok(Step::Halt(())),
      }
    });

  match result {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("accepting panel requests: {fault}"),
  }

  Ok(())
}

fn accept_one(
  listening: &UnixListener,
  sockets: &mut impl Listeners,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> Result<intake::Attempt<Incoming>, Never> {
  let Ok(accepted) = run_shared(monotonic_time(), clock);
  let expires = match accepted.checked_add(REQUEST_TIME) {
    Some(expires) => expires,
    None => return Ok(intake::Attempt::End),
  };
  let asking = match unix_stream::accept(listening).run(sockets) {
    Ok((asking, _address)) => asking,
    Err(fault) => return accept_error(fault),
  };

  queue_connection(asking, expires)
}

fn queue_connection(
  asking: UnixStream,
  expires: Instant,
) -> Result<intake::Attempt<Incoming>, Never> {
  match run_shared(
    unix_stream::stream_mode(unix_stream::Mode::Nonblocking),
    &asking,
  ) {
    Ok(()) => {
      let Ok(frame) = Line::new(REQUEST_BYTES, LineEnding::Required);
      let peer = Incoming {
        reader: BufReader::new(asking),
        frame,
      };
      Ok(intake::Attempt::Accepted(intake::Pending { peer, expires }))
    }
    Err(fault) => {
      console_core_logging::warn!("setting a panel request nonblocking: {fault}");
      Ok(intake::Attempt::Retry)
    }
  }
}

fn accept_error(fault: io::Error) -> Result<intake::Attempt<Incoming>, Never> {
  Ok(
    match (
      fault.kind() == io::ErrorKind::WouldBlock,
      fault.kind() == io::ErrorKind::Interrupted,
    ) {
      (true, _) => intake::Attempt::End,
      (false, true) => intake::Attempt::Retry,
      (false, false) => {
        console_core_logging::warn!("accepting a panel request: {fault}");
        intake::Attempt::End
      }
    },
  )
}

fn read_incoming(
  pending: &mut Inbox<Incoming>,
  up: &mut Option<Up>,
  at: u64,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  let Ok(work) = Inbox::apply_to(pending, intake::Request::Readable(at));
  let mut request = match work {
    Some(intake::Work::Read(peer)) => peer,
    Some(intake::Work::Accept | intake::Work::Dispatch(_)) | None => return Ok(()),
  };
  let Ok(frame) = incoming_frame(&mut request.reader, &mut request.frame);
  let Ok(result) = Inbox::apply_to(pending, intake::Request::Read(request, frame));

  match result {
    Some(intake::Work::Dispatch(peer)) => dispatch_incoming(peer, up, resources),
    Some(intake::Work::Accept | intake::Work::Read(_)) | None => Ok(()),
  }
}

fn dispatch_incoming(
  request: Incoming,
  up: &mut Option<Up>,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  let Ok(bytes) = request.frame.bytes();
  let word = match std::str::from_utf8(bytes) {
    Ok(word) => word.trim_end(),
    Err(_invalid_utf8) => return Ok(()),
  };
  let Ok(asked) = handoff::read_host(word);
  let request_kind = match asked {
    Some(known) => known,
    None => {
      console_core_logging::warn!("unrecognized panel request");
      return Ok(());
    }
  };

  handle_request(request_kind, request.reader, up, resources)
}

fn handle_request(
  asked: HostRequest,
  reader: BufReader<UnixStream>,
  up: &mut Option<Up>,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  match asked {
    HostRequest::StandIn(client) => stand_in(up, client, reader, resources),
    HostRequest::Resident(sent) => {
      let Ok(()) = resident(up, sent, resources);
      drop(reader);
      Ok(())
    }
    HostRequest::BarReady => resources.bar_ready(),
    HostRequest::Dismiss => dismiss(up, resources),
  }
}

enum Frame {
  Waiting,
  Ready,
  Closed,
}

impl From<bool> for Frame {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Waiting,
      false => Self::Closed,
    }
  }
}

fn incoming_frame(reader: &mut impl BufRead, frame: &mut Line) -> Result<Frame, Never> {
  Ok(
    match console_core_bounded_reads::Effect::run(frame.read_part(), reader) {
      Ok(LinePart::Complete) => Frame::Ready,
      Ok(LinePart::Partial) => Frame::Waiting,
      Ok(LinePart::End) => Frame::Closed,
      Err(ReadError::Io(fault)) => Frame::from(matches!(
        fault.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
      )),
      Err(ReadError::TooLong { .. } | ReadError::NotUtf8(_)) => Frame::Closed,
    },
  )
}

fn stand_in(
  up: &mut Option<Up>,
  asked: Request,
  reader: BufReader<UnixStream>,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  let writer = match run_shared(unix_stream::duplicate(), reader.get_ref()) {
    Ok(writer) => writer,
    Err(fault) => {
      console_core_logging::warn!("cloning a panel request socket: {fault}");

      return Ok(());
    }
  };
  let Ok(destination) = requested_panel(&asked);

  match destination {
    Some((panel, Placement::Resident)) => {
      let Ok(closing) = Line::new(CLOSE_BYTES, LineEnding::Required);
      put_up(
        up,
        asked,
        panel,
        Owner::StandIn {
          writer,
          reader,
          closing,
        },
        resources,
      )
    }
    Some((_, Placement::OwnProcess)) | None => say(&writer, Progress::Failed),
  }
}

#[doc = "Validate the program and arguments before acquiring a lease or launching a process. Older stand-ins draw locally on refusal."]
fn requested_panel(asked: &Request) -> Result<Option<(&'static Panel, Placement)>, Never> {
  let Ok(known) = one(&asked.who);
  let panel = match known {
    Some(panel) => panel,
    None => {
      console_core_logging::warn!("nothing here draws {:?}", asked.who);
      return Ok(None);
    }
  };
  let Ok(route) = handoff::placement_for(panel.program, &asked.arguments);
  Ok(route.map(|placement| (panel, placement)))
}

enum Admission {
  Accepted,
  Denied,
}

impl From<bool> for Admission {
  fn from(refused: bool) -> Self {
    match refused {
      true => Self::Denied,
      false => Self::Accepted,
    }
  }
}

fn resident(
  up: &mut Option<Up>,
  asked: Request,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  let Ok(destination) = requested_panel(&asked);
  let panel = match destination {
    Some((panel, Placement::Resident)) => panel,
    Some((panel, Placement::OwnProcess)) => {
      return left_open::run_launch(left_open::started(panel.program, asked.arguments));
    }
    None => return Ok(()),
  };
  let Ok(refused) = refusal(&panel.command, &asked.arguments);

  match Admission::from(refused.is_some()) {
    Admission::Denied => return Ok(()),
    Admission::Accepted => {}
  }

  let Ok(door) = (panel.door)(&asked.arguments);
  open_resident(up, asked, panel, door, resources)
}

fn toggle(current: Option<&Owner>, door: &Door) -> Result<Option<opening::Work>, Never> {
  let (visible, again) = match current {
    Some(Owner::Resident { door: open, .. }) => (
      Some(opening::Owner::Resident),
      (open.name == door.name).then_some(door.again),
    ),
    Some(Owner::StandIn { .. }) => (Some(opening::Owner::StandIn), None),
    None => (None, None),
  };
  let Ok(turn) = Opening::handle(
    opening::State::Visible(visible),
    opening::Request::Toggle(again),
  );
  Ok(turn.effect)
}

fn duplicate_lease(current: Option<&Owner>) -> io::Result<Option<ResidentLease>> {
  match current {
    Some(Owner::Resident { lease, .. }) => lease.duplicate().map(Some),
    None | Some(Owner::StandIn { .. }) => Ok(None),
  }
}

fn open_resident(
  up: &mut Option<Up>,
  asked: Request,
  panel: &Panel,
  door: Door,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  let current = up.as_ref().map(|opened| &opened.owner);
  let Ok(work) = toggle(current, &door);
  let Ok(decision) = resolve_lease(work, current);

  match decision {
    LeaseDecision::Open(lease) => {
      put_up(up, asked, panel, Owner::Resident { lease, door }, resources)
    }
    LeaseDecision::Launch => {
      left_open::run_launch(left_open::started(panel.program, asked.arguments))
    }
    LeaseDecision::Dismiss => dismiss(up, resources),
    LeaseDecision::Keep => Ok(()),
  }
}

enum LeaseDecision {
  Open(ResidentLease),
  Launch,
  Dismiss,
  Keep,
}

fn resolve_lease(
  work: Option<opening::Work>,
  current: Option<&Owner>,
) -> Result<LeaseDecision, Never> {
  match work {
    Some(opening::Work::Acquire) => resident_lease(ResidentLease::acquire()),
    Some(opening::Work::Duplicate) => resident_lease(duplicate_lease(current)),
    Some(opening::Work::Dismiss) => Ok(LeaseDecision::Dismiss),
    Some(opening::Work::Launch) => Ok(LeaseDecision::Launch),
    None | Some(opening::Work::Wait(_) | opening::Work::Replace | opening::Work::Reject(..)) => {
      Ok(LeaseDecision::Keep)
    }
  }
}

fn resident_lease(offered: io::Result<Option<ResidentLease>>) -> Result<LeaseDecision, Never> {
  Ok(match offered {
    Ok(Some(lease)) => LeaseDecision::Open(lease),
    Ok(None) => LeaseDecision::Launch,
    Err(fault) => {
      console_core_logging::warn!("the resident picker could not take the screen: {fault}");
      LeaseDecision::Launch
    }
  })
}

fn dismiss(
  up: &mut Option<Up>,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  match up.as_ref().map(|opened| &opened.owner) {
    Some(Owner::Resident { .. }) => {
      let Ok(()) = nothing_is_up(up, resources.host);

      resources.remember(None)
    }
    Some(Owner::StandIn { .. }) | None => Ok(()),
  }
}

fn drawing_state(up: Option<&Up>, owner: &Owner) -> Result<opening::State, Never> {
  let visible = up.map(|prior| {
    let Ok(kind) = prior.owner.kind();
    kind
  });
  let Ok(incoming) = owner.kind();
  let Ok(started) = Opening::handle(
    opening::State::Visible(visible),
    opening::Request::Started(incoming),
  );
  Ok(started.state)
}

fn put_up(
  up: &mut Option<Up>,
  asked: Request,
  known: &Panel,
  mut owner: Owner,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  let Ok(()) = owner.report(Progress::Accepted);

  let Ok(()) = console_panel_user_interface::opening::start(
    &asked.who,
    asked.pressed.as_deref(),
    console_panel_user_interface::opening::Came(&asked.from),
    asked.exec,
  );

  let DrawingLifetime {
    monitor,
    drawing: drawing_lifetime,
  } = match resources.host.drawing_lifetime() {
    Ok(ends) => ends,
    Err(fault) => {
      console_core_logging::warn!("nothing to hear a panel close on: {fault}");

      return owner.report(Progress::Failed);
    }
  };

  let Ok(plan) = prepare_opening(known, &asked, resources);
  let DrawingPlan {
    card,
    opening,
    drawn,
    prepared,
  } = plan;
  let started = start_drawing(
    card,
    opening,
    drawing_lifetime,
    (&asked.who, asked.tells),
    resources,
  );
  let (shut, drawing, done) = match started {
    Ok(launched) => launched,
    Err(fault) => {
      console_core_logging::warn!("starting the {} surface: {fault}", asked.who);
      let Ok(()) = replenish(resources);
      return owner.report(Progress::Failed);
    }
  };

  let incoming = Up {
    who: asked.who.clone(),
    shut,
    drawing,
    owner,
    while_it_is_up: monitor,
    done: Some(done),
  };

  let request = LeftOpen {
    who: asked.who,
    arguments: asked.arguments,
  };
  let candidate = Candidate {
    incoming,
    request,
    drawn,
    prepared,
  };
  let Ok(()) = candidate.present(up, known, resources);
  replenish(resources)
}

struct Candidate {
  incoming: Up,
  request: LeftOpen,
  drawn: mpsc::Receiver<surface::Drawing>,
  prepared: mpsc::Receiver<surface::PreparedCard>,
}

impl Candidate {
  fn present(
    self,
    up: &mut Option<Up>,
    known: &Panel,
    resources: &mut PanelResources<'_, impl Host>,
  ) -> Result<(), Never> {
    let Self {
      incoming,
      request,
      drawn,
      prepared,
    } = self;
    let Ok(initial) = drawing_state(up.as_ref(), &incoming.owner);
    let presented = wait_for_drawing(&drawn, picker::COMING, initial).run(resources.host);

    match presented {
      Ok(()) => {
        let Ok(()) = retain_opening(known.who, &prepared, resources);
        replace_visible(up, incoming, &request, resources)
      }
      Err(failure) => failed_opening(incoming, request, known.program, failure, resources.host),
    }
  }
}

struct DrawingPlan {
  card: Card,
  opening: surface::HostedOpening,
  drawn: mpsc::Receiver<surface::Drawing>,
  prepared: mpsc::Receiver<surface::PreparedCard>,
}

fn prepare_connection(
  who: &str,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<Option<surface::Configuring>, Never> {
  match resources.connection.as_mut() {
    Some(spare) => {
      let Ok(reserve) = spare.take();
      let (connection, frames) = match reserve {
        Some(ready) => ready,
        None => return Ok(None),
      };

      for (key, frame) in frames {
        let Ok(()) = resources.keep_prepared(key, frame);
      }

      request_layer(connection, who)
    }
    None => Ok(None),
  }
}

fn request_layer(
  connection: surface::Connected,
  who: &str,
) -> Result<Option<surface::Configuring>, Never> {
  Ok(match connection.request(who) {
    Ok(started) => Some(started),
    Err(fault) => {
      console_core_logging::debug!("starting a prepared panel connection: {fault}");
      None
    }
  })
}

fn fixed_identity(
  program: InternalProgram,
  arguments: &[String],
) -> Result<Option<&'static str>, Never> {
  match (program, arguments) {
    (InternalProgram::Launcher, []) => Ok(Some(console_application_device_launcher::OPENING)),
    (InternalProgram::TaskManager, []) => Ok(Some(console_application_task_manager::OPENING)),
    _ => Ok(None),
  }
}

fn prepare_opening(
  known: &Panel,
  asked: &Request,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<DrawingPlan, Never> {
  let Ok(connected) = prepare_connection(&asked.who, resources);
  let Ok(()) = console_panel_user_interface::opening::mark("host connection");
  let Ok(previous) = resources.take_prepared(known.who);
  let (remember, prepared) = mpsc::sync_channel(1);
  let preparation = surface::Preparing {
    previous,
    remember,
    connected,
  };
  let Ok(fixed) = fixed_identity(known.program, &asked.arguments);
  let Ok((opening, drawn)) = preparation.opening(fixed);
  let Ok(card) = match Equality::from(known.program == InternalProgram::CalendarPanel) {
    Equality::Equal => resources.calendar.open(),
    Equality::Unequal => (known.card)(&asked.arguments),
  };
  let Ok(()) = console_panel_user_interface::opening::mark("card setup");
  Ok(DrawingPlan {
    card,
    opening,
    drawn,
    prepared,
  })
}

fn start_drawing(
  card: Card,
  opening: surface::HostedOpening,
  drawing_lifetime: OwnedFd,
  (who, tells): (&str, Option<String>),
  resources: &mut PanelResources<'_, impl Host>,
) -> io::Result<(surface::Close, Worker, Finalizer)> {
  let Card {
    build,
    column: _,
    start,
    done,
  } = card;

  let Ok(fonts) = resources.take_fonts();
  let Ok(()) = console_panel_user_interface::opening::mark("host fonts");
  let started = surface::run(
    who,
    (build, resources.tasks.clone()),
    start.as_deref(),
    surface::HostedDrawing {
      fonts,
      while_it_is_up: drawing_lifetime,
      opening,
    },
    tells,
  )
  .run(resources.host.workers());
  let Ok(next_fonts) = resources.fonts.for_draw_thread();
  resources.next_fonts = Some(next_fonts);

  match started {
    Ok((shut, drawing)) => Ok((shut, drawing, done)),
    Err(fault) => {
      let Ok(()) = done();
      Err(fault)
    }
  }
}

fn retain_opening(
  who: &'static str,
  prepared: &mpsc::Receiver<surface::PreparedCard>,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  match prepared.try_recv() {
    Ok(frame) => resources.keep_prepared(who, frame),
    Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => {
      console_core_logging::trace!("{who} did not retain its first frame");
      Ok(())
    }
  }
}

fn replace_visible(
  up: &mut Option<Up>,
  mut incoming: Up,
  request: &LeftOpen,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  let Ok(()) = nothing_is_up(up, resources.host);
  let Ok(()) = incoming.owner.report(Progress::Visible);
  *up = Some(incoming);
  resources.remember(Some(request))
}

fn failed_opening(
  incoming: Up,
  request: LeftOpen,
  program: InternalProgram,
  (fault, recovery): (DrawingError, opening::Recovery),
  host: &mut impl Host,
) -> Result<(), Never> {
  console_core_logging::warn!("{} did not present its first frame: {fault:?}", request.who);
  let Ok(()) = finish(incoming, Finish::Unpresented(fault), host);

  match recovery {
    opening::Recovery::Launch => {
      left_open::run_launch(left_open::started(program, request.arguments))
    }
    opening::Recovery::Report => Ok(()),
  }
}

fn replenish(resources: &mut PanelResources<'_, impl Host>) -> Result<(), Never> {
  match resources.connection.as_mut() {
    Some(spare) => spare.replenish(),
    None => Ok(()),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrawingError {
  Discarded,
  Unavailable,
  Cancelled,
  Timeout,
  Disconnected,
}

fn drawing_ended(fault: DrawingError) -> Result<Progress, Never> {
  Ok(match fault {
    DrawingError::Cancelled => Progress::Gone,
    DrawingError::Discarded
    | DrawingError::Unavailable
    | DrawingError::Timeout
    | DrawingError::Disconnected => Progress::Failed,
  })
}

fn first_drawing(
  received: Result<surface::Drawing, RecvTimeoutError>,
) -> Result<(), DrawingError> {
  let frame = received.map_err(DrawingError::from)?;

  match frame {
    surface::Drawing::Presented => Ok(()),
    surface::Drawing::Discarded => Err(DrawingError::Discarded),
    surface::Drawing::Unavailable => Err(DrawingError::Unavailable),
    surface::Drawing::Cancelled => Err(DrawingError::Cancelled),
  }
}

impl From<RecvTimeoutError> for DrawingError {
  fn from(error: RecvTimeoutError) -> Self {
    match error {
      RecvTimeoutError::Timeout => Self::Timeout,
      RecvTimeoutError::Disconnected => Self::Disconnected,
    }
  }
}

type DrawingTurn = console_core_state_machine::SingleTransition<opening::State, opening::Work>;

fn receive_frame(
  turn: DrawingTurn,
  drawn: &mpsc::Receiver<surface::Drawing>,
  host: &mut impl Host,
) -> Result<DrawingTurn, Never> {
  match turn.effect {
    Some(opening::Work::Wait(span)) => {
      let received = host::drawing_within(drawn, span).run(host);
      Opening::handle(turn.state, opening::Request::Frame(first_drawing(received)))
    }
    Some(
      opening::Work::Acquire
      | opening::Work::Duplicate
      | opening::Work::Dismiss
      | opening::Work::Launch
      | opening::Work::Replace
      | opening::Work::Reject(..),
    )
    | None => Ok(turn),
  }
}

#[must_use = "this effect does nothing until it is run"]
fn wait_for_drawing<Dependency: Host>(
  drawn: &mpsc::Receiver<surface::Drawing>,
  patience: Duration,
  initial: opening::State,
) -> impl Effect<(), (DrawingError, opening::Recovery), Dependency> {
  move |host: &mut Dependency| {
    let Ok(began) = run_shared(monotonic_time(), host);
    let ended = console_core_iteration::iterate((host, initial), |(waiting, state)| {
      let Ok(now) = run_shared(monotonic_time(), waiting);
      let remaining = patience.within_limits_subtract(now.time_since_or_zero(began));
      let Ok(turn) = Opening::handle(state, opening::Request::TimeLeft(remaining));
      let Ok(reply) = receive_frame(turn, drawn, waiting);

      Ok(match reply.effect {
        Some(opening::Work::Replace) => Step::Halt(Ok(())),
        Some(opening::Work::Reject(fault, recovery)) => Step::Halt(Err((fault, recovery))),
        None => Step::Again((waiting, reply.state)),
        Some(
          opening::Work::Wait(_)
          | opening::Work::Acquire
          | opening::Work::Duplicate
          | opening::Work::Dismiss
          | opening::Work::Launch,
        ) => Step::Halt(Err((DrawingError::Cancelled, opening::Recovery::Report))),
      })
    });

    ended
      .map_err(|_endless| (DrawingError::Timeout, opening::Recovery::Report))
      .flatten()
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Word {
  Close,
  Closed,
  None,
}

fn a_word(up: &mut Option<Up>) -> Result<Word, Never> {
  let up_3 = match up {
    Some(up_2) => up_2,
    None => return Ok(Word::None),
  };

  check_up(up_3)
}

fn check_up(up_3: &mut Up) -> Result<Word, Never> {
  let (reader, closing) = match &mut up_3.owner {
    Owner::StandIn {
      reader, closing, ..
    } => (reader, closing),
    Owner::Resident { .. } => return Ok(Word::None),
  };

  let Ok(frame) = incoming_frame(reader, closing);

  Ok(match frame {
    Frame::Closed => Word::Closed,
    Frame::Waiting => Word::None,
    Frame::Ready => {
      let Ok(word) = check_closing(closing);
      let Ok(()) = closing.clear();

      word
    }
  })
}

fn check_closing(closing: &mut Line) -> Result<Word, Never> {
  let Ok(bytes) = closing.bytes();
  Ok(match std::str::from_utf8(bytes) {
    Ok(line) => match Equality::from(line.trim() == CLOSE) {
      Equality::Equal => Word::Close,
      Equality::Unequal => Word::None,
    },
    Err(_invalid_utf8) => Word::Closed,
  })
}

fn nothing_is_up(up: &mut Option<Up>, host: &mut impl Host) -> Result<(), Never> {
  let up_3 = match up.take() {
    Some(up_2) => up_2,
    None => return Ok(()),
  };

  finish(up_3, Finish::Presented, host)
}

#[doc = "The write end reports ERR when the drawing thread releases the last reader, even before polling."]
#[must_use = "this effect does nothing until it is run"]
fn wait_for_close<Dependency: MonotonicClock<Instant = Instant> + Polling>(
  monitor: &OwnedFd,
  budget: closing::Budget,
) -> impl Effect<closing::Decision, Never, Dependency> {
  move |host: &mut Dependency| {
    let Ok(began) = run_shared(monotonic_time(), host);
    let Ok(started) = Closing::initialize(&budget, None);
    let waited = console_core_iteration::iterate((host, started), |(waiting, turn)| {
      let request = match turn.effect {
        Some(closing::Work::Measure) => {
          let Ok(now) = run_shared(monotonic_time(), waiting);
          closing::Request::Elapsed(now.time_since_or_zero(began))
        }
        Some(closing::Work::Wait(remaining)) => {
          let Ok(wake) = poll_lifetime(monitor, remaining).run(waiting);
          wake
        }
        None => return Ok(Step::Halt(turn.state)),
      };
      let Ok(next) = Closing::handle(turn.state, request);
      Ok(Step::Again((waiting, next)))
    });

    match waited {
      Ok(Closing::Ended(decision)) => Ok(decision),
      Ok(Closing::Measuring(_) | Closing::Waiting(..)) | Err(console_core_iteration::Endless) => {
        budget.finished.expired()
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn poll_lifetime<Dependency: Polling>(
  monitor: &OwnedFd,
  remaining: Duration,
) -> impl Effect<closing::Request, Never, Dependency> {
  move |host: &mut Dependency| {
    let mut watch = [WatchSource::from((monitor, Conditions::EMPTY))];
    Ok(
      match descriptor_wait::wait(&mut watch, Some(remaining)).run(host) {
        Ok(wake) => closing::Request::Woke(wake),
        Err(fault) => {
          console_core_logging::warn!("waiting for the panel to close: {fault}");
          closing::Request::Failed
        }
      },
    )
  }
}

fn finish(mut up: Up, finished: Finish, host: &mut impl Host) -> Result<(), Never> {
  let Ok(timing) = LocalTiming::run(console_program_response_times::Waiting::here(
    console_program_response_times::Wait {
      who: &up.who,
      what: "closing",
    },
  ));
  let Ok(()) = up.shut.shut();
  let budget = closing::Budget {
    finished,
    patience: CLOSE_PATIENCE,
  };
  let Ok(decision) = wait_for_close(&up.while_it_is_up, budget).run(host);

  match decision {
    closing::Decision::Finalize(progress) => {
      let Ok(()) = finalize(&up.who, up.drawing, up.done, timing, host);
      up.owner.report(progress)
    }
    closing::Decision::Abandon(report) => {
      console_core_logging::warn!("the {} surface did not close before its deadline", up.who);

      match report {
        Some(progress) => up.owner.report(progress),
        None => Ok(()),
      }
    }
  }
}

fn finalize(
  who: &str,
  drawing: Worker,
  done: Option<Finalizer>,
  mut timing: console_program_response_times::Waiting,
  host: &mut impl Host,
) -> Result<(), Never> {
  match host.workers().join(drawing) {
    Ok(()) => {}
    Err(_worker_panicked) => console_core_logging::warn!("the {who} surface worker panicked"),
  }

  let Ok(()) = LocalTiming::run(timing.mark("drawing"));

  match done {
    Some(finalizer) => {
      let Ok(()) = finalizer();
    }
    None => {}
  }

  let Ok(()) = LocalTiming::run(timing.mark("finishing"));
  LocalTiming::run(timing.finish())
}

fn say(writer: &UnixStream, progress: Progress) -> Result<(), Never> {
  let Ok(word) = progress.word();
  let frame = format!("{word}\n");

  match run_shared(unix_stream::write_available(frame.as_bytes()), writer) {
    Ok(()) => {}
    Err(_cannot_finish_frame) => {
      let _closed = run_shared(
        unix_stream::close_direction(std::net::Shutdown::Both),
        writer,
      );
    }
  }

  Ok(())
}

fn drawn_by_hand(who: &str, arguments: &[String]) -> Result<ExitCode, Never> {
  let Ok(known) = one(who);

  let known_3 = match known {
    Some(known_2) => known_2,
    None => {
      console_core_logging::warn!("nothing here draws {who:?}");

      return Ok(ExitCode::FAILURE);
    }
  };

  let Ok(refusing) = refusal(&known_3.command, arguments);

  match refusing {
    Some(code) => return Ok(code),
    None => {}
  }

  let Ok(card) = (known_3.card)(arguments);
  let Ok(()) = surface::drawn_here(who, card);

  Ok(ExitCode::SUCCESS)
}

#[must_use = "this effect does nothing until it is run"]
pub fn asked_for<
  Sockets: Connector + Listeners,
  Places: Locations,
  Files: FileSystem,
  Service: Host,
>(
  arguments: &[String],
) -> impl Effect<ExitCode, Never, (Sockets, Places, Files, Service)> {
  move |services: &mut (Sockets, Places, Files, Service)| {
    let Ok(refusing) = refusal(&COMMAND, arguments);

    match refusing {
      Some(code) => return Ok(code),
      None => {}
    }

    match arguments.split_first() {
      None => {
        let Ok(()) = serve().run(services);

        Ok(ExitCode::SUCCESS)
      }
      Some((who, rest)) => drawn_by_hand(who, rest),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::LocalFiles;
  use console_operating_system::unix_stream::LocalSocket;
  use host::LocalHost;
  use std::error::Error;
  use std::io::Write;

  #[test]
  fn prepared_task_manager_is_only_reused_for_an_unqualified_open() {
    assert_eq!(
      fixed_identity(InternalProgram::TaskManager, &[]),
      Ok(Some(console_application_task_manager::OPENING))
    );
    assert_eq!(
      fixed_identity(InternalProgram::TaskManager, &["selection".to_owned()]),
      Ok(None)
    );
  }

  #[test]
  fn every_panel_routes_its_name_and_path_to_the_same_process() {
    for panel in PANELS {
      let Ok(name) = panel.program.name();
      let Ok(path) = panel.program.path();
      let arguments: Vec<String> = (panel.program == InternalProgram::Update)
        .then(|| console_deployment_device::update_menu::PROMPT_ARGUMENT.to_owned())
        .into_iter()
        .collect();
      let Ok(route) = handoff::placement_for(panel.program, &arguments);
      assert!(route.is_some(), "missing route for {}", panel.who);
      let expected = (route == Some(Placement::Resident)).then_some(panel.who);
      assert_eq!(handoff::resident_panel(name, &arguments), Ok(expected));
      assert_eq!(handoff::resident_panel(path, &arguments), Ok(expected));
      assert_eq!(refusal(&panel.command, &arguments), Ok(None));
    }
  }

  #[test]
  fn notification_history_opens_in_the_private_panel() -> Result<(), Box<dyn Error>> {
    let Ok(found) = one("notifications-panel");
    let panel = found.ok_or("missing notifications panel")?;
    let arguments = ["Earlier".to_owned()];

    assert_eq!(panel.program, InternalProgram::NotificationsPanel);
    assert_eq!(refusal(&panel.command, &arguments), Ok(None));
    assert_eq!(
      handoff::placement_for(panel.program, &arguments),
      Ok(Some(Placement::OwnProcess))
    );
    let Ok(door) = (panel.door)(&arguments);
    assert_eq!(door.name, "notifications Earlier");

    Ok(())
  }

  #[test]
  fn startup_retires_a_stale_socket_and_preserves_other_paths() -> Result<(), Box<dyn Error>> {
    let fresh = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("panel-socket-startup"),
    )?;
    let socket = fresh.join("panels.sock");
    let stale = console_operating_system::unix_stream::LocalSocket::run(
      console_operating_system::unix_stream::bind(&socket),
    )?;
    drop(stale);

    let recovered = no_one_is_there(&socket, &mut LocalSocket, &mut LocalFiles)?;
    assert_eq!(recovered, Free::Yes);

    let listening = console_operating_system::unix_stream::LocalSocket::run(
      console_operating_system::unix_stream::bind(&socket),
    )?;
    let occupied = no_one_is_there(&socket, &mut LocalSocket, &mut LocalFiles)?;
    assert_eq!(occupied, Free::Occupied);
    drop(listening);
    check_remove_socket(&socket)
  }

  #[cfg(test)]
  fn check_remove_socket(socket: &Path) -> Result<(), Box<dyn Error>> {
    remove_socket(socket, &mut LocalFiles)?;

    LocalFiles::run(console_operating_system_atomic_writes::whole_without_overwriting(
      socket, b"other",
    ))
    .map_err(io::Error::other)?;
    let refused = no_one_is_there(socket, &mut LocalSocket, &mut LocalFiles);
    let metadata = LocalFiles::run(filesystem::link_metadata(socket))?;

    assert!(matches!(refused, Err(_not_a_socket)));
    assert!(metadata.is_file());

    Ok(())
  }

  #[test]
  fn only_a_presented_frame_completes_drawing() {
    assert_eq!(first_drawing(Ok(surface::Drawing::Presented)), Ok(()));
    assert_eq!(
      first_drawing(Ok(surface::Drawing::Discarded)),
      Err(DrawingError::Discarded)
    );
    assert_eq!(
      first_drawing(Ok(surface::Drawing::Unavailable)),
      Err(DrawingError::Unavailable)
    );
    assert_eq!(
      first_drawing(Ok(surface::Drawing::Cancelled)),
      Err(DrawingError::Cancelled)
    );
    assert_eq!(
      first_drawing(Err(RecvTimeoutError::Timeout)),
      Err(DrawingError::Timeout)
    );
    assert_eq!(
      first_drawing(Err(RecvTimeoutError::Disconnected)),
      Err(DrawingError::Disconnected)
    );
    assert_eq!(drawing_ended(DrawingError::Cancelled), Ok(Progress::Gone));
    assert_eq!(
      drawing_ended(DrawingError::Unavailable),
      Ok(Progress::Failed)
    );
    assert_eq!(drawing_ended(DrawingError::Timeout), Ok(Progress::Failed));
  }

  #[test]
  fn a_superseded_frame_waits_for_the_replacement_to_be_presented() -> Result<(), Box<dyn Error>>
  {
    let (report, drawing) = mpsc::sync_channel(2);

    report.send(surface::Drawing::Discarded)?;
    report.send(surface::Drawing::Presented)?;

    assert_eq!(
      wait_for_drawing(
        &drawing,
        picker::COMING,
        opening::State::Drawing {
          visible: None,
          incoming: opening::Owner::StandIn
        }
      )
      .run(&mut LocalHost::default()),
      Ok(())
    );

    Ok(())
  }

  #[test]
  fn an_unpresented_frame_cannot_finish_after_its_deadline() {
    let (_report, drawing) = mpsc::sync_channel(1);
    assert_eq!(
      wait_for_drawing(
        &drawing,
        Duration::ZERO,
        opening::State::Drawing {
          visible: None,
          incoming: opening::Owner::StandIn
        }
      )
      .run(&mut LocalHost::default()),
      Err((DrawingError::Timeout, opening::Recovery::Report))
    );
  }

  #[test]
  fn a_close_read_ahead_of_its_turn_is_handled_before_another_open() -> Result<(), Box<dyn Error>>
  {
    let fresh = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("panels-buffered-close"),
    )?;
    let at = fresh.join("panels.sock");
    let listening = console_operating_system::unix_stream::LocalSocket::run(
      console_operating_system::unix_stream::bind(&at),
    )?;
    let _another_open = console_operating_system::unix_stream::LocalSocket::run(
      console_operating_system::unix_stream::connect(at.as_ref()),
    )?;
    check_listening(&listening)
  }

  #[cfg(test)]
  fn check_listening(listening: &UnixListener) -> Result<(), Box<dyn Error>> {
    let (asked_by, mut asker) = UnixStream::pair()?;

    asker.write_all(b"open launcher\nclose\n")?;

    asked_by.set_read_timeout(Some(CLOSE_PATIENCE))?;
    let mut reader = BufReader::new(asked_by);
    let Ok(mut frame) = Line::new(REQUEST_BYTES, LineEnding::Required);
    let opening = frame.read().run(&mut reader)?;
    assert_eq!(opening, Some(b"open launcher".as_slice()));

    let (while_it_is_up, _still_up) = console_operating_system_descriptors::transfer_pipe()?;
    let heard = wait_for_request(
      (listening, None),
      None,
      Some(Descriptors {
        panel: Some(reader.get_ref().as_fd()),
        gone: while_it_is_up.as_fd(),
        pending: reader.buffer(),
      }),
      &mut Inbox::default(),
    )
    .run(&mut LocalHost::default());

    assert_eq!(heard, Ok(PanelRequest::Panel(PanelEvent::Message)));

    Ok(())
  }

  #[test]
  fn a_panel_that_put_itself_away_is_gone_without_a_word_from_whoever_asked_for_it()
  -> Result<(), Box<dyn Error>> {
    let fresh = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("panels-gone"),
    )?;
    let at = fresh.join("panels.sock");
    let listening = console_operating_system::unix_stream::LocalSocket::run(
      console_operating_system::unix_stream::bind(&at),
    )?;
    let (asked_by, _still_waiting) = UnixStream::pair()?;
    let (while_it_is_up, told_when_it_is_not) =
      console_operating_system_descriptors::transfer_pipe()?;

    drop(told_when_it_is_not);

    let heard = wait_for_request(
      (&listening, None),
      None,
      Some(Descriptors {
        panel: Some(asked_by.as_fd()),
        gone: while_it_is_up.as_fd(),
        pending: &[],
      }),
      &mut Inbox::default(),
    )
    .run(&mut LocalHost::default());
    remove_socket(&at, &mut LocalFiles)?;

    assert_eq!(
      heard,
      Ok(PanelRequest::Panel(PanelEvent::Gone)),
      "B put the panel away and the program that asked for it is still waiting to hear so; \
             reading a word from it instead is a host stuck until the next press, which then \
             closes a menu that is not there rather than opening one"
    );

    Ok(())
  }

  struct RequestClock {
    now: Instant,
    waited: Option<(u64, Option<Duration>)>,
  }

  impl MonotonicClock for RequestClock {
    type Instant = Instant;

    fn now(&self) -> Result<Instant, Never> {
      Ok(self.now)
    }
  }

  impl Polling for RequestClock {
    fn wait(
      &mut self,
      descriptors: &mut [WatchSource<'_>],
      timeout: Option<Duration>,
    ) -> io::Result<Wake> {
      let Ok(count) = fixed_index(descriptors.len());
      self.waited = Some((count, timeout));

      Ok(Wake::TimedOut)
    }
  }

  fn deadline_listener()
  -> Result<(std::path::PathBuf, std::path::PathBuf, UnixListener), Box<dyn Error>> {
    use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

    let directory = LocalTemporaryDirectories::run(private("panel-request-deadline"))?;
    let address = directory.join("panels.sock");
    let listener = LocalSocket::run(unix_stream::bind(&address))?;
    let listening = nonblocking(&address, listener, &mut LocalSocket, &mut LocalFiles)?;
    Ok((directory, address, listening))
  }

  impl RequestClock {
    fn advance_to(&mut self, began: Instant, offset: Duration) -> Result<(), Box<dyn Error>> {
      let now = began
        .checked_add(offset)
        .ok_or("test clock cannot advance")?;
      self.now = now;
      Ok(())
    }

    fn accept(
      &self,
      address: &Path,
      listener: &UnixListener,
      pending: &mut Inbox<Incoming>,
    ) -> io::Result<UnixStream> {
      let peer = LocalSocket::run(unix_stream::connect(address))?;
      let Ok(()) = accept_pending(pending, listener, &mut LocalSocket, self);
      Ok(peer)
    }
  }

  #[test]
  fn an_expired_open_leaves_the_queue_before_the_next_request_wait() -> Result<(), Box<dyn Error>>
  {
    use console_operating_system_waiting::clock::SystemMonotonicClock;

    let (directory, address, listening) = deadline_listener()?;
    let Ok(began) = SystemMonotonicClock::observe();
    let gap = Duration::from_millis(500);
    let mut clock = RequestClock {
      now: began,
      waited: None,
    };
    let mut pending = Inbox::default();

    let _older = clock.accept(&address, &listening, &mut pending)?;
    clock.advance_to(began, gap)?;
    let _newer = clock.accept(&address, &listening, &mut pending)?;
    let Ok(before) = pending.peers();
    assert_eq!(before.count(), 2);

    clock.advance_to(began, REQUEST_TIME)?;
    let Ok(heard) =
      wait_for_request((&listening, None), None, None, &mut pending).run(&mut clock);
    drop(listening);

    assert_eq!(heard, PanelRequest::None);
    let Ok(after) = pending.peers();
    assert_eq!(after.count(), 1);
    assert_eq!(clock.waited, Some((2, Some(gap))));

    LocalFiles::run(filesystem::remove_folder_tree(&directory)).map_err(Into::into)
  }

  #[test]
  fn a_partial_panel_request_survives_while_a_second_peer_is_read() -> io::Result<()> {
    let (older, mut stalled) = console_operating_system_descriptors::notification_pipe()?;
    let (newer, mut healthy) = console_operating_system_descriptors::notification_pipe()?;
    let mut first = BufReader::new(older);
    let mut second = BufReader::new(newer);
    let Ok(mut partial) = Line::new(REQUEST_BYTES, LineEnding::Required);
    let Ok(mut complete) = Line::new(REQUEST_BYTES, LineEnding::Required);

    stalled.write_all(b"dis")?;
    assert!(matches!(
      incoming_frame(&mut first, &mut partial),
      Ok(Frame::Waiting)
    ));
    assert!(matches!(
      incoming_frame(&mut first, &mut partial),
      Ok(Frame::Waiting)
    ));
    healthy.write_all(b"dismiss\n")?;
    assert!(matches!(
      incoming_frame(&mut second, &mut complete),
      Ok(Frame::Ready)
    ));

    stalled.write_all(b"miss\n")?;
    assert!(matches!(
      incoming_frame(&mut first, &mut partial),
      Ok(Frame::Ready)
    ));
    let Ok(older_frame) = partial.bytes();
    let Ok(newer_frame) = complete.bytes();
    assert_eq!(older_frame, newer_frame);

    Ok(())
  }

  #[test]
  fn every_panel_is_named_once() {
    let mut named: Vec<&str> = PANELS.iter().map(|panel| panel.who).collect();

    named.sort_unstable();
    let mut once = named.clone();
    once.dedup();

    assert_eq!(once, named, "two entries answering to one name: {named:?}");
  }

  #[test]
  fn a_panel_is_found_by_the_name_someone_types() {
    let Ok(found) = one("launcher");

    assert!(
      found.is_some(),
      "the menu is on a button, a paddle, a key and the bar"
    );

    let Ok(nothing) = one("console-panels");

    assert!(
      nothing.is_none(),
      "the host is not a panel it can be asked to draw"
    );
  }

  #[test]
  fn a_panel_left_open_is_put_back_by_starting_the_program_that_asks_for_it() {
    for panel in PANELS {
      let Ok(program) = panel.program.name();
      let leaf = match panel.who.strip_prefix("console-") {
        Some(name) => name,
        None => panel.who,
      };

      assert!(
        matches!(
          (
            program == panel.who,
            program.strip_prefix("console-application-") == Some(leaf)
          ),
          (true, _) | (_, true)
        ),
        "a restart would start the wrong program to put {} back",
        panel.who
      );
    }
  }

  #[test]
  fn every_name_here_is_the_program_a_road_in_already_names() {
    for panel in PANELS {
      assert!(!panel.who.is_empty());
      assert!(
        !panel.who.contains('/'),
        "{}: a namespace is a name, not a path",
        panel.who
      );
    }
  }

  #[test]
  fn close_wait_observes_the_lifetime_without_a_timer_tick() -> io::Result<()> {
    let mut host = LocalHost::default();
    let DrawingLifetime { monitor, drawing } = host.drawing_lifetime()?;
    let budget = closing::Budget {
      finished: Finish::Presented,
      patience: Duration::ZERO,
    };
    let Ok(pending) = wait_for_close(&monitor, budget).run(&mut host);
    assert_eq!(pending, closing::Decision::Abandon(None));
    drop(drawing);
    let Ok(stopped) = wait_for_close(&monitor, budget).run(&mut host);
    assert_eq!(stopped, closing::Decision::Finalize(Progress::Gone));
    Ok(())
  }

  #[test]
  fn a_panel_hears_it_is_put_away_while_a_program_it_started_is_still_running()
  -> Result<(), Box<dyn Error>> {
    let DrawingLifetime { monitor, drawing } = LocalHost::default().drawing_lifetime()?;
    use console_device_external_programs::ExternalCommand as _;
    let Ok(mut staying) = console_device_external_programs::Program::Sh.command();
    staying.stdin(std::process::Stdio::piped());
    let mut started =
      console_program_lifetime::Effect::run(console_program_lifetime::let_go(), &mut staying)?;

    drop(monitor);
    console_operating_system_descriptors::nonblocking(&drawing)?;

    let Ok(heard) = prepare_heard(&drawing);

    let Ok(input) = started.take_stdin();
    drop(input);
    let status = console_program_lifetime::LocalChildren::run(started.wait())?;

    assert!(
      status.success(),
      "the shell did not finish on EOF: {status}"
    );

    assert_eq!(
      heard, "put away",
      "an app the panel started kept the pipe open, so the panel never hears it was put away"
    );

    Ok(())
  }

  #[cfg(test)]
  fn prepare_heard(drawing: &OwnedFd) -> core::result::Result<&str, Never> {
    let mut said = [0_u8; 1];
    Ok(
      match console_operating_system_descriptors::read_available(drawing, &mut said) {
        Ok(0) => "put away",
        Ok(_a_byte) => "told something",
        Err(_still_open) => "nothing yet",
      },
    )
  }
}
