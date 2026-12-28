//! Wayland offers, history, and pending pipe transfers belong to one event queue.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use console_core_time::ElapsedTime;
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, RegistryEvents, delegate_dispatch,
};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::time::Instant;

use client::backend::{ObjectId, WaylandError};
use client::globals::GlobalListContents;
use client::protocol::{wl_registry, wl_seat};
use client::{Connection, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child};
use console_core_bytes::Bytes;
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index};
use console_core_processes::pipe::{LocalPipes, PipeService};
use console_core_state_machine::Machine;
use console_core_time::Duration;
use console_operating_system::descriptor_wait::{self, LocalPolling, Polling, Wake};
use console_operating_system::wayland::{client, protocols, registry};
use console_operating_system_descriptors::{Conditions, WatchSource};
use protocols::ext::data_control::v1::client::{
  ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
  ext_data_control_manager_v1::ExtDataControlManagerV1,
  ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
  ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

use crate::copying::{self, Copying};
use crate::history::{Capture, Contents, Format, History, OWN_OFFER, PNG, format};
use crate::ipc::{self, Effect, LocalClipboard, Peer, Reply, Request};

#[doc = "Uses no services."]
mod session;
#[doc = "Uses no services."]
mod transfer;
use console_core_state_machine::SingleEffectMachine;
use session::{Session, Watcher};
const TRANSFER_TIME: Duration = Duration::from_secs(2);
const PASTE_TIME: Duration = Duration::from_millis(150);
const MAX_WRITES: u32 = 8;

struct Incoming {
  fd: OwnedFd,
  format: Format,
  bytes: Vec<u8>,
  state: transfer::State,
}

enum Received {
  Pending(Incoming),
  Complete(Contents),
  Discarded,
}

struct Outgoing {
  fd: OwnedFd,
  source: ObjectId,
  state: transfer::State,
}

enum Sent {
  Pending,
  Finished,
}

struct Published {
  contents: Contents,
  status: SourceStatus,
}

enum SourceStatus {
  Active,
  Cancelled,
}

enum Readiness {
  Ready,
  Waiting,
}

impl From<bool> for Readiness {
  fn from(ready: bool) -> Self {
    match ready {
      true => Self::Ready,
      false => Self::Waiting,
    }
  }
}

struct Clipboard {
  history: History,
  pipes: Box<dyn TransferPipes>,
  selection: Option<ExtDataControlOfferV1>,
  primary: Option<ExtDataControlOfferV1>,
  offered: HashMap<ObjectId, Vec<String>>,
  incoming: Option<Incoming>,
  published: HashMap<ObjectId, Published>,
  local_source: Option<ObjectId>,
  outgoing: Vec<Outgoing>,
  session: Session,
  now: Instant,
}

fn deadline(now: Instant) -> io::Result<Instant> {
  now
    .checked_add(TRANSFER_TIME)
    .ok_or_else(|| io::Error::other("clipboard transfer deadline overflow"))
}

fn paste_text(contents: &Contents) -> Result<Reply, Never> {
  let Ok(length) = contents.length();

  match (contents.format, (length <= ipc::MAX_PASTE).then_some(())) {
    (Format::Text, Some(())) => match std::str::from_utf8(&contents.bytes) {
      Ok(text) => Ok(Reply::Text(text.to_owned())),
      Err(fault) => {
        console_core_logging::debug!("decoding clipboard text: {fault}");
        Ok(Reply::Unavailable)
      }
    },
    (Format::Text, None) | (Format::Image(_), _) => Ok(Reply::Unavailable),
  }
}

fn receive(
  offer: &ExtDataControlOfferV1,
  offered: &[String],
  now: Instant,
  pipes: &mut dyn TransferPipes,
) -> io::Result<Option<Incoming>> {
  let Ok(selected) = format(offered);
  let (kind, mime) = match selected {
    Some(format) => format,
    None => return Ok(None),
  };
  let until = deadline(now)?;

  receive_mime(offer, kind, mime, until, pipes).map(Some)
}

fn receive_mime(
  offer: &ExtDataControlOfferV1,
  kind: Format,
  mime: &str,
  until: Instant,
  pipes: &mut dyn TransferPipes,
) -> io::Result<Incoming> {
  let (read, write) = pipes.open()?;
  pipes.io().configure_nonblocking(read.as_fd())?;
  offer.receive(mime.to_string(), write.as_fd());

  let Ok(room) = kind.limit();
  Ok(Incoming {
    fd: read,
    format: kind,
    bytes: Vec::new(),
    state: transfer::State::Reading { until, room },
  })
}

fn progress(result: io::Result<u32>) -> Result<transfer::Request, Never> {
  Ok(match result {
    Ok(count) => transfer::Request::Progress(count),
    Err(fault)
      if matches!(
        fault.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
      ) =>
    {
      transfer::Request::Blocked
    }
    Err(fault) => {
      console_core_logging::debug!("clipboard transfer stopped: {fault}");
      transfer::Request::Failed
    }
  })
}

impl Incoming {
  fn read(mut self, now: Instant, pipes: &mut dyn PipeService) -> Result<Received, Never> {
    let Ok(work) = self.state.update(transfer::Request::Ready(now));

    match work {
      Some(transfer::Work::Read) => {}
      None | Some(transfer::Work::Write(_)) => return Ok(Received::Discarded),
    }

    let mut buffer = [0_u8; 64 * 1024];
    let Ok(reply) = progress(pipes.read(self.fd.as_fd(), &mut buffer));
    let chunk: Option<&[u8]> = match reply {
      transfer::Request::Progress(count) => {
        let Ok(end) = index(count);
        buffer.get(..end)
      }
      transfer::Request::Blocked => Some(&[]),
      transfer::Request::Failed | transfer::Request::Ready(_) => None,
    };
    let Ok(_) = self.state.update(reply);
    Ok(match (self.state, chunk) {
      (transfer::State::Complete, _) => Received::Complete(Contents {
        format: self.format,
        bytes: Bytes::from(self.bytes),
      }),
      (transfer::State::Reading { .. }, Some(part)) => {
        self.bytes.extend_from_slice(part);
        Received::Pending(self)
      }
      _ => Received::Discarded,
    })
  }
}

impl Outgoing {
  fn write(
    &mut self,
    now: Instant,
    contents: &Contents,
    pipes: &mut dyn PipeService,
  ) -> Result<Sent, Never> {
    let Ok(work) = self.state.update(transfer::Request::Ready(now));
    let written = match work {
      Some(transfer::Work::Write(count)) => count,
      Some(transfer::Work::Read) | None => return Ok(Sent::Finished),
    };
    self.write_offset(contents, pipes, written)
  }

  fn write_offset(
    &mut self,
    contents: &Contents,
    pipes: &mut dyn PipeService,
    written: u32,
  ) -> Result<Sent, Never> {
    let Ok(offset) = index(written);
    let remaining = match contents.bytes.get(offset..) {
      Some(bytes) => bytes,
      None => return Ok(Sent::Finished),
    };
    let Ok(reply) = progress(pipes.write(self.fd.as_fd(), remaining));
    let Ok(_) = self.state.update(reply);
    Ok(match self.state {
      transfer::State::Writing { .. } => Sent::Pending,
      transfer::State::Complete
      | transfer::State::Discarded
      | transfer::State::Reading { .. } => Sent::Finished,
    })
  }
}

impl Clipboard {
  fn new(history: History, now: Instant, pipes: Box<dyn TransferPipes>) -> Result<Self, Never> {
    Ok(Self {
      history,
      pipes,
      selection: None,
      primary: None,
      offered: HashMap::new(),
      incoming: None,
      published: HashMap::new(),
      local_source: None,
      outgoing: Vec::new(),
      session: Session::Connected,
      now,
    })
  }

  fn retire_offer(&mut self, retired: Option<ExtDataControlOfferV1>) -> Result<(), Never> {
    match retired {
      Some(previous) => {
        self.offered.remove(&previous.id());
        previous.destroy();
      }
      None => {}
    }

    Ok(())
  }

  fn select(&mut self, new: Option<ExtDataControlOfferV1>) -> Result<(), Never> {
    let previous = self.selection.take();
    let Ok(()) = self.retire_offer(previous);

    self.incoming = match (self.history.capture, new.as_ref()) {
      (Capture::Paused, _) | (Capture::Recording, None) => None,
      (Capture::Recording, Some(offered)) => {
        let mimes: &[String] = self.offered.get(&offered.id()).map_or(&[], Vec::as_slice);

        match receive(offered, mimes, self.now, self.pipes.as_mut()) {
          Ok(transfer) => transfer,
          Err(fault) => {
            console_core_logging::debug!("couldn’t receive clipboard offer: {fault}");
            None
          }
        }
      }
    };
    self.selection = new;

    Ok(())
  }

  fn ingest(&mut self) -> Result<(), Never> {
    let transfer = match self.incoming.take() {
      Some(pending) => pending,
      None => return Ok(()),
    };
    let Ok(received) = transfer.read(self.now, self.pipes.io());

    match received {
      Received::Complete(contents) => self.history.remember(contents),
      Received::Pending(transfer_2) => {
        self.incoming = Some(transfer_2);
        Ok(())
      }
      Received::Discarded => Ok(()),
    }
  }

  fn deliver(&mut self) -> Result<(), Never> {
    let sources = &self.published;
    let now = self.now;
    let pipes = self.pipes.io();
    self
      .outgoing
      .retain_mut(move |transfer| match sources.get(&transfer.source) {
        Some(source) => {
          let Ok(sent) = transfer.write(now, &source.contents, pipes);

          matches!(sent, Sent::Pending)
        }
        None => false,
      });

    let pending: HashSet<_> = self
      .outgoing
      .iter()
      .map(|transfer| &transfer.source)
      .collect();
    self
      .published
      .retain(|id, published| match published.status {
        SourceStatus::Active => true,
        SourceStatus::Cancelled => pending.contains(id),
      });

    Ok(())
  }

  fn start_send(&mut self, id: ObjectId, mime: &str, fd: OwnedFd) -> io::Result<()> {
    let Ok(count) = fitted::<_, u32>(self.outgoing.len());

    match count {
      MAX_WRITES.. => return Ok(()),
      0..MAX_WRITES => {}
    }

    let published = match self.published.get(&id) {
      Some(Published {
        status: SourceStatus::Active,
        contents,
      }) => contents,
      Some(Published {
        status: SourceStatus::Cancelled,
        ..
      })
      | None => return Ok(()),
    };
    let Ok(offered) = published.format.offered();

    match offered.iter().find(|wire| **wire == mime) {
      Some(_advertised) => {}
      None => return Ok(()),
    }

    self.pipes.io().configure_nonblocking(fd.as_fd())?;
    let until = deadline(self.now)?;
    let Ok(length) = published.length();
    self.outgoing.push(Outgoing {
      fd,
      source: id,
      state: transfer::State::Writing {
        offset: 0,
        length,
        until,
      },
    });

    Ok(())
  }

  fn publish(
    &mut self,
    contents: Contents,
    service: &Service<'_>,
    queue: &QueueHandle<Self>,
  ) -> Result<Reply, Never> {
    let Ok(offered) = contents.format.offered();
    let source = service.manager.create_data_source(queue, ());
    self.local_source = Some(source.id());
    self.published.insert(
      source.id(),
      Published {
        contents,
        status: SourceStatus::Active,
      },
    );

    for mime in offered.into_iter().chain([OWN_OFFER]) {
      source.offer(mime.to_string());
    }

    service.device.set_selection(Some(&source));
    self.incoming = None;

    Ok(match service.connection.flush() {
      Ok(()) => Reply::Finished,
      Err(fault) => {
        console_core_logging::debug!("couldn’t publish the clipboard selection: {fault}");

        Reply::Unavailable
      }
    })
  }

  fn cancel(&mut self, id: ObjectId) -> Result<(), Never> {
    self.local_source = self.local_source.take().reject(|source| source == &id);

    match self.published.get_mut(&id) {
      Some(published) => published.status = SourceStatus::Cancelled,
      None => {}
    }

    Ok(())
  }

  fn paste(
    &mut self,
    connection: &Connection,
    clock: &impl Fn() -> Instant,
    polling: &mut impl Polling,
  ) -> io::Result<Reply> {
    match self
      .local_source
      .as_ref()
      .and_then(|id| self.published.get(id))
    {
      Some(local) => {
        let Ok(reply) = paste_text(&local.contents);
        return Ok(reply);
      }
      ::core::option::Option::None => {}
    }

    let selection = match &self.selection {
      Some(matched_selection) => matched_selection,
      ::core::option::Option::None => return Ok(Reply::Unavailable),
    };

    let offered = match self.offered.get(&selection.id()) {
      Some(mimes) => mimes.iter().map(String::as_str).collect::<HashSet<_>>(),
      None => return Ok(Reply::Unavailable),
    };
    let Ok(text_types) = Format::Text.offered();

    let mime = {
      let optional_mime = text_types.into_iter().find(|mime| offered.contains(mime));

      match optional_mime {
        Some(matched_mime) => matched_mime,
        ::core::option::Option::None => return Ok(Reply::Unavailable),
      }
    };

    let until = clock()
      .checked_add(PASTE_TIME)
      .ok_or_else(|| io::Error::other("clipboard paste deadline overflow"))?;
    let mut transfer = receive_mime(selection, Format::Text, mime, until, self.pipes.as_mut())?;
    connection.flush().map_err(io::Error::other)?;

    for _ in 0..64 {
      let now = clock();

      let remaining = {
        let optional_remaining = until.checked_duration_since(now);

        match optional_remaining {
          Some(matched_remaining) => matched_remaining,
          ::core::option::Option::None => break,
        }
      };

      let mut watched = [WatchSource::from((&transfer.fd, Conditions::READABLE))];
      let wake = descriptor_wait::wait(&mut watched, Some(remaining)).run(polling)?;

      match wake {
        Wake::Interrupted => continue,
        Wake::TimedOut => break,
        Wake::Ready => {}
      }

      let Ok(received) = transfer.read(clock(), self.pipes.io());

      match received {
        Received::Complete(contents) => {
          let Ok(reply) = paste_text(&contents);
          return Ok(reply);
        }
        Received::Pending(next) => {
          let Ok(length) = fitted::<_, u32>(next.bytes.len());

          match length.cmp(&ipc::MAX_PASTE) {
            Ordering::Less | Ordering::Equal => transfer = next,
            Ordering::Greater => break,
          }
        }
        Received::Discarded => break,
      }
    }

    Ok(Reply::Unavailable)
  }

  fn request(
    &mut self,
    request: Request,
    service: &Service<'_>,
    queue: &QueueHandle<Self>,
    clock: &impl Fn() -> Instant,
    services: &mut impl WatchServices,
  ) -> Result<Reply, Never> {
    match request {
      Request::ReadText => Ok(match self.paste(service.connection, clock, services) {
        Ok(reply) => reply,
        Err(fault) => {
          console_core_logging::debug!("couldn’t read clipboard text: {}", fault.kind());
          Reply::Unavailable
        }
      }),
      Request::List => {
        let Ok(entries) = self.history.previews();
        Ok(Reply::List {
          paused: self.history.capture,
          entries,
        })
      }
      Request::Restore(id) => {
        let Ok(restored) = self.history.restore(id);

        match restored.cloned() {
          Some(contents) => self.publish(contents, service, queue),
          None => Ok(Reply::Unavailable),
        }
      }
      Request::CopyText(text) => self.copy(
        Contents {
          format: Format::Text,
          bytes: Bytes::from(text),
        },
        service,
        queue,
      ),
      Request::CopyPng(bytes) => self.copy(
        Contents {
          format: Format::Image(&PNG),
          bytes,
        },
        service,
        queue,
      ),
      Request::Clear => {
        self.incoming = None;
        let Ok(()) = self.history.clear();
        Ok(Reply::Finished)
      }
      Request::Pause(capture) => self.change_capture(capture, services),
    }
  }

  fn copy(
    &mut self,
    contents: Contents,
    service: &Service<'_>,
    queue: &QueueHandle<Self>,
  ) -> Result<Reply, Never> {
    let Ok(initial) = Copying::initial_transition(&self.history.capture, None);
    let Ok(first) = Copying::transition(initial.state, copying::Request::Copy(contents));
    let mut state = first.state;

    for effect in first.effects {
      let contents_2 = match effect {
        copying::Effect::Publish(contents_2) => contents_2,
        copying::Effect::Remember(_) => continue,
      };

      let Ok(reply) = self.publish(contents_2, service, queue);
      let Ok(finished) = Copying::transition(state, copying::Request::Published(reply));
      state = finished.state;

      for effect_2 in finished.effects {
        match effect_2 {
          copying::Effect::Remember(contents_3) => {
            let Ok(()) = self.history.remember(contents_3);
          }
          copying::Effect::Publish(_) => {}
        }
      }
    }

    Ok(match state {
      copying::State::Finished(reply) => reply,
      copying::State::Ready(_) | copying::State::Publishing(_) => Reply::Unavailable,
    })
  }

  fn change_capture(
    &mut self,
    capture: Capture,
    services: &mut impl ipc::ClipboardServices,
  ) -> Result<Reply, Never> {
    match ipc::set_capture(capture).run(services) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("couldn’t save clipboard privacy setting: {fault}");
        return Ok(Reply::Unavailable);
      }
    }

    self.history.capture = capture;
    self.incoming = None;

    Ok(Reply::Finished)
  }
}

type WatchError = Box<dyn std::error::Error>;

#[must_use = "this effect does nothing until it is run"]
pub fn read_system_text(
  clock: &impl console_core_time::MonotonicClock<Instant = Instant>,
) -> impl Effect<Option<String>, WatchError, LocalClipboard> {
  move |wayland: &mut LocalClipboard| {
    read_connected(
      || {
        let Ok(now) = time_from(clock);

        now
      },
      wayland,
    )
  }
}

fn read_connected(
  clock: impl Fn() -> Instant,
  services: &mut impl SelectionServices,
) -> Result<Option<String>, WatchError> {
  let connection = console_operating_system::wayland::connect().run(services)?;
  let (globals, mut queue) = registry::queue::<Clipboard>(&connection)?;
  let hand = queue.handle();
  let history = read_history(&globals, &hand)?;
  let Ok(mut clipboard) = Clipboard::new(history, clock(), services.transfer_pipes());
  queue.roundtrip(&mut clipboard)?;
  let paste = clipboard.paste(&connection, &clock, services)?;

  read_paste(paste)
}

fn read_history(
  globals: &console_operating_system::wayland::client::globals::GlobalList,
  hand: &QueueHandle<Clipboard>,
) -> Result<History, WatchError> {
  let manager: ExtDataControlManagerV1 = globals.bind(hand, 1..=1, ())?;
  let seat = registry::seat(globals, hand, 1..=1)?;
  let _device = manager.get_data_device(&seat, hand, ());
  let Ok(history) = History::new(Capture::Paused, 0);
  Ok(history)
}

fn read_paste(paste: Reply) -> Result<Option<String>, WatchError> {
  Ok(match paste {
    Reply::Text(text) => Some(text),
    Reply::Finished | Reply::Unavailable | Reply::List { .. } => None,
  })
}

pub trait SelectionServices: console_operating_system::wayland::Connections + Polling {
  fn transfer_pipes(&mut self) -> Box<dyn TransferPipes>;
}

pub trait TransferPipes {
  fn open(&mut self) -> io::Result<(OwnedFd, OwnedFd)>;

  fn io(&mut self) -> &mut dyn PipeService;
}

struct LocalTransferPipes(LocalPipes);

impl TransferPipes for LocalTransferPipes {
  fn open(&mut self) -> io::Result<(OwnedFd, OwnedFd)> {
    console_operating_system_descriptors::transfer_pipe()
  }

  fn io(&mut self) -> &mut dyn PipeService {
    &mut self.0
  }
}

pub trait WatchServices: ipc::ClipboardServices + SelectionServices {
  fn restrict_process_dumps(&mut self) -> io::Result<()>;
}

impl console_operating_system::wayland::Connections for LocalClipboard {
  fn connect(&mut self) -> Result<Connection, client::ConnectError> {
    console_operating_system::wayland::LocalWayland::run(
      console_operating_system::wayland::connect(),
    )
  }
}

impl Polling for LocalClipboard {
  fn wait(
    &mut self,
    descriptors: &mut [WatchSource<'_>],
    timeout: Option<Duration>,
  ) -> io::Result<Wake> {
    descriptor_wait::wait(descriptors, timeout).run(&mut LocalPolling)
  }
}

impl SelectionServices for LocalClipboard {
  fn transfer_pipes(&mut self) -> Box<dyn TransferPipes> {
    Box::new(LocalTransferPipes(LocalPipes))
  }
}

impl WatchServices for LocalClipboard {
  fn restrict_process_dumps(&mut self) -> io::Result<()> {
    console_operating_system_descriptors::restrict_process_dumps()?;
    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn watch(
  seed: u64,
  clock: &impl console_core_time::MonotonicClock<Instant = Instant>,
) -> impl Effect<(), WatchError, LocalClipboard> {
  move |services: &mut LocalClipboard| {
    watch_with(
      seed,
      || {
        let Ok(now) = time_from(clock);

        now
      },
      services,
    )
  }
}

#[must_use]
fn time_from(
  mut clock: &impl console_core_time::MonotonicClock<Instant = Instant>,
) -> Result<Instant, Never> {
  Effect::run(console_core_time::monotonic_time(), &mut clock)
}

fn watch_with(
  seed: u64,
  clock: impl Fn() -> Instant,
  services: &mut impl WatchServices,
) -> Result<(), WatchError> {
  services.restrict_process_dumps()?;
  let connection = console_operating_system::wayland::connect().run(services)?;
  let (globals, queue) = registry::queue::<Clipboard>(&connection)?;
  let hand = queue.handle();
  let manager: ExtDataControlManagerV1 = globals.bind(&hand, 1..=1, ())?;
  let seat = registry::seat(&globals, &hand, 1..=1)?;
  let device = manager.get_data_device(&seat, &hand, ());
  let listener = ipc::listen().run(services)?;
  let capture = ipc::capture().run(services)?;
  let Ok(history) = History::new(capture, seed);
  let Ok(clipboard) = Clipboard::new(history, clock(), services.transfer_pipes());
  let service = Service {
    connection: &connection,
    listener: &listener,
    manager: &manager,
    device: &device,
  };

  service.run(queue, clipboard, &clock, services)
}

struct Service<'a> {
  connection: &'a Connection,
  listener: &'a UnixListener,
  manager: &'a ExtDataControlManagerV1,
  device: &'a ExtDataControlDeviceV1,
}

impl Service<'_> {
  #[cfg_attr(
    dylint_lib = "explicit053_no_while",
    expect(
      explicit053_no_while,
      reason = "the clipboard service lives for its Wayland session and exits on a disconnect or an I/O failure rather than after a fixed number of events"
    )
  )]
  fn run(
    &self,
    mut queue: EventQueue<Clipboard>,
    mut clipboard: Clipboard,
    clock: &impl Fn() -> Instant,
    services: &mut impl WatchServices,
  ) -> Result<(), WatchError> {
    let mut peers = VecDeque::new();

    while let Session::Connected = clipboard.session {
      self.tick(&mut queue, &mut clipboard, &mut peers, clock, services)?;
    }

    Err(Box::new(io::Error::other("clipboard device disconnected")))
  }

  fn tick(
    &self,
    queue: &mut EventQueue<Clipboard>,
    clipboard: &mut Clipboard,
    peers: &mut VecDeque<Peer>,
    clock: &impl Fn() -> Instant,
    services: &mut impl WatchServices,
  ) -> Result<(), WatchError> {
    clipboard.now = clock();
    peers.retain(|peer| {
      let Ok(expires) = peer.expires();

      expires.is_some_and(|deadline| deadline > clipboard.now)
    });
    queue.dispatch_pending(clipboard)?;

    let Ok(turn) = Watcher::handle(clipboard.session, session::Request::Transfers);

    match turn.effect {
      Some(session::Work::Transfer) => {}
      None | Some(session::Work::HandlePeers | session::Work::Destroy) => return Ok(()),
    }

    let Ok(()) = clipboard.ingest();
    let Ok(()) = clipboard.deliver();
    let flags = flush(self.connection)?;

    let read = match self.connection.prepare_read() {
      Some(guard) => guard,
      None => return Ok(()),
    };

    let ready = readiness(
      self.connection,
      self.listener,
      clipboard,
      peers,
      flags,
      services,
    )?;
    clipboard.now = clock();

    match ready.wayland {
      Readiness::Ready => {
        read_events(read.read().map(|_count| ()))?;
        queue.dispatch_pending(clipboard)?;
      }
      Readiness::Waiting => drop(read),
    }

    let Ok(turn_2) = Watcher::handle(clipboard.session, session::Request::Peers);

    match turn_2.effect {
      None | Some(session::Work::Transfer | session::Work::Destroy) => return Ok(()),
      Some(session::Work::HandlePeers) => {
        Self::tick_for_handle_peers(clipboard, &ready)?;

        let Ok(()) = self.advance_peer(
          ready.peer,
          peers,
          clipboard,
          &queue.handle(),
          clock,
          services,
        );
        let Ok(()) = self.accept_peer(ready.listener, peers, clipboard.now, services);
      }
    }

    Ok(())
  }

  fn tick_for_handle_peers(
    clipboard: &mut Clipboard,
    ready: &ReadyFds,
  ) -> Result<(), WatchError> {
    match ready.wayland {
      Readiness::Ready => clipboard.ingest()?,
      Readiness::Waiting => {}
    }

    Ok(())
  }

  fn accept_peer(
    &self,
    ready: Readiness,
    peers: &mut VecDeque<Peer>,
    now: Instant,
    services: &mut impl WatchServices,
  ) -> Result<(), Never> {
    match ready {
      Readiness::Ready => match Peer::accept(self.listener, now).run(services.sockets()) {
        Ok(peer) => peers.push_back(peer),
        Err(fault) => console_core_logging::debug!("couldn’t accept clipboard request: {fault}"),
      },
      Readiness::Waiting => {}
    }

    Ok(())
  }

  fn advance_peer(
    &self,
    ready: Option<u64>,
    peers: &mut VecDeque<Peer>,
    clipboard: &mut Clipboard,
    hand: &QueueHandle<Clipboard>,
    clock: &impl Fn() -> Instant,
    services: &mut impl WatchServices,
  ) -> Result<(), Never> {
    let at = match ready {
      Some(at) => at,
      None => return Ok(()),
    };
    let Ok(position) = index(at);
    let peer = match peers.remove(position) {
      Some(peer) => peer,
      None => return Ok(()),
    };

    let Ok(expires) = peer.expires();

    match expires.reject(|deadline| *deadline <= clipboard.now) {
      Some(_deadline) => {}
      None => return Ok(()),
    }

    let Ok(first) = peer.request_bytes();
    let used = peers.iter().fold(first, |total, other| {
      let Ok(bytes) = other.request_bytes();

      total.within_limits_add(bytes)
    });
    let room = ipc::REQUEST_MEMORY.within_limits_subtract(used);
    let completed = peer.ready(
      room,
      clipboard.now,
      &mut (clipboard, services),
      |(state, host), request| state.request(request, self, hand, clock, *host),
    );

    match completed {
      Ok(Some(waiting)) => peers.push_back(waiting),
      Ok(None) => {}
      Err(fault) => console_core_logging::debug!("couldn’t answer clipboard request: {fault}"),
    }

    Ok(())
  }
}

fn flush(connection: &Connection) -> Result<Conditions, WaylandError> {
  match connection.flush() {
    Ok(()) => Ok(Conditions::READABLE),
    Err(WaylandError::Io(fault)) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
      Ordering::Equal => Ok(Conditions::READABLE | Conditions::WRITABLE),
      Ordering::Less | Ordering::Greater => Err(WaylandError::Io(fault)),
    },
    Err(fault @ WaylandError::Protocol(_)) => Err(fault),
  }
}

fn read_events(read: Result<(), WaylandError>) -> Result<(), WaylandError> {
  match read {
    Ok(()) => Ok(()),
    Err(WaylandError::Io(fault)) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(WaylandError::Io(fault)),
    },
    Err(fault @ WaylandError::Protocol(_)) => Err(fault),
  }
}

fn readiness(
  connection: &Connection,
  listener: &UnixListener,
  clipboard: &Clipboard,
  peers: &VecDeque<Peer>,
  flags: Conditions,
  polling: &mut impl Polling,
) -> io::Result<ReadyFds> {
  let Ok(count) = fixed_index(peers.len());
  let listener_flags = match count.cmp(&ipc::PEERS) {
    Ordering::Less => Conditions::READABLE,
    Ordering::Greater | Ordering::Equal => Conditions::EMPTY,
  };
  let mut fds = vec![
    WatchSource::from((connection, flags)),
    WatchSource::from((listener, listener_flags)),
  ];

  for peer in peers {
    let Ok((socket, interest)) = peer.socket();
    fds.push(WatchSource::from((socket, interest)));
  }

  match &clipboard.incoming {
    Some(incoming) => fds.push(WatchSource::from((&incoming.fd, Conditions::READABLE))),
    None => {}
  }

  for outgoing in &clipboard.outgoing {
    fds.push(WatchSource::from((&outgoing.fd, Conditions::WRITABLE)));
  }

  let transfer = (!matches!((&clipboard.incoming, clipboard.outgoing.len()), (None, 0)))
    .then_some(Duration::from_secs(1));
  let deadline = peers
    .iter()
    .flat_map(|peer| {
      let Ok(expires) = peer.expires();

      expires
    })
    .map(|expires| expires.time_since_or_zero(clipboard.now))
    .chain(transfer)
    .min();

  let wake = descriptor_wait::wait(&mut fds, deadline).run(polling)?;

  match wake {
    Wake::Ready | Wake::TimedOut => ready_fds(&fds, count),
    Wake::Interrupted => Ok(ReadyFds {
      wayland: Readiness::Waiting,
      listener: Readiness::Waiting,
      peer: None,
    }),
  }
}

struct ReadyFds {
  wayland: Readiness,
  listener: Readiness,
  peer: Option<u64>,
}

fn ready_fds(fds: &[WatchSource<'_>], peers: u64) -> io::Result<ReadyFds> {
  match fds {
    [wayland, listener, remainder @ ..] => {
      let Ok(count) = index(peers);
      let peer = remainder
        .iter()
        .take(count)
        .position(|fd| fd.observed != Conditions::EMPTY)
        .map(|native| {
          let Ok(at) = fixed_index(native);

          at
        });

      Ok(ReadyFds {
        wayland: Readiness::from(
          wayland.observed & (Conditions::READABLE | Conditions::CLOSED | Conditions::FAILED)
            != Conditions::EMPTY,
        ),
        listener: Readiness::from(
          listener.observed & Conditions::READABLE == Conditions::READABLE,
        ),
        peer,
      })
    }
    [] | [_] => Err(io::Error::other(
      "clipboard poll is missing its session descriptors",
    )),
  }
}

delegate_noop!(Clipboard: ignore ExtDataControlManagerV1);
delegate_noop!(Clipboard: ignore wl_seat::WlSeat);

delegate_dispatch!(Clipboard: [wl_registry::WlRegistry: GlobalListContents] => RegistryEvents);

delegate_dispatch!(Clipboard: [ExtDataControlOfferV1: ()] => QueueEvents);

impl HandleEvent<ExtDataControlOfferV1, ()> for Clipboard {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the compositor binds version 1 and this foreign event enum may contain events from newer versions"
    )
  )]
  fn event(
    clipboard: &mut Self,
    offer: &ExtDataControlOfferV1,
    event: ext_data_control_offer_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      ext_data_control_offer_v1::Event::Offer { mime_type } => clipboard
        .offered
        .entry(offer.id())
        .or_default()
        .push(mime_type),
      _newer_protocol_event => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Clipboard: [ExtDataControlDeviceV1: ()] => QueueEvents);

impl HandleEvent<ExtDataControlDeviceV1, ()> for Clipboard {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the compositor binds version 1 and this foreign event enum may contain events from newer versions"
    )
  )]
  fn event(
    clipboard: &mut Self,
    device: &ExtDataControlDeviceV1,
    event: ext_data_control_device_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      ext_data_control_device_v1::Event::Selection { id } => {
        let Ok(()) = clipboard.select(id);
      }
      ext_data_control_device_v1::Event::PrimarySelection { id } => {
        let previous = std::mem::replace(&mut clipboard.primary, id);
        let Ok(()) = clipboard.retire_offer(previous);
      }
      ext_data_control_device_v1::Event::Finished => {
        let Ok(()) = Self::event_for_finished(clipboard, device);
      }
      ext_data_control_device_v1::Event::DataOffer { .. } => {}
      _newer_protocol_event => {}
    }

    Ok(())
  }

  event_created_child!(Clipboard, ExtDataControlDeviceV1, [
    ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
  ]);
}

impl Clipboard {
  fn event_for_finished(
    clipboard: &mut Self,
    device: &ExtDataControlDeviceV1,
  ) -> core::result::Result<(), Never> {
    let Ok(turn) = Watcher::handle(clipboard.session, session::Request::Finished);
    clipboard.session = turn.state;

    match turn.effect {
      Some(session::Work::Destroy) => device.destroy(),
      None | Some(session::Work::Transfer | session::Work::HandlePeers) => {}
    }

    Ok(())
  }
}

delegate_dispatch!(Clipboard: [ExtDataControlSourceV1: ()] => QueueEvents);

impl HandleEvent<ExtDataControlSourceV1, ()> for Clipboard {
  #[cfg_attr(
    dylint_lib = "explicit016_no_wildcard_arm",
    expect(
      explicit016_no_wildcard_arm,
      reason = "the compositor binds version 1 and this foreign event enum may contain events from newer versions"
    )
  )]
  fn event(
    clipboard: &mut Self,
    source: &ExtDataControlSourceV1,
    event: ext_data_control_source_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    match event {
      ext_data_control_source_v1::Event::Send { mime_type, fd } => {
        match clipboard.start_send(source.id(), &mime_type, fd) {
          Ok(()) => {}
          Err(fault) => {
            console_core_logging::debug!("couldn’t start sending clipboard contents: {fault}")
          }
        }
      }
      ext_data_control_source_v1::Event::Cancelled => {
        let Ok(()) = clipboard.cancel(source.id());
        source.destroy();
      }
      _newer_protocol_event => {}
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_cancelled_source_keeps_the_payload_until_its_pending_pipe_finishes() -> io::Result<()> {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let Ok(mut clipboard) = Clipboard::new(
      History::default(),
      now,
      Box::new(LocalTransferPipes(LocalPipes)),
    );
    let source = ObjectId::null();
    let payload = b"the active selection";
    clipboard.published.insert(
      source.clone(),
      Published {
        contents: Contents {
          format: Format::Text,
          bytes: Bytes::from(payload.to_vec()),
        },
        status: SourceStatus::Active,
      },
    );

    let (reader, writer) = console_operating_system_descriptors::notification_pipe()?;
    clipboard.start_send(source.clone(), "text/plain", writer)?;
    let Ok(()) = clipboard.cancel(source.clone());
    assert!(clipboard.published.contains_key(&source));
    assert_eq!(clipboard.outgoing.len(), 1);

    let Ok(()) = clipboard.deliver();
    let mut received = [0_u8; 64];
    let delivered = console_operating_system_descriptors::read_available(&reader, &mut received)
      .map(|count| received.get(..count))?;
    assert_eq!(delivered, Some(payload.as_slice()));
    assert!(!clipboard.published.contains_key(&source));
    assert!(clipboard.outgoing.is_empty());

    Ok(())
  }
}
