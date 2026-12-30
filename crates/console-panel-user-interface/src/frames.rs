//! The one picture on a card that changes while nobody presses anything.
//!
//! A row's square comes out of the picture store, at the size a row draws it,
//! made by another program for the next opening. A photograph being looked at
//! is drawn across most of the card, and a store of every one of those at that
//! size would be a store the size of the pictures folder -- so it is not kept
//! there. What is held here is the one picture on the screen: decoded on a
//! shared worker the first time a card asks for it. A newer request replaces
//! queued work and invalidates earlier replies.
//!
//! A film is the same picture changing. Whoever plays it hands each frame to
//! [`put`], and the frame replaces the last one. The decode that was started
//! for the still is what a film shows before it starts, and it cannot land on
//! top of a frame the player has already put.
//!
//! **The draw loop is told rather than asked.** The loop sleeps in `poll` until
//! the compositor says something, and a picture that finished decoding while it
//! slept would stay undrawn until the next press. So there is a socket here,
//! and every change says which of three things it is: a frame, which repaints
//! the picture's own rectangle and nothing else; the card, which draws the
//! whole card again from the rows it already has; and the rows, which asks the
//! page for them again, because a film's clock under the picture has moved on.
//! A frame thirty times a second is thirty rectangles, and the words, the bar
//! and the buttons are painted when they change and not when the film does.
//! During that paint the slot lends the current pixels and captions together.
//! The paint runs synchronously, so their borrow ends before the slot unlocks.
//!
//! The same socket is how a card is shut. The host sets a flag and waits for
//! the loop to end, and a flag is only read when the loop next wakes -- which,
//! with nothing loading, was up to a whole resting poll later. Measured, a
//! panel took as long as a tenth of a second to close, all of it spent asleep,
//! and the host could open nothing else meanwhile. So shutting says so here
//! too, and the loop wakes to read the flag at once.
//!
//! The incoming and outgoing panels can overlap during handoff. Each drawing
//! thread has its own queue so either can drain notices while the other sleeps.

use console_core_iteration::reject::*;

#[cfg(test)]
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_operation_slots::{InsertError, LatestOperation, ReplyStatus};
use console_core_time::Duration;
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError};

use console_concurrency::{LatestValue, WorkerStopped};
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_shapes::Pixels;
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_waiting::{Schedule, clock::LiveClock};

#[derive(Debug, Clone, PartialEq, Eq)]
enum FrameState {
  Decoding,
  Decoded(Pixels),
  Failed,
}

struct Looked {
  of: PathBuf,
  room: Size<u32>,
  held: FrameState,
  asked: Size<u32>,
  said: Vec<String>,
  device: DeviceTarget,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DecodeId(u64);

struct Decode {
  id: DecodeId,
  of: PathBuf,
  within: Size<u32>,
}

struct Resident {
  frame: Option<Looked>,
  pending: LatestOperation,
  worker: Option<LatestValue<Decode>>,
}

impl Resident {
  fn look(&mut self, of: &Path, room: Size<u32>) -> Result<Decode, InsertError> {
    self.frame = Some(Looked {
      of: of.to_path_buf(),
      room,
      held: FrameState::Decoding,
      asked: room,
      said: Vec::new(),
      device: DeviceTarget::Inactive,
    });

    self.request(of, room)
  }

  fn request(&mut self, of: &Path, within: Size<u32>) -> Result<Decode, InsertError> {
    let generation = self.pending.begin()?;
    Ok(Decode {
      id: DecodeId(generation),
      of: of.to_path_buf(),
      within,
    })
  }

  fn finish(&mut self, id: DecodeId, pixels: Option<Pixels>) -> Result<FrameReceived, Never> {
    let Ok(status) = self.pending.complete(id.0);

    match status {
      ReplyStatus::Current => self.publish(pixels),
      ReplyStatus::Stale => Ok(FrameReceived::No),
    }
  }

  fn publish(&mut self, pixels: Option<Pixels>) -> Result<FrameReceived, Never> {
    let frame = match self.frame.as_mut() {
      Some(frame) => frame,
      None => return Ok(FrameReceived::No),
    };

    match (pixels, &frame.held) {
      (Some(pixels_2), _) => frame.held = FrameState::Decoded(pixels_2),
      (None, FrameState::Decoding) => frame.held = FrameState::Failed,
      (None, FrameState::Decoded(_) | FrameState::Failed) => return Ok(FrameReceived::No),
    }

    Ok(FrameReceived::Yes)
  }

  fn submit(&mut self, request: Decode) -> io::Result<()> {
    let worker = match &mut self.worker {
      Some(worker) => worker,
      empty @ None => {
        let started = crate::background_work::PROCESS_JOBS.run(LatestValue::start(
          String::from("panel frame decoder"),
          decode,
        ))?;

        empty.insert(started)
      }
    };

    match worker.submit(request) {
      Ok(()) => Ok(()),
      Err(WorkerStopped) => {
        self.worker = None;
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
      }
    }
  }
}

enum DeviceTarget {
  Inactive,
  Waiting,
  Frame(DeviceFrame),
}

pub(crate) struct DeviceFrame {
  pub fd: OwnedFd,
  pub size: Size<u32>,
  pub stride: u32,
}

pub(crate) enum DeviceRetired {
  Yes,
  No,
}

pub enum DeviceInsertion {
  Stored,
  NotTargeted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
  Frame,
  Card,
  Rows,
  Closed,
  Accessibility,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WakeState {
  pub frame: FrameReceived,
  pub card: FrameReceived,
  pub rows: FrameReceived,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FrameReceived {
  Yes,
  #[default]
  No,
}

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "the one picture on the screen, handed from the thread that decoded or played it to the loop that draws it; the loop builds its rows from a page it did not write, so there is no value of its own this could be carried in"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "the wake dispatcher stores the latest compositor observation shared by all process-local surfaces"
  )
)]
static LOOKING_AT: Mutex<Resident> = Mutex::new(Resident {
  frame: None,
  pending: LatestOperation::EMPTY,
  worker: None,
});

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "panel producers publish notices without owning the active surfaces, which can overlap during handoff"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "each drawing thread registers its own wake socket and producers notify every live listener"
  )
)]
static LISTENERS: Mutex<Vec<UnixStream>> = Mutex::new(Vec::new());

pub struct WakeReceiver(UnixStream);

impl WakeReceiver {
  fn socket_pair() -> io::Result<(UnixStream, UnixStream)> {
    let (receiver, sender) = UnixStream::pair()?;
    receiver.set_nonblocking(true)?;
    sender.set_nonblocking(true)?;
    Ok((receiver, sender))
  }

  pub fn open() -> io::Result<Self> {
    let (receiver, sender) = Self::socket_pair()?;
    let mut registered = listeners()?;
    registered.retain(|peer| {
      let mut watch = [WatchSource::from((peer, Conditions::EMPTY))];

      match wait_sources(&mut watch, Some(&console_core_time::Duration::default())) {
        Ok(_ready) => {
          let [checked_peer] = watch;
          checked_peer.observed & (Conditions::CLOSED | Conditions::FAILED | Conditions::INVALID)
            == Conditions::EMPTY
        }
        Err(fault) => {
          let Ok(()) = report_wake_error(
            "checking a wake socket",
            fault,
            std::io::ErrorKind::Interrupted,
          );
          true
        }
      }
    });
    registered.push(sender);

    Ok(Self(receiver))
  }

  pub(crate) fn descriptor(&self) -> Result<BorrowedFd<'_>, Never> {
    Ok(self.0.as_fd())
  }

  pub fn state(&self) -> Result<WakeState, Never> {
    read_wakes(self.0.as_fd())
  }
}

fn try_listeners() -> io::Result<Option<MutexGuard<'static, Vec<UnixStream>>>> {
  match LISTENERS.try_lock() {
    Ok(registered) => Ok(Some(registered)),
    Err(TryLockError::WouldBlock) => Ok(None),
    Err(TryLockError::Poisoned(_inconsistent)) => {
      Err(io::Error::other("the wake queue registry is unavailable"))
    }
  }
}

fn listeners() -> io::Result<MutexGuard<'static, Vec<UnixStream>>> {
  let immediate = try_listeners()?;

  match immediate {
    Some(registered) => return Ok(registered),
    None => {}
  }

  let Ok(mut clock) = LiveClock::started();
  let Ok(schedule) = Schedule::asking_every(Duration::from_millis(100), Duration::from_millis(1));
  let waiting = console_waiting::Effect::run(
    console_waiting::until_some_handed_result(schedule, &mut (), |_| try_listeners()),
    &mut clock,
  )?;

  waiting.ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::TimedOut,
      "the wake queue registry stayed busy",
    )
  })
}

#[doc = "Uses services `Panels`."]
pub fn tell(what: Notice) -> Result<(), Never> {
  let byte = match what {
    Notice::Frame => b'f',
    Notice::Card => b'c',
    Notice::Rows => b'r',
    Notice::Closed => b's',
    Notice::Accessibility => b'a',
  };

  signal_ready(byte)
}

pub(crate) fn subscription_ready() -> Result<(), Never> {
  signal_ready(b'e')
}

fn report_wake_error(
  operation: &str,
  fault: std::io::Error,
  transient: std::io::ErrorKind,
) -> Result<(), Never> {
  match fault.kind().cmp(&transient) {
    std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      console_core_logging::warn!("console-panel: {operation}: {fault}");
    }
  }

  Ok(())
}

fn signal_ready(byte: u8) -> Result<(), Never> {
  let mut registered = match listeners() {
    Ok(registered) => registered,
    Err(fault) => {
      console_core_logging::warn!("console-panel: publishing a wake: {fault}");
      return Ok(());
    }
  };
  wake_listeners(&mut registered, byte)
}

fn wake_listeners(registered: &mut Vec<UnixStream>, byte: u8) -> Result<(), Never> {
  registered.retain(|destination| {
    match console_operating_system::sockets::send_packet(destination, &[byte]) {
      Ok(_) => true,
      Err(fault) => {
        use io::ErrorKind::{BrokenPipe, ConnectionReset, NotConnected, WouldBlock};
        let disconnected = matches!(fault.kind(), BrokenPipe | ConnectionReset | NotConnected);

        match (disconnected, fault.kind() == WouldBlock) {
          (true, _) => false,
          (false, true) => true,
          (false, false) => {
            console_core_logging::warn!("console-panel: waking the card: {fault}");
            true
          }
        }
      }
    }
  });

  Ok(())
}

fn read_wakes(told: BorrowedFd<'_>) -> Result<WakeState, Never> {
  let read = (0..1024).map_while(|_batch| {
    let mut read = [0u8; 64];

    match console_operating_system_descriptors::read_available(told, read.as_mut_slice()) {
      Ok(0) => None,
      Ok(many) => Some(read.into_iter().take(many)),
      Err(fault) => {
        let Ok(()) = report_wake_error(
          "reading the wake queue",
          fault,
          std::io::ErrorKind::WouldBlock,
        );
        None
      }
    }
  });

  Ok(read.flatten().fold(WakeState::default(), |heard, byte| {
    let Ok(updated) = heard.receive(byte);
    updated
  }))
}

impl WakeState {
  fn receive(mut self, byte: u8) -> Result<Self, Never> {
    match byte {
      b'f' => self.frame = FrameReceived::Yes,
      b'c' => self.card = FrameReceived::Yes,
      b'r' => self.rows = FrameReceived::Yes,
      _other => {}
    }

    Ok(self)
  }
}

pub fn current(of: &Path, room: Size<u32>) -> Result<Option<Pixels>, Never> {
  with_current(of, room, (), |(), pixels, _said| Ok(pixels.clone()))
}

pub(crate) fn snapshot(
  of: &Path,
  room: Size<u32>,
) -> Result<Option<(Pixels, Vec<String>)>, Never> {
  with_current(of, room, (), |(), pixels, said| {
    Ok((pixels.clone(), said.to_vec()))
  })
}

fn held_frame() -> Result<Option<MutexGuard<'static, Resident>>, Never> {
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the resident frame lock covers only bounded memory transfers and synchronous rendering views; image decoding and filesystem I/O run after releasing it"
    )
  )]
  let holding = LOOKING_AT.lock();

  Ok(match holding {
    Ok(frame) => Some(frame),
    Err(_resident_frame_is_inconsistent) => None,
  })
}

pub(crate) fn with_current<Context, T>(
  of: &Path,
  room: Size<u32>,
  context: Context,
  view: impl FnOnce(Context, &Pixels, &[String]) -> Result<T, Never>,
) -> Result<Option<T>, Never> {
  let Ok(resident) = held_frame();
  let mut holding = match resident {
    Some(frame) => frame,
    None => return Ok(None),
  };

  match holding
    .frame
    .as_mut()
    .reject(|looked| looked.of.as_path() != of)
  {
    Some(looked) => {
      looked.room = room;

      return looked.view(context, view);
    }
    None => {}
  }

  let request = holding.look(of, room);
  let Ok(()) = submit_decode(holding, request);

  Ok(None)
}

fn submit_decode(
  mut holding: MutexGuard<'_, Resident>,
  started: Result<Decode, InsertError>,
) -> Result<(), Never> {
  let request = match started {
    Ok(request) => request,
    Err(error) => {
      console_core_logging::warn!("starting picture decode: {error:?}");
      let Ok(changed) = holding.publish(None);
      drop(holding);
      return decoded_notice(changed);
    }
  };
  let id = request.id;

  match holding.submit(request) {
    Ok(()) => Ok(()),
    Err(fault) => {
      console_core_logging::warn!("console-panel: could not submit picture decode: {fault}");
      let Ok(changed) = holding.finish(id, None);
      drop(holding);

      decoded_notice(changed)
    }
  }
}

fn decode(request: Decode) -> Result<(), Never> {
  let Ok(cores) = SystemProcessorBudget::run(cores());
  let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    console_pictures::LocalPictureSources::run(console_pictures::decoded(
      cores,
      &request.of,
      request.within,
    ))
  }));
  let pixels = match decoded {
    Ok(Ok(pixels)) => pixels,
    Ok(Err(fault)) => {
      console_core_logging::warn!("console-panel: no picture: {fault}");
      None
    }
    Err(panic) => {
      let fault = console_program_lifetime::Defect::Panic(panic);
      console_core_logging::error!("console-panel: picture decoder {fault}");
      None
    }
  };
  let Ok(resident) = held_frame();
  let mut holding = match resident {
    Some(frame) => frame,
    None => return Ok(()),
  };
  let Ok(changed) = holding.finish(request.id, pixels);
  drop(holding);

  decoded_notice(changed)
}

fn decoded_notice(changed: FrameReceived) -> Result<(), Never> {
  match changed {
    FrameReceived::Yes => tell(Notice::Card),
    FrameReceived::No => Ok(()),
  }
}

pub fn sharpened(of: &Path, within: Size<u32>) -> Result<(), Never> {
  let Ok(resident) = held_frame();
  let mut holding = match resident {
    Some(frame) => frame,
    None => return Ok(()),
  };

  let Ok(plan) = holding.sharpen(of, within);

  match plan {
    Resize::Keep => Ok(()),
    Resize::Decode => {
      let request = holding.request(of, within);
      submit_decode(holding, request)
    }
  }
}

enum Resize {
  Keep,
  Decode,
}

impl Resident {
  fn sharpen(&mut self, of: &Path, within: Size<u32>) -> Result<Resize, Never> {
    let looked = match self.frame.as_mut() {
      Some(looked) => looked,
      None => return Ok(Resize::Keep),
    };

    match (
      looked.of.as_path() == of,
      &looked.held,
      within.width.cmp(&looked.asked.width),
      within.height.cmp(&looked.asked.height),
    ) {
      (true, FrameState::Decoded(_), std::cmp::Ordering::Greater, _)
      | (true, FrameState::Decoded(_), _, std::cmp::Ordering::Greater) => {}
      _ => return Ok(Resize::Keep),
    }

    looked.asked = within;

    Ok(Resize::Decode)
  }
}

pub fn room(of: &Path) -> Result<Option<Size<u32>>, Never> {
  let Ok(resident) = held_frame();
  let holding = match resident {
    Some(frame) => frame,
    None => return Ok(None),
  };

  Ok(
    holding
      .frame
      .as_ref()
      .reject(|looked| looked.of.as_path() != of)
      .map(|looked| looked.room),
  )
}

pub fn said(of: &Path) -> Result<Vec<String>, Never> {
  let Ok(resident) = held_frame();
  let holding = match resident {
    Some(frame) => frame,
    None => return Ok(Vec::new()),
  };

  Ok(
    match holding
      .frame
      .as_ref()
      .reject(|looked| looked.of.as_path() != of)
    {
      Some(looked) => looked.said.clone(),
      None => Vec::new(),
    },
  )
}

pub fn insert(of: &Path, pixels: Pixels, said: Vec<String>) -> Result<(), Never> {
  let Ok(resident) = held_frame();
  let mut holding = match resident {
    Some(frame) => frame,
    None => return Ok(()),
  };

  let looked = match holding
    .frame
    .as_mut()
    .reject(|frame| frame.of.as_path() != of)
  {
    Some(frame) => frame,
    None => return Ok(()),
  };
  looked.held = FrameState::Decoded(pixels);
  looked.asked = looked.room;
  looked.said = said;

  let Ok(()) = insert_for_device(looked);

  let Ok(()) = holding.pending.cancel();
  drop(holding);

  tell(Notice::Frame)
}

fn insert_for_device(looked: &mut Looked) -> Result<(), Never> {
  match looked.device {
    DeviceTarget::Frame(_) => looked.device = DeviceTarget::Waiting,
    DeviceTarget::Inactive | DeviceTarget::Waiting => {}
  }

  Ok(())
}

pub(crate) fn set_device_target(path: Option<&Path>) -> Result<DeviceRetired, Never> {
  let Ok(resident) = held_frame();
  let mut holding = match resident {
    Some(holding) => holding,
    None => return Ok(DeviceRetired::No),
  };

  match holding.frame.as_mut() {
    Some(looked) => looked.retarget(path),
    None => Ok(DeviceRetired::No),
  }
}

impl Looked {
  fn view<Context, T>(
    &self,
    context: Context,
    view: impl FnOnce(Context, &Pixels, &[String]) -> Result<T, Never>,
  ) -> Result<Option<T>, Never> {
    match &self.held {
      FrameState::Decoded(pixels) => view(context, pixels, &self.said).map(Some),
      FrameState::Decoding | FrameState::Failed => Ok(None),
    }
  }

  fn retarget(&mut self, path: Option<&Path>) -> Result<DeviceRetired, Never> {
    match path.cmp(&Some(self.of.as_path())) {
      std::cmp::Ordering::Equal => self.device.activate(),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => self.device.retire(),
    }
  }

  fn deliver(&mut self, frame: DeviceFrame) -> Result<DeviceInsertion, Never> {
    match self.device {
      DeviceTarget::Inactive => return Ok(DeviceInsertion::NotTargeted),
      DeviceTarget::Waiting | DeviceTarget::Frame(_) => {}
    }

    self.device = DeviceTarget::Frame(frame);
    self.said.clear();
    Ok(DeviceInsertion::Stored)
  }
}

impl DeviceTarget {
  fn activate(&mut self) -> Result<DeviceRetired, Never> {
    match self {
      Self::Inactive => *self = Self::Waiting,
      Self::Waiting | Self::Frame(_) => {}
    }

    Ok(DeviceRetired::No)
  }

  fn retire(&mut self) -> Result<DeviceRetired, Never> {
    match std::mem::replace(self, Self::Inactive) {
      Self::Frame(_) => Ok(DeviceRetired::Yes),
      Self::Inactive | Self::Waiting => Ok(DeviceRetired::No),
    }
  }
}

pub fn device_room(of: &Path) -> Result<Option<Size<u32>>, Never> {
  let Ok(resident) = held_frame();
  Ok(
    resident
      .as_deref()
      .and_then(|store| store.frame.as_ref())
      .reject(|looked| looked.of.as_path() != of)
      .reject(|looked| matches!(looked.device, DeviceTarget::Inactive))
      .map(|looked| looked.room),
  )
}

pub(crate) fn device_frame(of: &Path) -> io::Result<Option<DeviceFrame>> {
  let Ok(resident) = held_frame();
  let target = resident
    .as_deref()
    .and_then(|store| store.frame.as_ref())
    .reject(|looked| looked.of.as_path() != of)
    .map(|looked| &looked.device);

  match target {
    Some(DeviceTarget::Frame(frame)) => {
      let fd = frame.fd.try_clone()?;

      Ok(Some(DeviceFrame {
        fd,
        size: frame.size,
        stride: frame.stride,
      }))
    }
    Some(DeviceTarget::Inactive | DeviceTarget::Waiting) | None => Ok(None),
  }
}

pub fn insert_device(
  of: &Path,
  fd: OwnedFd,
  size: Size<u32>,
  stride: u32,
) -> Result<DeviceInsertion, Never> {
  let Ok(resident) = held_frame();
  let mut holding = match resident {
    Some(holding) => holding,
    None => return Ok(DeviceInsertion::NotTargeted),
  };
  let Ok(insertion) = holding.deliver_device(of, DeviceFrame { fd, size, stride });
  drop(holding);

  match insertion {
    DeviceInsertion::Stored => {
      let Ok(()) = tell(Notice::Frame);
    }
    DeviceInsertion::NotTargeted => {}
  }

  Ok(insertion)
}

impl Resident {
  fn deliver_device(&mut self, of: &Path, frame: DeviceFrame) -> Result<DeviceInsertion, Never> {
    match self
      .frame
      .as_mut()
      .reject(|current| current.of.as_path() != of)
    {
      Some(looked) => looked.deliver(frame),
      None => Ok(DeviceInsertion::NotTargeted),
    }
  }
}

#[cfg(test)]
#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "the picture on the screen is one per process and the tests share the process, so the tests that look at it take turns"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "these tests share the process wake endpoints and must serialize changes to that fixture"
  )
)]
static ONE_TEST_AT_A_TIME: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) fn serial_fixture() -> Result<MutexGuard<'static, ()>, Never> {
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "these finite tests must take turns using the single process wake channel and release the guard before returning"
    )
  )]
  let turn = ONE_TEST_AT_A_TIME.lock();

  Ok(console_core_synchronization::nonpoison::unpoison(turn))
}

#[cfg(test)]
pub(crate) fn a_red_picture(
  at: &Path,
  size: Size<u32>,
) -> Result<(), Box<dyn std::error::Error>> {
  let area = u64::from(size.width).within_limits_multiply(u64::from(size.height));
  let Ok(area_2) = console_core_number_conversion::index(area);
  let rgba = [255, 0, 0, 255].repeat(area_2);
  let written = console_core_portable_network_graphics_files::encoded(
    &console_core_portable_network_graphics_files::Picture { size, bytes: rgba },
  )?;

  console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(at, &written))?;

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::Duration;
  use std::cell::Cell;

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn overlapping_panels_do_not_drain_each_others_wakes() -> Result<(), Failure> {
    let Ok(_turn) = serial_fixture();
    let outgoing = WakeReceiver::open()?;
    let incoming = WakeReceiver::open()?;
    let Ok(()) = tell(Notice::Card);
    let Ok(outgoing_wake) = outgoing.state();
    let Ok(incoming_wake) = incoming.state();

    assert_eq!(outgoing_wake.card, FrameReceived::Yes);
    assert_eq!(incoming_wake.card, FrameReceived::Yes);
    Ok(())
  }

  fn a_frame(red: u8) -> Result<Pixels, Never> {
    Ok(Pixels {
      width: 2,
      height: 1,
      stride: 8,
      bytes: vec![red, 0, 0, 255, red, 0, 0, 255],
    })
  }

  #[test]
  fn an_old_decode_cannot_replace_the_same_picture_selected_again() -> Result<(), InsertError> {
    let mut resident = Resident {
      frame: None,
      pending: LatestOperation::EMPTY,
      worker: None,
    };
    let first = Path::new("first");
    let second = Path::new("second");
    let room = Size {
      width: 40,
      height: 30,
    };
    let old = resident.look(first, room)?;
    let _other = resident.look(second, room)?;
    let current = resident.look(first, room)?;
    let Ok(previous_pixels) = a_frame(10);
    let Ok(current_pixels) = a_frame(120);

    assert_eq!(
      resident.finish(old.id, Some(previous_pixels)),
      Ok(FrameReceived::No)
    );
    assert_eq!(
      resident.finish(current.id, Some(current_pixels.clone())),
      Ok(FrameReceived::Yes)
    );
    assert_eq!(
      resident.frame.map(|frame| frame.held),
      Some(FrameState::Decoded(current_pixels)),
    );
    Ok(())
  }

  fn fresh_picture() -> Result<std::path::PathBuf, Failure> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("panel-frames"),
    )?;
    let at = folder.join("panel-frames.png");
    a_red_picture(
      &at,
      Size {
        width: 40,
        height: 30,
      },
    )?;

    Ok(at)
  }

  #[test]
  fn a_picture_asked_for_is_decoded_away_from_the_loop_and_the_loop_is_told()
  -> Result<(), Failure> {
    let Ok(_turn) = serial_fixture();
    let (waking, at) = prepare_waking()?;
    let space = Size {
      width: 80,
      height: 80,
    };

    assert_eq!(
      current(&at, space),
      Ok(None),
      "the first ask is answered at once, with nothing yet"
    );

    let told = Cell::new(FrameReceived::No);
    let Ok(patience) = console_waiting::Schedule::of(Duration::from_secs(20));
    let Ok(drawn) =
      console_waiting::clock::LiveClock::run(console_waiting::until_some(patience, || {
        let Ok(heard) = waking.state();

        match heard.card {
          FrameReceived::Yes => told.set(FrameReceived::Yes),
          FrameReceived::No => {}
        }

        current(&at, space)
      }));
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_file(&at),
    )?;

    let drawn_2 = drawn.ok_or("the picture was never decoded")?;

    assert_eq!((drawn_2.width, drawn_2.height), (80, 60));

    check_heard(&waking, space, told)
  }

  #[cfg(test)]
  fn prepare_waking() -> Result<(WakeReceiver, PathBuf), Failure> {
    let waking = WakeReceiver::open()?;
    let at = fresh_picture()?;
    Ok((waking, at))
  }

  #[cfg(test)]
  fn check_heard(
    waking: &WakeReceiver,
    space: Size<u32>,
    told: Cell<FrameReceived>,
  ) -> Result<(), Failure> {
    let Ok(heard) = waking.state();

    match heard.card {
      FrameReceived::Yes => told.set(FrameReceived::Yes),
      FrameReceived::No => {}
    }

    assert_eq!(
      told.get(),
      FrameReceived::Yes,
      "the loop was never told the card had changed"
    );

    check_film_frames(waking, space)
  }

  fn check_film_frames(waking: &WakeReceiver, space: Size<u32>) -> Result<(), Failure> {
    let film = Path::new("/nowhere/a-film.mkv");
    let Ok(bright) = a_frame(200);
    let Ok(dim) = a_frame(9);

    assert_eq!(current(film, space), Ok(None));
    assert_eq!(room(film), Ok(Some(space)));

    let Ok(()) = insert(film, bright.clone(), vec![String::from("Hello")]);
    let Ok(heard_2) = waking.state();

    assert_eq!(
      heard_2.frame,
      FrameReceived::Yes,
      "a frame put is a frame the loop hears about"
    );
    assert_eq!(current(film, space), Ok(Some(bright.clone())));
    assert_eq!(
      said(film),
      Ok(vec![String::from("Hello")]),
      "what is said over a frame comes with it"
    );
    assert_eq!(said(Path::new("/nowhere/another.mkv")), Ok(Vec::new()));

    {
      let Ok(resident) = held_frame();
      let mut resident_2 = resident.ok_or("the frame store should still be open")?;
      let request = resident_2
        .request(film, space)
        .map_err(|_error| "decode rejected")?;
      let Ok(received) = resident_2.finish(request.id, None);
      assert_eq!(received, FrameReceived::No);
    }

    assert_eq!(
      current(film, space),
      Ok(Some(bright.clone())),
      "a late still does not cover a frame"
    );

    let Ok(()) = insert(Path::new("/nowhere/another.mkv"), dim, Vec::new());

    assert_eq!(
      current(film, space),
      Ok(Some(bright)),
      "a frame of a film nobody is looking at is dropped"
    );

    Ok(())
  }
}
