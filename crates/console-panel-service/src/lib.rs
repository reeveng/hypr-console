//! The resident host for Console panels.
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
//! The host prepares one font catalog for the next opening while the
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
use console_response_times::LocalTiming;
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Instant;

use console_operating_system_descriptors::{Conditions, WatchSource};

use console_concurrency::{Worker, Workers};
use console_core_arguments::{Command, Operands};
use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_bounded_reads::{Line, LineEnding, LinePart, ReadError};
use console_core_internal_programs::InternalProgram;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_places::Locations;
use console_panel_user_interface::card::{Card, Door, Finalizer, refusal};
use console_panel_user_interface::completion::Progress;
use console_panel_user_interface::handoff::{self, CLOSE, HostRequest, REQUEST_BYTES, Request};
use console_panel_user_interface::left_open::{self, Journal, LeftOpen};
use console_panel_user_interface::picker::{self, Again, ResidentLease};
use console_panel_user_interface::surface;
use console_panel_user_interface::tasks::{self, InProgress};
use console_waiting::Outcome;
use host::{DrawingLifetime, Host};

mod connection;
#[doc = "Uses no services."]
mod opening;
use console_core_state_machine::SingleEffectMachine;
use opening::Opening;
pub mod host;
pub mod notification_panel;
mod notification_rows;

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
    who: console_launcher::WHO,
    command: console_launcher::COMMAND,
    card: console_launcher::card,
    door: console_launcher::door,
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
    who: notification_panel::WHO,
    command: notification_panel::COMMAND,
    card: notification_panel::card,
    door: notification_panel::door,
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
    who: console_device::update_menu::WHO,
    command: console_device::update_menu::COMMAND,
    card: console_device::update_menu::card,
    door: console_device::update_menu::door,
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
  fonts: surface::FontCatalog,
  next_fonts: Option<surface::FontCatalog>,
  journal: Option<Journal>,
  prepared: VecDeque<(&'static str, surface::PreparedCard)>,
  connection: Option<connection::Spare>,
  host: &'host mut Service,
}

impl<Service> PanelResources<'_, Service> {
  fn take_fonts(&mut self) -> Result<surface::FontCatalog, Never> {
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
  startup_fonts: surface::FontCatalog,
  startup_tasks: InProgress,
  workers: &mut impl Workers<StartError = io::Error>,
) -> Result<Option<connection::Spare>, Never> {
  Ok(
    match connection::Spare::start(
      || surface::Connected::run(surface::Connected::open()),
      move |connection| {
        let Ok(catalog) = startup_fonts.for_draw_thread();
        connection.prepare_fixed(
          catalog,
          startup_tasks.clone(),
          &[
            (console_launcher::WHO, console_launcher::card),
            (
              console_application_calculator::WHO,
              console_application_calculator::local::card,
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

fn serve_with(
  sockets: &mut (impl Connector + Listeners),
  places: &mut impl Locations,
  files: &mut impl FileSystem,
  host: &mut impl Host,
) -> Result<(), Never> {
  let Ok(where_) = handoff::where_().run(places);

  let at = match where_ {
    Some(at) => at,
    None => {
      console_core_logging::warn!("XDG_RUNTIME_DIR names nothing, so there is nowhere to listen");

      return Ok(());
    }
  };

  match no_one_is_there(&at, sockets, files) {
    Ok(Free::Occupied) => {
      console_core_logging::info!("{} is answering already", at.display());

      return Ok(());
    }
    Ok(Free::Yes) => {}
    Err(fault) => {
      console_core_logging::warn!("{}: {fault}", at.display());

      return Ok(());
    }
  }

  let listening = match unix_stream::bind(&at).run(sockets) {
    Ok(listening) => listening,
    Err(fault) => {
      console_core_logging::warn!("{}: {fault}", at.display());

      return Ok(());
    }
  };

  match unix_stream::listener_mode(&listening, unix_stream::Mode::Nonblocking).run(sockets) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("the panel listener could not be made nonblocking: {fault}");

      return clean_socket(&at, files);
    }
  }

  let Ok(stopping) = host.shutdown_signal();

  let kept = match console_actor::boot::<tasks::Tasks, _>(()).run(host.workers()) {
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
  let Ok(resident) = listen_for_resident(sockets, places, files);

  console_core_logging::info!("holding the panels, listening at {}", at.display());

  let Ok(()) = put_back();
  let held_until_stopped = console_core_iteration::iterate(
    (None::<Up>, &mut resources, VecDeque::new(), sockets),
    |(mut up, held_resources, mut pending, sockets_2)| {
      let held = up.as_ref().map(|up_2| {
        let Ok(reader) = up_2.owner.reader();

        Descriptors {
          panel: reader.map(|connection| connection.get_ref().as_fd()),
          gone: up_2.while_it_is_up.as_fd(),
          pending: reader.map_or(&[], BufReader::buffer),
        }
      });
      let Ok(gone) = wait_for_request(
        (&listening, resident.as_ref().map(|(_, socket)| socket)),
        stopping.as_ref(),
        held,
        &mut pending,
      )
      .run(held_resources.host);

      match gone {
        PanelRequest::ToStop => {
          let Ok(()) = nothing_is_up(&mut up, held_resources.host);

          return Ok(Step::Halt(()));
        }
        PanelRequest::ForAPanel => {
          let Ok(()) = accept_pending(&mut pending, &listening, sockets_2, held_resources.host);
        }
        PanelRequest::FromResident => match resident.as_ref() {
          Some((_, socket)) => {
            let Ok(()) = accept_pending(&mut pending, socket, sockets_2, held_resources.host);
          }
          None => {}
        },
        PanelRequest::Incoming(position) => {
          let Ok(()) = read_incoming(&mut pending, &mut up, position, held_resources);
        }
        PanelRequest::ByThePanel => {
          let Ok(said) = a_word(&mut up);

          match said {
            Word::Close | Word::Closed => {
              let Ok(()) = nothing_is_up(&mut up, held_resources.host);
            }
            Word::None => {}
          }
        }
        PanelRequest::PanelGone => {
          let Ok(()) = nothing_is_up(&mut up, held_resources.host);
          let Ok(()) = held_resources.remember(None);
        }
        PanelRequest::None => {}
      }

      Ok(Step::Again((up, held_resources, pending, sockets_2)))
    },
  );

  let Ok(()) = serve_held_until_stopped(held_until_stopped);

  let Ok(()) = clean_socket(&at, files);

  match resident {
    Some((path, _socket)) => {
      let Ok(()) = clean_socket(&path, files);
    }
    None => {}
  }

  match resources.journal {
    Some(journal) => {
      let Ok(()) = journal.close();
    }
    None => {}
  }

  kept.scope.close().run(resources.host.workers())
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

fn listen_for_resident(
  sockets: &mut (impl Connector + Listeners),
  places: &mut impl Locations,
  files: &mut impl FileSystem,
) -> Result<Option<(std::path::PathBuf, UnixListener)>, Never> {
  let Ok(address) = handoff::resident_where().run(places);
  let at = match address {
    Some(at) => at,
    None => return Ok(None),
  };
  let listening = match no_one_is_there(&at, sockets, files) {
    Ok(Free::Yes) => unix_stream::bind(&at).run(sockets),
    Ok(Free::Occupied) => Err(io::Error::from(io::ErrorKind::AddrInUse)),
    Err(fault) => Err(fault),
  };
  let listener = match listening {
    Ok(listener) => listener,
    Err(fault) => {
      console_core_logging::warn!("listening for resident panel requests: {fault}");

      return Ok(None);
    }
  };

  Ok(
    match unix_stream::listener_mode(&listener, unix_stream::Mode::Nonblocking).run(sockets) {
      Ok(()) => Some((at, listener)),
      Err(fault) => {
        console_core_logging::warn!("making the resident panel socket nonblocking: {fault}");
        let Ok(()) = clean_socket(&at, files);

        None
      }
    },
  )
}

fn put_back() -> Result<(), Never> {
  let Ok(left) = left_open::LocalNotes::run(console_panel_user_interface::left_open::load());

  let left_3 = match left {
    Some(left_2) => left_2,
    None => return Ok(()),
  };

  let Ok(known) = one(&left_3.who);

  match known {
    Some(known_2) => left_open::run_launch(console_panel_user_interface::left_open::started(
      known_2.program,
      left_3.arguments,
    )),
    None => {
      console_core_logging::warn!("{:?} was left open and nothing here draws it", left_3.who);

      Ok(())
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelRequest {
  ForAPanel,
  FromResident,
  Incoming(u64),
  ByThePanel,
  PanelGone,
  ToStop,
  None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watching {
  Door,
  Resident,
  Incoming(u64),
  Stopping,
  Panel,
  Gone,
}

struct Descriptors<'a> {
  panel: Option<BorrowedFd<'a>>,
  gone: BorrowedFd<'a>,
  pending: &'a [u8],
}

struct Incoming {
  reader: BufReader<UnixStream>,
  frame: Line,
  expires: Instant,
}

#[must_use = "this effect does nothing until it is run"]
fn wait_for_request<'wait, Dependency: MonotonicClock<Instant = Instant> + Polling>(
  listeners: (&'wait UnixListener, Option<&'wait UnixListener>),
  stopping: Option<&'wait OwnedFd>,
  up: Option<Descriptors<'wait>>,
  pending: &'wait mut VecDeque<Incoming>,
) -> impl Effect<PanelRequest, Never, Dependency> {
  move |host: &mut Dependency| wait_for_request_with(listeners, stopping, up, pending, host)
}

fn wait_for_request_with(
  (listening, resident): (&UnixListener, Option<&UnixListener>),
  stopping: Option<&OwnedFd>,
  up: Option<Descriptors<'_>>,
  pending: &mut VecDeque<Incoming>,
  host: &mut (impl MonotonicClock<Instant = Instant> + Polling),
) -> Result<PanelRequest, Never> {
  let Ok(now) = run_shared(monotonic_time(), host);
  pending.retain(|request| request.expires > now);

  let buffered = up.as_ref().and_then(|link| {
    link
      .pending
      .contains(&b'\n')
      .then_some(PanelRequest::ByThePanel)
  });

  match buffered {
    Some(request) => return Ok(request),
    None => {}
  }

  let mut which = Vec::new();
  let mut watch = Vec::new();

  match stopping {
    Some(stopping_2) => {
      which.push(Watching::Stopping);
      watch.push(WatchSource::from((
        stopping_2.as_fd(),
        Conditions::READABLE,
      )));
    }
    None => {}
  }

  match up {
    Some(up_3) => {
      which.push(Watching::Gone);
      watch.push(WatchSource::from((up_3.gone, Conditions::READABLE)));

      match up_3.panel {
        Some(panel) => {
          which.push(Watching::Panel);
          watch.push(WatchSource::from((panel, Conditions::READABLE)));
        }
        None => {}
      }
    }
    None => {}
  }

  for (at, request) in pending.iter().enumerate() {
    let Ok(position) = fixed_index(at);
    which.push(Watching::Incoming(position));
    watch.push(WatchSource::from((
      request.reader.get_ref(),
      Conditions::READABLE,
    )));
  }

  let Ok(count) = fixed_index(pending.len());

  match ::core::cmp::PartialOrd::partial_cmp(&(count), &(PENDING_REQUESTS)) {
    Some(::core::cmp::Ordering::Less) => {
      which.push(Watching::Door);
      watch.push(WatchSource::from((listening, Conditions::READABLE)));

      match resident {
        Some(socket) => {
          which.push(Watching::Resident);
          watch.push(WatchSource::from((socket, Conditions::READABLE)));
        }
        None => {}
      }
    }
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
  }

  let next_expiry = pending.iter().map(|request| request.expires).min();
  let timeout = next_expiry.map(|expires| expires.time_since_or_zero(now));

  match descriptor_wait::wait(&mut watch, timeout).run(host) {
    Ok(Wake::Ready) => {}
    Ok(Wake::TimedOut | Wake::Interrupted) => return Ok(PanelRequest::None),
    Err(fault) => {
      console_core_logging::warn!("waiting: {fault}");

      return Ok(PanelRequest::ToStop);
    }
  }

  let said = watch
    .iter()
    .zip(which)
    .find(|(fd, _)| fd.observed != Conditions::EMPTY)
    .map(|(_, which_2)| which_2);

  Ok(match said {
    Some(Watching::Door) => PanelRequest::ForAPanel,
    Some(Watching::Resident) => PanelRequest::FromResident,
    Some(Watching::Incoming(at)) => PanelRequest::Incoming(at),
    Some(Watching::Stopping) => PanelRequest::ToStop,
    Some(Watching::Panel) => PanelRequest::ByThePanel,
    Some(Watching::Gone) => PanelRequest::PanelGone,
    None => PanelRequest::None,
  })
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
      (false, true) => {
        remove_socket(at, files)?;

        Ok(Free::Yes)
      }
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

use console_core_atomic_writes::filesystem::missing_is_gone;

fn clean_socket(at: &Path, files: &mut impl FileSystem) -> Result<(), Never> {
  match remove_socket(at, files) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("removing {}: {fault}", at.display()),
  }

  Ok(())
}

fn accept_pending(
  pending: &mut VecDeque<Incoming>,
  listening: &UnixListener,
  sockets: &mut impl Listeners,
  clock: &impl MonotonicClock<Instant = Instant>,
) -> Result<(), Never> {
  for _ in 0..ACCEPTS_PER_TURN {
    let Ok(count) = fixed_index(pending.len());

    match count.cmp(&PENDING_REQUESTS) {
      core::cmp::Ordering::Less => {}
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => break,
    }

    let Ok(accepted) = run_shared(monotonic_time(), clock);
    let expires = match accepted.checked_add(REQUEST_TIME) {
      Some(expires) => expires,
      None => break,
    };
    let asking = match unix_stream::accept(listening).run(sockets) {
      Ok((asking, _address)) => asking,
      Err(fault) => match (
        fault.kind() == io::ErrorKind::WouldBlock,
        fault.kind() == io::ErrorKind::Interrupted,
      ) {
        (true, _) => break,
        (false, true) => continue,
        (false, false) => {
          console_core_logging::warn!("accepting a panel request: {fault}");

          break;
        }
      },
    };

    match run_shared(
      unix_stream::stream_mode(unix_stream::Mode::Nonblocking),
      &asking,
    ) {
      Ok(()) => {
        let Ok(frame) = Line::new(REQUEST_BYTES, LineEnding::Required);
        pending.push_back(Incoming {
          reader: BufReader::new(asking),
          frame,
          expires,
        });
      }
      Err(fault) => console_core_logging::warn!("setting a panel request nonblocking: {fault}"),
    }
  }

  Ok(())
}

fn read_incoming(
  pending: &mut VecDeque<Incoming>,
  up: &mut Option<Up>,
  at: u64,
  resources: &mut PanelResources<'_, impl Host>,
) -> Result<(), Never> {
  let Ok(position) = index(at);
  let mut request = match pending.remove(position) {
    Some(request) => request,
    None => return Ok(()),
  };

  let Ok(frame) = incoming_frame(&mut request.reader, &mut request.frame);

  match frame {
    Frame::Waiting => {
      pending.push_back(request);

      return Ok(());
    }
    Frame::Closed => return Ok(()),
    Frame::Ready => {}
  }

  let Ok(bytes) = request.frame.bytes();
  let word = match std::str::from_utf8(bytes) {
    Ok(word) => word.trim_end(),
    Err(_invalid_utf8) => return Ok(()),
  };
  let Ok(asked) = handoff::read_host(word);

  match asked {
    Some(HostRequest::StandIn(client)) => stand_in(up, client, request.reader, resources),
    Some(HostRequest::Resident(sent)) => {
      let Ok(()) = resident(up, sent, resources);
      drop(request.reader);

      Ok(())
    }
    Some(HostRequest::BarReady) => match resources.connection.as_mut() {
      Some(spare) => {
        resources.prepared.clear();
        spare.prepare()
      }
      None => Ok(()),
    },
    Some(HostRequest::Dismiss) => dismiss(up, resources),
    None => {
      console_core_logging::warn!("unrecognized panel request");

      Ok(())
    }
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
  let Ok(known) = one(&asked.who);
  let Ok(closing) = Line::new(CLOSE_BYTES, LineEnding::Required);

  match known {
    Some(panel) => put_up(
      up,
      asked,
      panel,
      Owner::StandIn {
        writer,
        reader,
        closing,
      },
      resources,
    ),
    None => {
      console_core_logging::warn!("nothing here draws {:?}", asked.who);

      say(&writer, Progress::Failed)
    }
  }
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
  let Ok(known) = one(&asked.who);
  let panel = match known {
    Some(panel) => panel,
    None => return Ok(()),
  };
  let Ok(refused) = refusal(&panel.command, &asked.arguments);

  match Admission::from(refused.is_some()) {
    Admission::Denied => return Ok(()),
    Admission::Accepted => {}
  }

  let Ok(door) = (panel.door)(&asked.arguments);
  let current = up.as_ref().map(|opened| &opened.owner);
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
  let offered = match turn.effect {
    Some(opening::Work::Acquire) => ResidentLease::acquire(),
    Some(opening::Work::Duplicate) => match current {
      Some(Owner::Resident { lease, .. }) => lease.duplicate().map(Some),
      None | Some(Owner::StandIn { .. }) => Ok(None),
    },
    Some(opening::Work::Dismiss) => return dismiss(up, resources),
    Some(opening::Work::Launch) => Ok(None),
    None | Some(opening::Work::Wait(_) | opening::Work::Replace | opening::Work::Reject(..)) => {
      return Ok(());
    }
  };
  let lease = match offered {
    Ok(Some(lease)) => lease,
    Ok(None) => return left_open::run_launch(left_open::started(panel.program, asked.arguments)),
    Err(fault) => {
      console_core_logging::warn!("the resident picker could not take the screen: {fault}");

      return left_open::run_launch(left_open::started(panel.program, asked.arguments));
    }
  };

  put_up(up, asked, panel, Owner::Resident { lease, door }, resources)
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

  let connected = match resources.connection.as_ref() {
    Some(spare) => {
      let Ok(held) = spare.take();
      let Ok(frames) = spare.prepared();

      for (who, frame) in frames {
        let Ok(()) = resources.keep_prepared(who, frame);
      }

      held.and_then(|connection| match connection.request(&asked.who) {
        Ok(started) => Some(started),
        Err(fault) => {
          console_core_logging::debug!("starting a prepared panel connection: {fault}");
          None
        }
      })
    }
    None => None,
  };

  let Ok(previous) = resources.take_prepared(known.who);
  let (remember, prepared) = mpsc::sync_channel(1);
  let preparation = surface::Preparing {
    previous,
    remember,
    connected,
  };
  let Ok(number_format) = (known.program == InternalProgram::Calculator)
    .then(console_application_calculator::local::number_format)
    .transpose();
  let fixed = match (known.program, asked.arguments.as_slice(), number_format) {
    (InternalProgram::Launcher, [], _) => Some(console_launcher::OPENING),
    (_, _, Some(format)) => {
      let Ok(identity) = format.name();
      Some(identity)
    }
    _ => None,
  };
  let Ok((opening, drawn)) = preparation.opening(fixed);
  let Ok(card) = match (known.program, number_format) {
    (InternalProgram::CalendarPanel, _) => resources.calendar.open(),
    (_, Some(format)) => console_application_calculator::card_with_format(format),
    _ => (known.card)(&asked.arguments),
  };
  let Card {
    build,
    column,
    start,
    done,
  } = card;

  let Ok(fonts) = resources.take_fonts();
  let started = surface::run(
    &asked.who,
    (build, resources.tasks.clone()),
    column,
    start.as_deref(),
    surface::HostedDrawing {
      fonts,
      while_it_is_up: drawing_lifetime,
      opening,
    },
    asked.tells,
  )
  .run(resources.host.workers());
  let Ok(next_fonts) = resources.fonts.for_draw_thread();
  resources.next_fonts = Some(next_fonts);
  let (shut, drawing) = match started {
    Ok(launched) => launched,
    Err(fault) => {
      console_core_logging::warn!("starting the {} surface: {fault}", asked.who);
      let Ok(()) = done();

      match resources.connection.as_ref() {
        Some(spare) => {
          let Ok(()) = spare.replenish();
        }
        None => {}
      }

      return owner.report(Progress::Failed);
    }
  };

  let Ok(initial) = drawing_state(up.as_ref(), &owner);
  let presented = wait_for_drawing(&drawn, picker::COMING, initial).run(resources.host);
  let mut incoming = Up {
    who: asked.who.clone(),
    shut,
    drawing,
    owner,
    while_it_is_up: monitor,
    done: Some(done),
  };

  let Ok(()) = match presented {
    Ok(()) => {
      match prepared.try_recv() {
        Ok(frame) => {
          let Ok(()) = resources.keep_prepared(known.who, frame);
        }
        Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => {
          console_core_logging::trace!("{} did not retain its first frame", known.who);
        }
      }

      let Ok(()) = nothing_is_up(up, resources.host);
      let Ok(()) = incoming.owner.report(Progress::Visible);
      *up = Some(incoming);

      let Ok(()) = resources.remember(Some(&LeftOpen {
        who: asked.who,
        arguments: asked.arguments,
      }));

      Ok(())
    }
    Err((fault, recovery)) => {
      console_core_logging::warn!("{} did not present its first frame: {fault:?}", asked.who);

      let Ok(()) = finish(incoming, Finish::Unpresented(fault), resources.host);

      match recovery {
        opening::Recovery::Launch => {
          left_open::run_launch(left_open::started(known.program, asked.arguments))
        }
        opening::Recovery::Report => Ok(()),
      }
    }
  };

  match resources.connection.as_ref() {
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
  match received {
    Ok(surface::Drawing::Presented) => Ok(()),
    Ok(surface::Drawing::Discarded) => Err(DrawingError::Discarded),
    Ok(surface::Drawing::Unavailable) => Err(DrawingError::Unavailable),
    Ok(surface::Drawing::Cancelled) => Err(DrawingError::Cancelled),
    Err(RecvTimeoutError::Timeout) => Err(DrawingError::Timeout),
    Err(RecvTimeoutError::Disconnected) => Err(DrawingError::Disconnected),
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
      let reply = match turn.effect {
        Some(opening::Work::Wait(span)) => {
          let received = host::drawing_within(drawn, span).run(waiting);
          let Ok(next) =
            Opening::handle(turn.state, opening::Request::Frame(first_drawing(received)));
          next
        }
        Some(
          opening::Work::Acquire
          | opening::Work::Duplicate
          | opening::Work::Dismiss
          | opening::Work::Launch
          | opening::Work::Replace
          | opening::Work::Reject(..),
        )
        | None => turn,
      };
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

    match ended {
      Ok(outcome) => outcome,
      Err(_endless) => Err((DrawingError::Timeout, opening::Recovery::Report)),
    }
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

enum Finish {
  Presented,
  Unpresented(DrawingError),
}

#[doc = "The write end reports ERR when the drawing thread releases the last reader, even before polling."]
#[must_use = "this effect does nothing until it is run"]
fn wait_for_close<Dependency: MonotonicClock<Instant = Instant> + Polling>(
  monitor: &OwnedFd,
  patience: Duration,
) -> impl Effect<Outcome, Never, Dependency> {
  move |host: &mut Dependency| {
    let Ok(began) = run_shared(monotonic_time(), host);
    let waited = console_core_iteration::iterate(host, |waiting| {
      let Ok(now) = run_shared(monotonic_time(), waiting);
      let remaining = patience.within_limits_subtract(now.time_since_or_zero(began));
      let mut watch = [WatchSource::from((monitor, Conditions::EMPTY))];

      match descriptor_wait::wait(&mut watch, Some(remaining)).run(waiting) {
        Ok(Wake::Ready) => Ok(Step::Halt(Outcome::Happened)),
        Ok(Wake::TimedOut) => Ok(Step::Halt(Outcome::RanOut)),
        Ok(Wake::Interrupted) => Ok(match remaining {
          Duration::ZERO => Step::Halt(Outcome::RanOut),
          _remaining => Step::Again(waiting),
        }),
        Err(fault) => {
          console_core_logging::warn!("waiting for the panel to close: {fault}");
          Ok(Step::Halt(Outcome::RanOut))
        }
      }
    });

    Ok(match waited {
      Ok(outcome) => outcome,
      Err(_endless) => Outcome::RanOut,
    })
  }
}

fn finish(up: Up, finished: Finish, host: &mut impl Host) -> Result<(), Never> {
  let Ok(mut closing) = LocalTiming::run(console_response_times::Waiting::here(
    console_response_times::Wait {
      who: &up.who,
      what: "closing",
    },
  ));
  let Ok(()) = up.shut.shut();
  let Up {
    who,
    shut: _,
    drawing,
    mut owner,
    while_it_is_up,
    done,
  } = up;
  let Ok(stopped) = wait_for_close(&while_it_is_up, CLOSE_PATIENCE).run(host);

  match stopped {
    Outcome::Happened => {}
    Outcome::RanOut => {
      console_core_logging::warn!("the {who} surface did not close before its deadline");

      return match finished {
        Finish::Presented => Ok(()),
        Finish::Unpresented(_) => owner.report(Progress::Failed),
      };
    }
  }

  let joined = host.workers().join(drawing);

  match joined {
    Ok(()) => {}
    Err(_worker_panicked) => console_core_logging::warn!("the {who} surface worker panicked"),
  }

  let Ok(()) = LocalTiming::run(closing.mark("drawing"));

  match done {
    Some(done_2) => {
      let Ok(()) = done_2();
    }
    None => {}
  }

  let Ok(()) = LocalTiming::run(closing.mark("finishing"));

  let Ok(()) = LocalTiming::run(closing.finish());

  finish_owner(finished, &mut owner)
}

fn finish_owner(finished: Finish, owner: &mut Owner) -> Result<(), Never> {
  match finished {
    Finish::Presented => owner.report(Progress::Gone),
    Finish::Unpresented(fault) => {
      let Ok(progress) = drawing_ended(fault);
      owner.report(progress)
    }
  }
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
  use console_core_atomic_writes::LocalFiles;
  use console_operating_system::unix_stream::LocalSocket;
  use host::LocalHost;
  use std::error::Error;
  use std::io::Write;

  #[test]
  fn every_hosted_panel_has_a_direct_route_for_its_name_and_installed_path() {
    for panel in PANELS {
      let Ok(name) = panel.program.name();
      let Ok(path) = panel.program.path();
      let arguments: Vec<String> = (panel.program == InternalProgram::Update)
        .then(|| console_device::update_menu::PROMPT_ARGUMENT.to_owned())
        .into_iter()
        .collect();
      assert_eq!(
        handoff::resident_panel(name, &arguments),
        Ok(Some(panel.who))
      );
      assert_eq!(
        handoff::resident_panel(path, &arguments),
        Ok(Some(panel.who))
      );
      assert_eq!(refusal(&panel.command, &arguments), Ok(None));
    }
  }

  #[test]
  fn startup_retires_a_stale_socket_and_preserves_other_paths() -> Result<(), Box<dyn Error>> {
    let fresh = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("panel-socket-startup"),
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

    LocalFiles::run(console_core_atomic_writes::whole_without_overwriting(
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
    let fresh = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("panels-buffered-close"),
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
      &mut VecDeque::new(),
    )
    .run(&mut LocalHost::default());

    assert_eq!(heard, Ok(PanelRequest::ByThePanel));

    Ok(())
  }

  #[test]
  fn a_panel_that_put_itself_away_is_gone_without_a_word_from_whoever_asked_for_it()
  -> Result<(), Box<dyn Error>> {
    let fresh = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("panels-gone"),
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
      &mut VecDeque::new(),
    )
    .run(&mut LocalHost::default());
    remove_socket(&at, &mut LocalFiles)?;

    assert_eq!(
      heard,
      Ok(PanelRequest::PanelGone),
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

  #[test]
  fn an_expired_open_leaves_the_queue_before_the_next_request_wait() -> Result<(), Box<dyn Error>>
  {
    use console_core_temporary_directories::{LocalTemporaryDirectories, private};
    use console_waiting::clock::SystemMonotonicClock;

    let directory = LocalTemporaryDirectories::run(private("panel-request-deadline"))?;
    let address = directory.join("panels.sock");
    let listening = LocalSocket::run(unix_stream::bind(&address))?;
    LocalSocket::run(unix_stream::listener_mode(
      &listening,
      unix_stream::Mode::Nonblocking,
    ))?;
    let Ok(began) = SystemMonotonicClock::observe();
    let gap = Duration::from_millis(500);
    let mut clock = RequestClock {
      now: began,
      waited: None,
    };
    let mut pending = VecDeque::new();

    let _older = LocalSocket::run(unix_stream::connect(&address))?;
    let Ok(()) = accept_pending(&mut pending, &listening, &mut LocalSocket, &clock);

    let newer_time = began.checked_add(gap).ok_or("test clock cannot advance")?;
    clock.now = newer_time;
    let _newer = LocalSocket::run(unix_stream::connect(&address))?;
    let Ok(()) = accept_pending(&mut pending, &listening, &mut LocalSocket, &clock);
    assert_eq!(pending.len(), 2);

    let deadline = began
      .checked_add(REQUEST_TIME)
      .ok_or("test clock cannot expire a request")?;
    clock.now = deadline;
    let Ok(heard) =
      wait_for_request((&listening, None), None, None, &mut pending).run(&mut clock);
    drop(listening);
    LocalFiles::run(filesystem::remove_folder_tree(&directory))?;

    assert_eq!(heard, PanelRequest::None);
    assert_eq!(pending.len(), 1);
    assert_eq!(clock.waited, Some((2, Some(gap))));

    Ok(())
  }

  #[test]
  fn a_partial_panel_request_survives_while_a_second_peer_is_read() -> io::Result<()> {
    let (older, slow) = console_operating_system_descriptors::notification_pipe()?;
    let (newer, fast) = console_operating_system_descriptors::notification_pipe()?;
    let mut first = BufReader::new(std::fs::File::from(older));
    let mut second = BufReader::new(std::fs::File::from(newer));
    let mut stalled = std::fs::File::from(slow);
    let mut healthy = std::fs::File::from(fast);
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
        program == panel.who || program.strip_prefix("console-application-") == Some(leaf),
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
    let Ok(pending) = wait_for_close(&monitor, Duration::ZERO).run(&mut host);
    assert_eq!(pending, Outcome::RanOut);
    drop(drawing);
    let Ok(stopped) = wait_for_close(&monitor, Duration::ZERO).run(&mut host);
    assert_eq!(stopped, Outcome::Happened);
    Ok(())
  }

  #[test]
  fn a_panel_hears_it_is_put_away_while_a_program_it_started_is_still_running()
  -> Result<(), Box<dyn Error>> {
    let DrawingLifetime { monitor, drawing } = LocalHost::default().drawing_lifetime()?;
    let Ok(mut staying) = console_core_external_programs::Program::Sh.command();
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
