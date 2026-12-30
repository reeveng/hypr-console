//! The Wayland queue owns the live selection and its transfers. Only the
//! session watcher can retain completed offers or consult saved entries.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use console_core_time::ElapsedTime;
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, RegistryEvents, delegate_dispatch,
};
use console_waiting::clock::Instant;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixListener;

use client::backend::{ObjectId, WaylandError};
use client::globals::GlobalListContents;
use client::protocol::{wl_registry, wl_seat};
use client::{Connection, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child};
use console_core_bytes::Bytes;
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index};
use console_core_processes::pipe::{LocalPipes, PipeService};
use console_core_time::Duration;
use console_operating_system::descriptor_wait::{self, LocalPolling, Polling, Wake};
use console_operating_system::wayland::{client, protocols, registry};
use console_operating_system_descriptors::{Conditions, IoCondition, WatchSource, classify_io};
use protocols::ext::data_control::v1::client::{
  ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
  ext_data_control_manager_v1::ExtDataControlManagerV1,
  ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
  ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

use crate::copying::{self, Copying};
use crate::history::History;
use crate::ipc::{self, Effect, LocalClipboard, Peer, Reply, Request};
use crate::selection::{Contents, Format, OWN_OFFER, PNG, format};
use console_clipboard_client::Capture;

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

enum CaptureTransfer {
  Idle,
  Offered,
  Reading(Incoming),
}

struct Clipboard {
  pipes: Box<dyn TransferPipes>,
  selection: Option<ExtDataControlOfferV1>,
  primary: Option<ExtDataControlOfferV1>,
  offered: HashMap<ObjectId, Vec<String>>,
  incoming: CaptureTransfer,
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
  Ok(match classify_io(result) {
    Ok(count) => transfer::Request::Progress(count),
    Err((IoCondition::WouldBlock | IoCondition::Interrupted, _retry)) => {
      transfer::Request::Blocked
    }
    Err((IoCondition::Other, fault)) => {
      console_core_logging::debug!("clipboard transfer stopped: {fault}");
      transfer::Request::Failed
    }
  })
}

fn read_chunk<'a>(
  reply: &transfer::Request,
  buffer: &'a [u8],
) -> Result<Option<&'a [u8]>, Never> {
  Ok(match reply {
    transfer::Request::Progress(count) => {
      let Ok(end) = index(*count);
      buffer.get(..end)
    }
    transfer::Request::Blocked => Some(&[]),
    transfer::Request::Failed | transfer::Request::Ready(_) => None,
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
    self.append(reply, &buffer)
  }

  fn append(mut self, reply: transfer::Request, buffer: &[u8]) -> Result<Received, Never> {
    let Ok(chunk) = read_chunk(&reply, buffer);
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
  fn new(now: Instant, pipes: Box<dyn TransferPipes>) -> Result<Self, Never> {
    Ok(Self {
      pipes,
      selection: None,
      primary: None,
      offered: HashMap::new(),
      incoming: CaptureTransfer::Idle,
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

    self.incoming = new
      .as_ref()
      .map_or(CaptureTransfer::Idle, |_| CaptureTransfer::Offered);
    self.selection = new;
    Ok(())
  }

  fn receive_selection(&mut self) -> Result<Option<Incoming>, Never> {
    let offered = match &self.selection {
      Some(offered) => offered,
      None => return Ok(None),
    };
    let mimes: &[String] = self.offered.get(&offered.id()).map_or(&[], Vec::as_slice);

    match receive(offered, mimes, self.now, self.pipes.as_mut()) {
      Ok(transfer) => Ok(transfer),
      Err(fault) => {
        console_core_logging::debug!("couldn’t receive clipboard offer: {fault}");
        Ok(None)
      }
    }
  }

  #[doc = "Consume the offer once, even when paused. Resuming must never replay it."]
  fn take_incoming(&mut self, capture: Capture) -> Result<Option<Incoming>, Never> {
    let pending = std::mem::replace(&mut self.incoming, CaptureTransfer::Idle);

    match (capture, pending) {
      (Capture::Paused, _) | (Capture::Recording, CaptureTransfer::Idle) => Ok(None),
      (Capture::Recording, CaptureTransfer::Offered) => self.receive_selection(),
      (Capture::Recording, CaptureTransfer::Reading(transfer)) => Ok(Some(transfer)),
    }
  }

  fn ingest(&mut self, capture: Capture) -> Result<Option<Contents>, Never> {
    let Ok(incoming) = self.take_incoming(capture);
    let transfer = match incoming {
      Some(transfer) => transfer,
      None => return Ok(None),
    };
    let Ok(received) = transfer.read(self.now, self.pipes.io());

    match received {
      Received::Complete(contents) => Ok(Some(contents)),
      Received::Pending(remaining) => {
        self.incoming = CaptureTransfer::Reading(remaining);
        Ok(None)
      }
      Received::Discarded => Ok(None),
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

    let Ok(available) = self.send_length(&id, mime);
    let length = match available {
      Some(length) => length,
      None => return Ok(()),
    };
    self.queue_send(id, fd, length)
  }

  fn send_length(&self, id: &ObjectId, mime: &str) -> Result<Option<u32>, Never> {
    let published = match self.published.get(id) {
      Some(Published {
        status: SourceStatus::Active,
        contents,
      }) => contents,
      Some(Published {
        status: SourceStatus::Cancelled,
        ..
      })
      | None => return Ok(None),
    };
    let Ok(offered) = published.format.offered();

    match offered.iter().find(|wire| **wire == mime) {
      Some(_advertised) => {}
      None => return Ok(None),
    }

    published.length().map(Some)
  }

  fn queue_send(&mut self, id: ObjectId, fd: OwnedFd, length: u32) -> io::Result<()> {
    self.pipes.io().configure_nonblocking(fd.as_fd())?;
    let until = deadline(self.now)?;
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
    service: &Publisher<'_>,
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
    self.incoming = CaptureTransfer::Idle;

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

    self.paste_remote(connection, clock, polling)
  }

  fn paste_remote(
    &mut self,
    connection: &Connection,
    clock: &impl Fn() -> Instant,
    polling: &mut impl Polling,
  ) -> io::Result<Reply> {
    let Ok(offer) = self.text_offer();
    let (selection, mime) = match offer {
      Some(selected) => selected,
      None => return Ok(Reply::Unavailable),
    };
    let until = clock()
      .checked_add(PASTE_TIME)
      .ok_or_else(|| io::Error::other("clipboard paste deadline overflow"))?;
    let transfer = receive_mime(&selection, Format::Text, mime, until, self.pipes.as_mut())?;
    connection.flush().map_err(io::Error::other)?;

    transfer.paste(until, clock, self.pipes.io(), polling)
  }

  fn text_offer(&self) -> Result<Option<(ExtDataControlOfferV1, &'static str)>, Never> {
    let selection = match &self.selection {
      Some(current) => current,
      None => return Ok(None),
    };
    let offered = match self.offered.get(&selection.id()) {
      Some(mimes) => mimes.iter().map(String::as_str).collect::<HashSet<_>>(),
      None => return Ok(None),
    };
    let Ok(types) = Format::Text.offered();
    Ok(
      types
        .into_iter()
        .find(|mime| offered.contains(mime))
        .map(|mime| (selection.clone(), mime)),
    )
  }
}

impl Incoming {
  fn paste(
    mut self,
    until: Instant,
    clock: &impl Fn() -> Instant,
    pipes: &mut dyn PipeService,
    polling: &mut impl Polling,
  ) -> io::Result<Reply> {
    for _ in 0..64 {
      let received = self.paste_step(until, clock, pipes, polling)?;

      match received {
        Received::Complete(contents) => {
          let Ok(reply) = paste_text(&contents);
          return Ok(reply);
        }
        Received::Pending(next) => self = next,
        Received::Discarded => break,
      }
    }

    Ok(Reply::Unavailable)
  }

  fn paste_step(
    self,
    until: Instant,
    clock: &impl Fn() -> Instant,
    pipes: &mut dyn PipeService,
    polling: &mut impl Polling,
  ) -> io::Result<Received> {
    let wake = self.wait_for_paste(until, clock(), polling)?;

    match wake {
      Wake::Interrupted => Ok(Received::Pending(self)),
      Wake::TimedOut => Ok(Received::Discarded),
      Wake::Ready => {
        let Ok(received) = self.read(clock(), pipes);
        let Ok(bounded) = received.limit_paste();
        Ok(bounded)
      }
    }
  }

  fn wait_for_paste(
    &self,
    until: Instant,
    now: Instant,
    polling: &mut impl Polling,
  ) -> io::Result<Wake> {
    let remaining = match until.checked_duration_since(now) {
      Some(remaining) => remaining,
      None => return Ok(Wake::TimedOut),
    };
    let mut watched = [WatchSource::from((&self.fd, Conditions::READABLE))];
    descriptor_wait::wait(&mut watched, Some(remaining)).run(polling)
  }
}

impl Received {
  fn limit_paste(self) -> Result<Self, Never> {
    let pending = match &self {
      Self::Pending(next) => next,
      Self::Complete(_) | Self::Discarded => return Ok(self),
    };
    let Ok(length) = fitted::<_, u32>(pending.bytes.len());
    Ok(match length.cmp(&ipc::MAX_PASTE) {
      Ordering::Less | Ordering::Equal => self,
      Ordering::Greater => Self::Discarded,
    })
  }
}

impl<C: Fn() -> Instant, S: WatchServices, P: Polling> Driver<'_, C, S, P> {
  fn request(&mut self, request: Request) -> Result<Reply, Never> {
    let queue = self.queue.handle();

    match request {
      Request::ReadText => self.read_text(),
      Request::CopyText(text) => self.service.copy(
        Contents {
          format: Format::Text,
          bytes: Bytes::from(text),
        },
        &mut self.clipboard,
        &queue,
      ),
      Request::CopyPng(bytes) => self.service.copy(
        Contents {
          format: Format::Image(&PNG),
          bytes,
        },
        &mut self.clipboard,
        &queue,
      ),
      Request::Restore(id) => self.service.restore(id, &mut self.clipboard, &queue),
      history @ (Request::List | Request::Clear | Request::Pause(_)) => self
        .service
        .history_request(history, &mut self.clipboard.incoming, self.services),
    }
  }

  fn read_text(&mut self) -> Result<Reply, Never> {
    Ok(
      match self
        .clipboard
        .paste(self.service.publisher.connection, &self.clock, self.polling)
      {
        Ok(reply) => reply,
        Err(fault) => {
          console_core_logging::debug!("couldn’t read clipboard text: {}", fault.kind());
          Reply::Unavailable
        }
      },
    )
  }
}

impl Service<'_> {
  fn history_request(
    &mut self,
    request: Request,
    incoming: &mut CaptureTransfer,
    services: &mut impl ipc::SessionFiles,
  ) -> Result<Reply, Never> {
    match request {
      Request::List => {
        let Ok(entries) = self.history.previews();
        Ok(Reply::List {
          paused: self.history.capture,
          entries,
        })
      }
      Request::Clear => {
        *incoming = CaptureTransfer::Idle;
        let Ok(()) = self.history.clear();
        Ok(Reply::Finished)
      }
      Request::Pause(capture) => self.change_capture(capture, incoming, services),
      Request::ReadText | Request::CopyText(_) | Request::CopyPng(_) | Request::Restore(_) => {
        Ok(Reply::Unavailable)
      }
    }
  }

  fn restore(
    &mut self,
    id: u64,
    clipboard: &mut Clipboard,
    queue: &QueueHandle<Clipboard>,
  ) -> Result<Reply, Never> {
    let Ok(restored) = self.history.restore(id);

    match restored.cloned() {
      Some(contents) => clipboard.publish(contents, &self.publisher, queue),
      None => Ok(Reply::Unavailable),
    }
  }

  fn copy(
    &mut self,
    contents: Contents,
    clipboard: &mut Clipboard,
    queue: &QueueHandle<Clipboard>,
  ) -> Result<Reply, Never> {
    let Ok(initial) = Copying::initialize(&self.history.capture, None);
    let Ok(first) = Copying::handle(initial.state, copying::Request::Copy(contents));
    let finished = match first.effect {
      Some(copying::Effect::Publish(data)) => {
        let Ok(reply) = clipboard.publish(data, &self.publisher, queue);
        let Ok(turn) = Copying::handle(first.state, copying::Request::Published(reply));
        turn
      }
      None | Some(copying::Effect::Remember(_)) => first,
    };

    match (finished.state, finished.effect) {
      (copying::State::Finished(reply), Some(copying::Effect::Remember(data))) => {
        let Ok(()) = self.history.remember(data);
        Ok(reply)
      }
      (copying::State::Finished(reply), None) => Ok(reply),
      (copying::State::Ready(_) | copying::State::Publishing(_), _)
      | (copying::State::Finished(_), Some(copying::Effect::Publish(_))) => {
        Ok(Reply::Unavailable)
      }
    }
  }

  fn change_capture(
    &mut self,
    capture: Capture,
    incoming: &mut CaptureTransfer,
    services: &mut impl ipc::SessionFiles,
  ) -> Result<Reply, Never> {
    match ipc::set_capture(capture).run(services) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("couldn’t save clipboard privacy setting: {fault}");
        return Ok(Reply::Unavailable);
      }
    }

    self.history.capture = capture;
    *incoming = CaptureTransfer::Idle;

    Ok(Reply::Finished)
  }
}

type WatchError = Box<dyn std::error::Error>;

#[must_use = "this effect does nothing until it is run"]
pub fn read_system_text<Provider: SelectionServices>(
  clock: &impl console_core_time::MonotonicClock<Instant = Instant>,
) -> impl Effect<Option<String>, WatchError, Provider> {
  move |wayland: &mut Provider| {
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
  let Registered {
    mut queue,
    manager: _manager,
    device: _device,
  } = register(&connection)?;
  let Ok(mut clipboard) = Clipboard::new(clock(), services.transfer_pipes());
  queue.roundtrip(&mut clipboard)?;
  let paste = clipboard.paste(&connection, &clock, services)?;

  read_paste(paste)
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

pub trait WatchServices: ipc::SessionFiles + ipc::SessionSockets {
  fn restrict_process_dumps(&mut self) -> io::Result<()>;
}

pub struct LocalSelection;

impl console_operating_system::wayland::Connections for LocalSelection {
  fn connect(&mut self) -> Result<Connection, client::ConnectError> {
    console_operating_system::wayland::LocalWayland::run(
      console_operating_system::wayland::connect(),
    )
  }
}

impl Polling for LocalSelection {
  fn wait(
    &mut self,
    descriptors: &mut [WatchSource<'_>],
    timeout: Option<Duration>,
  ) -> io::Result<Wake> {
    descriptor_wait::wait(descriptors, timeout).run(&mut LocalPolling)
  }
}

impl SelectionServices for LocalSelection {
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
pub fn watch<Provider: WatchServices, Selection: SelectionServices>(
  seed: u64,
  clock: &impl console_core_time::MonotonicClock<Instant = Instant>,
) -> impl Effect<(), WatchError, (Provider, Selection)> {
  move |(services, selection): &mut (Provider, Selection)| {
    watch_with(
      seed,
      || {
        let Ok(now) = time_from(clock);

        now
      },
      services,
      selection,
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
  selection: &mut impl SelectionServices,
) -> Result<(), WatchError> {
  services.restrict_process_dumps()?;
  let connection = console_operating_system::wayland::connect().run(selection)?;
  let Registered {
    queue,
    manager,
    device,
  } = register(&connection)?;
  let listener = ipc::listen().run(services)?;
  let capture = ipc::capture().run(services)?;
  let Ok(history) = History::new(capture, seed);
  let Ok(clipboard) = Clipboard::new(clock(), selection.transfer_pipes());
  let service = Service {
    publisher: Publisher {
      connection: &connection,
      manager: &manager,
      device: &device,
    },
    listener: &listener,
    history,
  };

  Driver {
    service,
    queue,
    clipboard,
    clock,
    services,
    polling: selection,
    peers: VecDeque::new(),
  }
  .run()
}

struct Registered {
  queue: EventQueue<Clipboard>,
  manager: ExtDataControlManagerV1,
  device: ExtDataControlDeviceV1,
}

fn register(connection: &Connection) -> Result<Registered, WatchError> {
  let (globals, queue) = registry::queue::<Clipboard>(connection)?;
  let hand = queue.handle();
  let manager: ExtDataControlManagerV1 = globals.bind(&hand, 1..=1, ())?;
  let seat = registry::seat(&globals, &hand, 1..=1)?;
  let device = manager.get_data_device(&seat, &hand, ());
  Ok(Registered {
    queue,
    manager,
    device,
  })
}

struct Driver<'a, C, S, P> {
  service: Service<'a>,
  queue: EventQueue<Clipboard>,
  clipboard: Clipboard,
  clock: C,
  services: &'a mut S,
  polling: &'a mut P,
  peers: VecDeque<Peer>,
}

struct Publisher<'a> {
  connection: &'a Connection,
  manager: &'a ExtDataControlManagerV1,
  device: &'a ExtDataControlDeviceV1,
}

struct Service<'a> {
  publisher: Publisher<'a>,
  listener: &'a UnixListener,
  history: History,
}

impl Service<'_> {
  fn ingest(&mut self, clipboard: &mut Clipboard) -> Result<(), Never> {
    let Ok(complete) = clipboard.ingest(self.history.capture);

    match complete {
      Some(contents) => self.history.remember(contents),
      None => Ok(()),
    }
  }
}

impl<C: Fn() -> Instant, S: WatchServices, P: Polling> Driver<'_, C, S, P> {
  #[cfg_attr(
    dylint_lib = "explicit053_no_while",
    expect(
      explicit053_no_while,
      reason = "the clipboard service lives for its Wayland session and exits on a disconnect or an I/O failure rather than after a fixed number of events"
    )
  )]
  fn run(mut self) -> Result<(), WatchError> {
    while let Session::Connected = self.clipboard.session {
      self.tick()?;
    }

    Err(Box::new(io::Error::other("clipboard device disconnected")))
  }

  fn tick(&mut self) -> Result<(), WatchError> {
    let now = (self.clock)();
    self.clipboard.now = now;
    self.peers.retain(|peer| {
      let Ok(expires) = peer.expires();
      expires.is_some_and(|deadline| deadline > now)
    });
    self.queue.dispatch_pending(&mut self.clipboard)?;
    let Ok(turn) = Watcher::handle(self.clipboard.session, session::Request::Transfers);

    match turn.effect {
      Some(session::Work::Transfer) => self.transfer(),
      None | Some(session::Work::HandlePeers | session::Work::Destroy) => Ok(()),
    }
  }

  fn transfer(&mut self) -> Result<(), WatchError> {
    let Ok(()) = self.service.ingest(&mut self.clipboard);
    let Ok(()) = self.clipboard.deliver();
    let connection = self.service.publisher.connection;
    let flags = flush(connection)?;
    let read = match connection.prepare_read() {
      Some(guard) => guard,
      None => return Ok(()),
    };
    let ready = readiness(
      &self.service,
      &self.clipboard,
      &self.peers,
      flags,
      self.polling,
    )?;
    self.clipboard.now = (self.clock)();

    self.events(ready, read)
  }

  fn events(
    &mut self,
    ready: ReadyFds,
    read: client::backend::ReadEventsGuard,
  ) -> Result<(), WatchError> {
    match ready.wayland {
      Readiness::Ready => {
        read_events(read.read().map(|_count| ()))?;
        self.queue.dispatch_pending(&mut self.clipboard)?;
      }
      Readiness::Waiting => drop(read),
    }

    self.handle_peers(ready)
  }

  fn handle_peers(&mut self, ready: ReadyFds) -> Result<(), WatchError> {
    let Ok(turn) = Watcher::handle(self.clipboard.session, session::Request::Peers);

    match turn.effect {
      None | Some(session::Work::Transfer | session::Work::Destroy) => return Ok(()),
      Some(session::Work::HandlePeers) => {}
    }

    match ready.wayland {
      Readiness::Ready => self.service.ingest(&mut self.clipboard)?,
      Readiness::Waiting => {}
    }

    let Ok(()) = self.advance_peer(ready.peer);
    let Ok(()) = self.accept_peer(ready.listener);
    Ok(())
  }

  fn accept_peer(&mut self, ready: Readiness) -> Result<(), Never> {
    match ready {
      Readiness::Ready => match Peer::accept(self.service.listener, self.clipboard.now)
        .run(self.services.sockets())
      {
        Ok(peer) => self.peers.push_back(peer),
        Err(fault) => console_core_logging::debug!("couldn’t accept clipboard request: {fault}"),
      },
      Readiness::Waiting => {}
    }

    Ok(())
  }

  fn take_peer(&mut self, ready: Option<u64>) -> Result<Option<Peer>, Never> {
    let at = match ready {
      Some(at) => at,
      None => return Ok(None),
    };
    let Ok(position) = index(at);
    let peer = self.peers.remove(position);
    Ok(peer.reject(|client| {
      let Ok(expires) = client.expires();
      expires.is_none_or(|deadline| deadline <= self.clipboard.now)
    }))
  }

  fn advance_peer(&mut self, ready: Option<u64>) -> Result<(), Never> {
    let Ok(selected) = self.take_peer(ready);
    let peer = match selected {
      Some(peer) => peer,
      None => return Ok(()),
    };
    let Ok(first) = peer.request_bytes();
    let used = self.peers.iter().fold(first, |total, other| {
      let Ok(bytes) = other.request_bytes();
      total.within_limits_add(bytes)
    });
    let room = ipc::REQUEST_MEMORY.within_limits_subtract(used);
    let completed = peer.ready(room, self.clipboard.now, self, Self::request);

    match completed {
      Ok(Some(waiting)) => self.peers.push_back(waiting),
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
  service: &Service<'_>,
  clipboard: &Clipboard,
  peers: &VecDeque<Peer>,
  flags: Conditions,
  polling: &mut impl Polling,
) -> io::Result<ReadyFds> {
  let Ok(count) = fixed_index(peers.len());
  let Ok(mut fds) = sources(service, clipboard, peers, flags, count);
  let transfer = (!matches!(
    (&clipboard.incoming, clipboard.outgoing.len()),
    (CaptureTransfer::Idle, 0)
  ))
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

fn sources<'a>(
  service: &'a Service<'_>,
  clipboard: &'a Clipboard,
  peers: &'a VecDeque<Peer>,
  flags: Conditions,
  count: u64,
) -> Result<Vec<WatchSource<'a>>, Never> {
  let listener_flags = match count.cmp(&ipc::PEERS) {
    Ordering::Less => Conditions::READABLE,
    Ordering::Greater | Ordering::Equal => Conditions::EMPTY,
  };
  let mut fds = vec![
    WatchSource::from((service.publisher.connection, flags)),
    WatchSource::from((service.listener, listener_flags)),
  ];

  for peer in peers {
    let Ok((socket, interest)) = peer.socket();
    fds.push(WatchSource::from((socket, interest)));
  }

  let Ok(()) = clipboard.watch_pipes(&mut fds);
  Ok(fds)
}

impl Clipboard {
  fn watch_pipes<'a>(&'a self, fds: &mut Vec<WatchSource<'a>>) -> Result<(), Never> {
    match &self.incoming {
      CaptureTransfer::Reading(incoming) => {
        fds.push(WatchSource::from((&incoming.fd, Conditions::READABLE)))
      }
      CaptureTransfer::Idle | CaptureTransfer::Offered => {}
    }

    for outgoing in &self.outgoing {
      fds.push(WatchSource::from((&outgoing.fd, Conditions::WRITABLE)));
    }

    Ok(())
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
    let Ok(turn) = Watcher::handle(clipboard.session, session::Request::Disconnect);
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
  fn paused_capture_discards_a_pending_transfer_without_replaying_it() -> io::Result<()> {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let Ok(mut clipboard) = Clipboard::new(now, Box::new(LocalTransferPipes(LocalPipes)));

    for capture in [Capture::Paused, Capture::Recording] {
      let (reader, writer) = console_operating_system_descriptors::notification_pipe()?;
      drop(writer);
      let until = deadline(now)?;
      clipboard.incoming = CaptureTransfer::Reading(Incoming {
        fd: reader,
        format: Format::Text,
        bytes: b"completed selection".to_vec(),
        state: transfer::State::Reading { until, room: 64 },
      });

      let Ok(received) = clipboard.ingest(capture);

      match capture {
        Capture::Paused => assert!(received.is_none()),
        Capture::Recording => assert_eq!(
          received.as_ref().map(|contents| contents.bytes.as_ref()),
          Some(b"completed selection".as_slice())
        ),
      }

      let Ok(replayed) = clipboard.ingest(Capture::Recording);
      assert!(replayed.is_none());
    }

    Ok(())
  }

  #[test]
  fn a_cancelled_source_keeps_the_payload_until_its_pending_pipe_finishes() -> io::Result<()> {
    let Ok(now) =
      console_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let Ok(mut clipboard) = Clipboard::new(now, Box::new(LocalTransferPipes(LocalPipes)));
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
