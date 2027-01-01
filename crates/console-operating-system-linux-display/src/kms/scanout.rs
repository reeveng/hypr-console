//! Scan out an extended desktop through one DRM card and one session lease.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply};
use console_core_iteration::reject::*;
mod hdr;
mod pointer;
mod signal;
pub use signal::{AdaptiveSync, DynamicRange, Signal};

use super::presentation::{Completion, Presentations, Progress, Slot};
use super::routing;
use super::session::{DeviceLease, Session};
use super::shared_frame::{Displayed, Presentation, Producer, SharedFrame};
use console_core_effect::portable::Effect;
use console_core_geometry::Size;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index};
use console_core_time::{Duration, DurationArithmetic};
use console_operating_system_files_local::transactions::DeviceKind;
use console_operating_system_files_local::transactions::device;
use console_operating_system_linux_descriptor_polling::{Conditions, WatchSource};
use console_operating_system_linux_descriptor_polling::{
  LocalPolling, Polling, Readiness, Wake, wait,
};
use console_operating_system_waiting::clock::{Clock, LiveClock};
use drm::buffer::{Buffer, DrmFourcc};
use drm::control::{
  self, Device, Event, ModeFlags, ModeTypeFlags, PageFlipFlags, ResourceHandles, connector, crtc,
  dumbbuffer, encoder, framebuffer,
};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;

struct Card {
  node: u32,
  descriptor: OwnedFd,
  _lease: DeviceLease,
}

impl AsFd for Card {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.descriptor.as_fd()
  }
}

impl drm::Device for Card {}

impl Device for Card {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Connector(connector::Handle);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ConnectedOutput {
  pub connector: Connector,
  pub interface: &'static str,
  pub number: u32,
  timing: control::Mode,
}

impl ConnectedOutput {
  pub fn size(self) -> Result<Size<u32>, Never> {
    mode_size(self.timing)
  }

  pub fn refresh_millihertz(self) -> Result<u32, Never> {
    mode_refresh(self.timing)
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OutputMode {
  pub size: Size<u32>,
  pub refresh_millihertz: u32,
  pub pitch: u32,
  pub slot: Slot,
}

pub enum Submission {
  Queued,
  WaitingForFlip,
}

pub enum SharedSubmission {
  Queued,
  WaitingForDisplay,
  WaitingForProducer,
  Interrupted,
}

#[derive(Clone, Copy)]
pub enum PresentationClock {
  Monotonic,
  Unverified,
}

pub struct PresentedOutput {
  pub adaptive_sync: AdaptiveSync,
  pub connector: Connector,
  pub timestamp: Duration,
  pub sequence: u64,
}

pub struct Presented {
  pub latest: Duration,
  pub outputs: Vec<PresentedOutput>,
  pub clock: PresentationClock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
  On,
  Off,
}

pub struct Scanout {
  card: Card,
  previous: Vec<Previous>,
  outputs: Vec<Head>,
  head_by_controller: HashMap<crtc::Handle, u64>,
  pointer: pointer::Pointer,
  flips: Presentations,
  clock: PresentationClock,
}

struct Head {
  output: ConnectedOutput,
  controller: crtc::Handle,
  first: Frame,
  second: Frame,
  power: Power,
  shared: Presentation,
  signal: signal::Applied,
}

struct Frame {
  staging: hdr::Staging,
  buffer: dumbbuffer::DumbBuffer,
  framebuffer: framebuffer::Handle,
}

struct Route {
  output: ConnectedOutput,
  controllers: Vec<crtc::Handle>,
  original: Option<crtc::Handle>,
}

struct DiscoveredOutput {
  connector: connector::Info,
  original: Option<crtc::Handle>,
  timing: Option<control::Mode>,
}

struct Configuration {
  output: ConnectedOutput,
  controller: crtc::Handle,
  previous: Vec<Previous>,
}

#[derive(Clone)]
struct Previous {
  order: u64,
  controller: crtc::Info,
  connectors: Vec<connector::Handle>,
}

impl Scanout {
  pub fn open(session: &Session, path: &Path) -> io::Result<Self> {
    Self::open_with_modes(session, path, |_, _, _| None)
  }

  #[doc = "A rank of zero is the best configured timing. Unranked modes remain available as fallbacks."]
  pub fn open_with_modes(
    session: &Session,
    path: &Path,
    rank: impl FnMut(&str, Size<u32>, u32) -> Option<u32>,
  ) -> io::Result<Self> {
    Self::open_with_power(session, path, Power::On, rank)
  }

  pub fn open_with_power(
    session: &Session,
    path: &Path,
    power: Power,
    rank: impl FnMut(&str, Size<u32>, u32) -> Option<u32>,
  ) -> io::Result<Self> {
    Self::open_with_signals(session, path, power, rank, |_| Signal::default())
  }

  pub fn open_with_signals(
    session: &Session,
    path: &Path,
    power: Power,
    rank: impl FnMut(&str, Size<u32>, u32) -> Option<u32>,
    mut signal: impl FnMut(&str) -> Signal,
  ) -> io::Result<Self> {
    let card = Self::open_card(session, path)?;
    let configurations = plans(&card, rank)?;
    let clock = match drm::Device::get_driver_capability(
      &card,
      drm::DriverCapability::MonotonicTimestamp,
    ) {
      Ok(1..) => PresentationClock::Monotonic,
      Ok(0) => PresentationClock::Unverified,
      Err(fault) => {
        console_core_logging::debug!(
          "could not verify whether DRM presentation timestamps are monotonic: {fault}"
        );

        PresentationClock::Unverified
      }
    };
    let mut scanout = Self {
      card,
      previous: Vec::new(),
      outputs: Vec::new(),
      head_by_controller: HashMap::new(),
      pointer: pointer::Pointer::default(),
      flips: Presentations::default(),
      clock,
    };

    let mut saved = HashSet::new();

    for configuration in configurations {
      scanout.configure(configuration, power, &mut saved)?;
    }

    scanout.verify_routes()?;

    for head in &mut scanout.outputs {
      let name = format!("{}-{}", head.output.interface, head.output.number);
      let Ok(()) = head.configure_signal(&scanout.card, signal(&name));
    }

    Ok(scanout)
  }

  fn verify_routes(&self) -> io::Result<()> {
    for head in self.outputs.iter().reject(|head| head.power != Power::On) {
      let output = self.card.get_connector(head.output.connector.0, false)?;
      let controller = attached_controller(&self.card, &output)?;

      match controller.map(|id| u32::from(id).cmp(&u32::from(head.controller))) {
        Some(Ordering::Equal) => {}
        Some(Ordering::Less | Ordering::Greater) | None => {
          return Err(io::Error::other(format!(
            "the DRM card did not retain the route for {output}"
          )));
        }
      }
    }

    Ok(())
  }

  fn configure(
    &mut self,
    configuration: Configuration,
    power: Power,
    saved: &mut HashSet<crtc::Handle>,
  ) -> io::Result<()> {
    let output = configuration.output;
    let controller = configuration.controller;
    let Ok(size) = output.size();
    let first = Frame::open(&self.card, size)?;
    let second = match Frame::open(&self.card, size) {
      Ok(frame) => frame,
      Err(fault) => {
        let Ok(()) = first.release(&self.card);
        return Err(fault);
      }
    };

    let mut head = Head {
      output,
      controller,
      first,
      second,
      power,
      shared: Presentation::default(),
      signal: signal::Applied::default(),
    };

    match head.set_power(&self.card, power, Slot::First) {
      Ok(()) => {}
      Err(fault) => {
        let Ok(()) = head.first.release(&self.card);
        let Ok(()) = head.second.release(&self.card);
        return Err(fault);
      }
    }

    for state in configuration.previous {
      match saved.insert(state.controller.handle()).then_some(state) {
        Some(unseen) => self.previous.push(unseen),
        None => {}
      }
    }

    let Ok(position) = fixed_index(self.outputs.len());
    let _previous = self.head_by_controller.insert(controller, position);
    self.outputs.push(head);
    let Ok(()) = self.flips.add(controller);

    Ok(())
  }

  fn open_card(session: &Session, path: &Path) -> io::Result<Card> {
    let lease = session.lease(path)?;
    let descriptor = lease.descriptor()?;
    let stat = Self::open_stat(&descriptor)?;

    let flags = fcntl_getfl(&descriptor)?;
    fcntl_setfl(&descriptor, flags | OFlags::NONBLOCK)?;
    Ok(Card {
      node: stat.minor,
      descriptor,
      _lease: lease,
    })
  }

  fn open_stat(
    descriptor: &OwnedFd,
  ) -> io::Result<console_operating_system_files_local::transactions::Device> {
    let stat = device(descriptor)?;

    match (stat.kind, stat.major, stat.minor) {
      (DeviceKind::Character, 226, 0..=63) => {}
      _ => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidInput,
          "expected a DRM primary card node (/dev/dri/cardN)",
        ));
      }
    }

    Ok(stat)
  }

  #[doc = "The kernel device number identifies the same hardware through any symlink, so another path cannot acquire a second lease."]
  pub fn node_number(&self) -> Result<u32, Never> {
    Ok(self.card.node)
  }

  pub fn outputs(&self) -> Result<impl Iterator<Item = ConnectedOutput> + '_, Never> {
    Ok(self.outputs.iter().map(|head| head.output))
  }

  pub fn available_modes(&self, connector: Connector) -> io::Result<Vec<(Size<u32>, u32)>> {
    let display = self.card.get_connector(connector.0, false)?;
    Ok(
      display
        .modes()
        .iter()
        .map(|mode| {
          let Ok(size) = mode_size(*mode);
          let Ok(refresh_millihertz) = mode_refresh(*mode);
          (size, refresh_millihertz)
        })
        .collect(),
    )
  }

  pub fn probe_outputs(&self) -> io::Result<Vec<ConnectedOutput>> {
    self.probe_outputs_with_modes(|_, _, _| None)
  }

  pub fn probe_outputs_with_modes(
    &self,
    rank: impl FnMut(&str, Size<u32>, u32) -> Option<u32>,
  ) -> io::Result<Vec<ConnectedOutput>> {
    let configured = plans(&self.card, rank)?;

    Ok(configured.into_iter().map(|plan| plan.output).collect())
  }

  pub fn submit(
    &mut self,
    mut paint: impl FnMut(Connector, &mut [u8], OutputMode) -> io::Result<()>,
  ) -> io::Result<Submission> {
    self.submit_with(&mut paint, |draw, connector, pixels, mode| {
      draw(connector, pixels, mode)
    })
  }

  /// Export only an idle SDR back buffer. The session owner retains exclusive
  /// use of this slot until the renderer finishes or the card is retired.
  pub fn back_buffer(&self, connector: Connector) -> io::Result<(OwnedFd, OutputMode)> {
    let head = self
      .outputs
      .iter()
      .find(|head| (head.output.connector, head.power) == (connector, Power::On))
      .ok_or_else(|| io::Error::other("inactive DRM connector"))?;
    match head.signal.color {
      signal::AppliedColor::Sdr => {}
      signal::AppliedColor::Hdr10 { .. } => {
        return Err(io::Error::from(io::ErrorKind::Unsupported));
      }
    }
    let Ok(writable) = self.flips.writable(head.controller);
    let slot = writable.ok_or_else(|| io::Error::from(io::ErrorKind::WouldBlock))?;
    let frame = match slot {
      Slot::First => &head.first,
      Slot::Second => &head.second,
    };
    let flags = (OFlags::CLOEXEC | OFlags::RDWR).bits();
    let descriptor = self.card.buffer_to_prime_fd(frame.buffer.handle(), flags)?;
    let Ok(size) = head.output.size();
    let Ok(refresh_millihertz) = head.output.refresh_millihertz();
    Ok((
      descriptor,
      OutputMode {
        size,
        refresh_millihertz,
        pitch: frame.buffer.pitch(),
        slot,
      },
    ))
  }

  /// The rendering fence must have signalled on this same active session.
  pub fn present_back_buffer(&mut self, connector: Connector, slot: Slot) -> io::Result<()> {
    let head = self
      .outputs
      .iter_mut()
      .find(|head| (head.output.connector, head.power) == (connector, Power::On))
      .ok_or_else(|| io::Error::other("inactive DRM connector"))?;
    let Ok(writable) = self.flips.writable(head.controller);
    (writable == Some(slot))
      .then_some(())
      .ok_or_else(|| io::Error::other("stale DRM back buffer"))?;
    let frame = match slot {
      Slot::First => &head.first,
      Slot::Second => &head.second,
    };
    self.card.page_flip(
      head.controller,
      frame.framebuffer,
      PageFlipFlags::EVENT,
      None,
    )?;
    let Ok(()) = self.flips.queued(head.controller, slot);
    let Ok(()) = head.shared.queued(Displayed::Software);
    Ok(())
  }

  #[doc = "Queue one output independently. Read completions with presented_outputs."]
  pub fn submit_output<Dependency>(
    &mut self,
    connector: Connector,
    dependency: &mut Dependency,
    mut paint: impl FnMut(&mut Dependency, Connector, &mut [u8], OutputMode) -> io::Result<()>,
  ) -> io::Result<Submission> {
    let head = self
      .outputs
      .iter_mut()
      .find(|head| (&head.output.connector, &head.power) == (&connector, &Power::On))
      .ok_or_else(|| io::Error::other("inactive DRM connector"))?;
    let slot = match self.flips.writable(head.controller) {
      Ok(Some(slot)) => slot,
      Ok(None) => return Ok(Submission::WaitingForFlip),
    };
    let buffer = head.paint(&self.card, slot, dependency, &mut paint)?;
    self
      .card
      .page_flip(head.controller, buffer, PageFlipFlags::EVENT, None)?;
    let Ok(()) = self.flips.queued(head.controller, slot);
    let Ok(()) = head.shared.queued(Displayed::Software);

    Ok(Submission::Queued)
  }

  pub fn submit_with<Dependency>(
    &mut self,
    dependency: &mut Dependency,
    mut paint: impl FnMut(&mut Dependency, Connector, &mut [u8], OutputMode) -> io::Result<()>,
  ) -> io::Result<Submission> {
    let Ok(progress) = self.flips.progress();

    match progress {
      Progress::Ready => {}
      Progress::Waiting => return Ok(Submission::WaitingForFlip),
    }

    let mut pending = Vec::new();

    for head in self
      .outputs
      .iter_mut()
      .reject(|head| head.power != Power::On)
    {
      let Ok(writable) = self.flips.writable(head.controller);
      let slot = match writable {
        Some(ready) => ready,
        None => return Ok(Submission::WaitingForFlip),
      };
      let buffer = head.paint(&self.card, slot, dependency, &mut paint)?;
      pending.push((head, buffer, slot));
    }

    match pending.as_slice() {
      [] => return Ok(Submission::WaitingForFlip),
      [_, ..] => {}
    }

    for (head, buffer, slot) in pending {
      let queued = self
        .card
        .page_flip(head.controller, buffer, PageFlipFlags::EVENT, None);

      match queued {
        Ok(()) => {
          let Ok(()) = self.flips.queued(head.controller, slot);
          let Ok(()) = head.shared.queued(Displayed::Software);
        }
        Err(fault) => {
          let Ok(()) = self.flips.abort_batch();
          return Err(fault);
        }
      }
    }

    Ok(Submission::Queued)
  }

  pub fn dynamic_range(&self, connector: Connector) -> Result<Option<DynamicRange>, Never> {
    Ok(
      self
        .outputs
        .iter()
        .find(|head| head.output.connector == connector)
        .map(|head| match head.signal.color {
          signal::AppliedColor::Sdr => DynamicRange::Sdr,
          signal::AppliedColor::Hdr10 { .. } => DynamicRange::Hdr10,
        }),
    )
  }

  #[doc = "Queue one mode-sized linear XRGB8888 or HDR XRGB2101010 DMA buffer on an active output. Keep the buffer contents unchanged until a later flip has replaced it or the output is disabled. A rejected import or flip leaves the previous frame visible."]
  pub fn submit_shared(
    &mut self,
    connector: Connector,
    source: SharedFrame<'_>,
    polling: &mut impl Polling,
  ) -> io::Result<SharedSubmission> {
    let active = self
      .outputs
      .iter()
      .find(|head| (&head.output.connector, &head.power) == (&connector, &Power::On))
      .ok_or_else(|| io::Error::other("the shared buffer output is disabled or disconnected"))?;

    match (&active.signal.color, source.range) {
      (signal::AppliedColor::Hdr10 { .. }, DynamicRange::Hdr10)
      | (signal::AppliedColor::Sdr, DynamicRange::Sdr) => {}
      _ => {
        return Err(io::Error::other(
          "buffer encoding does not match the output signal",
        ));
      }
    }

    let Ok(size) = active.output.size();

    match (
      source.size.width.cmp(&size.width),
      source.size.height.cmp(&size.height),
    ) {
      (Ordering::Equal, Ordering::Equal) => {}
      (Ordering::Less | Ordering::Greater, _)
      | (Ordering::Equal, Ordering::Less | Ordering::Greater) => {
        return Err(io::Error::other(
          "the shared buffer must match the output mode",
        ));
      }
    }

    let controller = active.controller;
    let controller_position = self
      .head_by_controller
      .get(&controller)
      .ok_or_else(|| io::Error::other("missing shared buffer output"))?;
    let Ok(position) = index(*controller_position);
    let Ok(writable) = self.flips.writable(controller);
    let slot = match writable {
      Some(slot) => slot,
      None => return Ok(SharedSubmission::WaitingForDisplay),
    };
    let producer = source.producer().run(polling)?;

    match producer {
      Producer::Ready => {}
      Producer::Writing => return Ok(SharedSubmission::WaitingForProducer),
      Producer::Interrupted => return Ok(SharedSubmission::Interrupted),
    }

    let owned = self
      .outputs
      .iter()
      .flat_map(|output| [output.first.buffer.handle(), output.second.buffer.handle()]);
    let framebuffer = source.import(&self.card, owned)?;
    let head = match self.outputs.get_mut(position) {
      Some(output) => output,
      None => {
        let Ok(()) = Displayed::Shared(framebuffer).release(&self.card);

        return Err(io::Error::other("missing shared buffer output"));
      }
    };

    match self
      .card
      .page_flip(controller, framebuffer, PageFlipFlags::EVENT, None)
    {
      Ok(()) => {
        let Ok(()) = head.shared.queued(Displayed::Shared(framebuffer));
        let Ok(()) = self.flips.queue_with_next_writable(controller, slot);

        Ok(SharedSubmission::Queued)
      }
      Err(fault) => {
        let Ok(()) = Displayed::Shared(framebuffer).release(&self.card);

        Err(fault)
      }
    }
  }

  pub fn power(&self) -> Result<Power, Never> {
    let active = self.outputs.iter().find_map(|head| match head.power {
      Power::On => Some(Power::On),
      Power::Off => None,
    });

    Ok(match active {
      Some(power) => power,
      None => Power::Off,
    })
  }

  #[doc = "New scanout buffers are painted before the connectors can display them."]
  pub fn set_power(
    &mut self,
    power: Power,
    mut paint: impl FnMut(Connector, &mut [u8], OutputMode) -> io::Result<()>,
  ) -> io::Result<()> {
    self.set_power_with(power, &mut paint, |draw, connector, pixels, mode| {
      draw(connector, pixels, mode)
    })
  }

  pub fn set_power_with<Dependency>(
    &mut self,
    power: Power,
    dependency: &mut Dependency,
    mut paint: impl FnMut(&mut Dependency, Connector, &mut [u8], OutputMode) -> io::Result<()>,
  ) -> io::Result<()> {
    let Ok(progress) = self.flips.progress();

    match progress {
      Progress::Ready => {}
      Progress::Waiting => return Err(io::Error::from(io::ErrorKind::WouldBlock)),
    }

    self.pointer.hide(&self.card)?;
    let mut changes = Vec::new();

    for head in self.outputs.iter_mut().reject(|head| head.power == power) {
      let Ok(slot) = self.flips.writable(head.controller);
      let writable = slot.ok_or_else(|| io::Error::other("missing writable DRM buffer"))?;

      let _buffer = head.paint(&self.card, writable, dependency, &mut paint)?;
      changes.push((head, writable));
    }

    apply_power(
      changes,
      power,
      &mut (&self.card, &mut self.flips),
      |head, requested, slot, (card, flips)| {
        head.set_power(card, requested, slot)?;

        match requested {
          Power::On => {
            let Ok(()) = flips.modeset(head.controller, slot);
          }
          Power::Off => {}
        }

        Ok(())
      },
    )
  }

  pub fn presentation_clock(&self) -> Result<PresentationClock, Never> {
    Ok(self.clock)
  }

  pub fn presented(&mut self) -> io::Result<Option<Presented>> {
    self.collect_events(Presentations::finish_batch)
  }

  #[doc = "Return completed connectors immediately, including while peers are in flight."]
  pub fn presented_outputs(&mut self) -> io::Result<Option<Presented>> {
    self.collect_events(Presentations::drain_flips)
  }

  fn collect_events(
    &mut self,
    collect: impl FnOnce(&mut Presentations) -> Result<Option<Vec<super::presentation::Flip>>, Never>,
  ) -> io::Result<Option<Presented>> {
    let events = match self.card.receive_events() {
      Ok(events) => events,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
        Ordering::Equal => return Ok(None),
        Ordering::Less | Ordering::Greater => return Err(fault),
      },
    };

    for event in events {
      match event {
        Event::PageFlip(flip) => {
          let Ok(()) = self.collect_events_for_page_flip(&flip);
        }
        Event::Vblank(_) | Event::Unknown(_) => {}
      }
    }

    let Ok(batch) = collect(&mut self.flips);

    Ok(batch.and_then(|flips| {
      let latest = flips.iter().map(|flip| flip.timestamp).max()?;
      let outputs = flips
        .into_iter()
        .flat_map(|flip| {
          let offset = self.head_by_controller.get(&flip.controller)?;
          let Ok(position) = index(*offset);
          self.outputs.get(position).map(|head| {
            let Ok(adaptive_sync) = head.signal.adaptive_sync();

            PresentedOutput {
              adaptive_sync,
              connector: head.output.connector,
              timestamp: flip.timestamp,
              sequence: flip.sequence,
            }
          })
        })
        .collect();

      Some(Presented {
        latest,
        outputs,
        clock: self.clock,
      })
    }))
  }

  fn collect_events_for_page_flip(
    &mut self,
    flip: &drm::control::PageFlipEvent,
  ) -> core::result::Result<(), Never> {
    let Ok(completion) = self.flips.complete(flip.crtc, flip.duration, flip.frame);

    match completion {
      Completion::Ignored => return Ok(()),
      Completion::Accepted => {}
    }

    let head = match self.head_by_controller.get(&flip.crtc) {
      Some(offset) => {
        let Ok(position) = index(*offset);

        self.outputs.get_mut(position)
      }
      None => None,
    };

    match head {
      Some(output) => {
        let Ok(retired) = output.shared.completed();
        let Ok(()) = retired.release(&self.card);
      }
      None => {}
    }

    Ok(())
  }

  #[doc = "Wait for a submitted batch and return its timestamp to the presentation owner."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn finish_pending<Time: Clock, Wait: Polling>(
    &mut self,
  ) -> impl Effect<Option<Presented>, io::Error, (Time, Wait)> + '_ {
    move |services: &mut (Time, Wait)| {
      let Ok(began) = services.0.elapsed();

      iterate((self, services), |(scanout, dependencies)| {
        let step = scanout.finish_flip_step(began, &dependencies.0, &mut dependencies.1);

        Ok(match step {
          Ok(Step::Again(())) => Step::Again((scanout, dependencies)),
          Ok(Step::Halt(presented)) => Step::Halt(Ok(presented)),
          Err(fault) => Step::Halt(Err(fault)),
        })
      })
      .map_err(io::Error::other)?
    }
  }

  fn finish_flip_step(
    &mut self,
    began: Duration,
    clock: &impl Clock,
    polling: &mut impl Polling,
  ) -> io::Result<Step<(), Option<Presented>>> {
    let Ok(progress) = self.flips.progress();

    match progress {
      Progress::Ready => return Ok(Step::Halt(None)),
      Progress::Waiting => {}
    }

    const FLIP_BUDGET: Duration = Duration::from_millis(100);
    let Ok(now) = clock.elapsed();
    let left = FLIP_BUDGET.within_limits_subtract(now.within_limits_subtract(began));

    match left.cmp(&Duration::ZERO) {
      Ordering::Equal | Ordering::Less => return Err(io::Error::from(io::ErrorKind::TimedOut)),
      Ordering::Greater => {}
    }

    let mut watched = [WatchSource::from((self.card.as_fd(), Conditions::READABLE))];
    let wake = wait(&mut watched, Some(left)).run(polling)?;
    let [descriptor] = &watched;

    match wake {
      Wake::Ready => {
        match Readiness::from(descriptor.observed) {
          Readiness::Failed => {
            return Err(io::Error::other("DRM device failed while finishing a flip"));
          }
          Readiness::Idle => return Ok(Step::Again(())),
          Readiness::Readable => {}
        }

        let completed = self.presented()?;

        Ok(match completed {
          Some(timestamp) => Step::Halt(Some(timestamp)),
          None => Step::Again(()),
        })
      }
      Wake::TimedOut => Err(io::Error::from(io::ErrorKind::TimedOut)),
      Wake::Interrupted => Ok(Step::Again(())),
    }
  }
}

fn apply_power<Output, Dependency>(
  changes: impl IntoIterator<Item = (Output, Slot)>,
  power: Power,
  dependencies: &mut Dependency,
  mut set: impl FnMut(&mut Output, Power, Slot, &mut Dependency) -> io::Result<()>,
) -> io::Result<()> {
  let previous = match power {
    Power::On => Power::Off,
    Power::Off => Power::On,
  };
  let mut changed = Vec::new();

  for (mut output, slot) in changes {
    match set(&mut output, power, slot, dependencies) {
      Ok(()) => changed.push((output, slot)),
      Err(fault) => {
        let Ok(()) = restore_power(changed.into_iter().rev(), previous, dependencies, &mut set);

        return Err(fault);
      }
    }
  }

  Ok(())
}

fn restore_power<Output, Dependency>(
  changes: impl Iterator<Item = (Output, Slot)>,
  power: Power,
  dependencies: &mut Dependency,
  set: &mut impl FnMut(&mut Output, Power, Slot, &mut Dependency) -> io::Result<()>,
) -> Result<(), Never> {
  for (mut output, slot) in changes {
    match set(&mut output, power, slot, dependencies) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("could not restore DRM output power: {fault}"),
    }
  }

  Ok(())
}

impl Head {
  fn paint<Dependency>(
    &mut self,
    card: &Card,
    slot: Slot,
    dependency: &mut Dependency,
    paint: &mut impl FnMut(&mut Dependency, Connector, &mut [u8], OutputMode) -> io::Result<()>,
  ) -> io::Result<framebuffer::Handle> {
    let frame = match slot {
      Slot::First => &mut self.first,
      Slot::Second => &mut self.second,
    };
    let Ok(size) = self.output.size();
    let Ok(refresh_millihertz) = self.output.refresh_millihertz();
    let layout = OutputMode {
      size,
      refresh_millihertz,
      pitch: frame.buffer.pitch(),
      slot,
    };
    let mut mapped = card.map_dumb_buffer(&mut frame.buffer)?;
    let connector = self.output.connector;

    match &self.signal.color {
      signal::AppliedColor::Sdr => {
        paint(dependency, connector, mapped.as_mut(), layout)?;
      }
      signal::AppliedColor::Hdr10 { tables, .. } => {
        let mut drawing = (dependency, paint);
        frame.staging.paint(
          tables,
          mapped.as_mut(),
          &mut drawing,
          |(services, draw), pixels| draw(services, connector, pixels, layout),
        )?;
      }
    }

    Ok(frame.framebuffer)
  }

  fn set_power(&mut self, card: &Card, power: Power, slot: Slot) -> io::Result<()> {
    match power {
      Power::On => {
        self.apply_display_power(card, slot)?;
      }
      Power::Off => card.set_crtc(self.controller, None, (0, 0), &[], None)?,
    }

    self.power = power;
    let Ok(()) = self.shared.clear(card);

    Ok(())
  }

  fn apply_display_power(&mut self, card: &Card, slot: Slot) -> io::Result<()> {
    let buffer = match slot {
      Slot::First => self.first.framebuffer,
      Slot::Second => self.second.framebuffer,
    };
    card.set_crtc(
      self.controller,
      Some(buffer),
      (0, 0),
      &[self.output.connector.0],
      Some(self.output.timing),
    )?;
    Ok(())
  }
}

impl AsFd for Scanout {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.card.as_fd()
  }
}

impl Drop for Scanout {
  fn drop(&mut self) {
    let Ok(clock) = LiveClock::started();

    match self.finish_pending().run(&mut (clock, LocalPolling)) {
      Ok(_presented) => {}
      Err(fault) => {
        console_core_logging::debug!("could not finish the pending DRM page flips: {fault}")
      }
    }

    if let Err(fault) = self.pointer.hide(&self.card) {
      console_core_logging::debug!("could not disable pointer plane: {fault}");
    }

    for head in &mut self.outputs {
      let Ok(()) = head.signal.restore(&self.card);
    }

    for previous in self
      .previous
      .iter()
      .reject(|state| state.controller.mode().is_some())
      .chain(
        self
          .previous
          .iter()
          .reject(|state| state.controller.mode().is_none()),
      )
    {
      let controller = previous.controller;
      let restored = match (controller.framebuffer(), controller.mode()) {
        (Some(buffer), Some(mode)) => self.card.set_crtc(
          controller.handle(),
          Some(buffer),
          controller.position(),
          &previous.connectors,
          Some(mode),
        ),
        _ => self
          .card
          .set_crtc(controller.handle(), None, (0, 0), &[], None),
      };

      match restored {
        Ok(()) => {}
        Err(fault) => console_core_logging::debug!(
          "could not restore the previous display configuration: {fault}"
        ),
      }
    }

    for head in &mut self.outputs {
      let Ok(()) = head.shared.clear(&self.card);
      let Ok(()) = head.first.release(&self.card);
      let Ok(()) = head.second.release(&self.card);
    }
  }
}

fn plans(
  card: &Card,
  mut rank: impl FnMut(&str, Size<u32>, u32) -> Option<u32>,
) -> io::Result<Vec<Configuration>> {
  let resources = card.resource_handles()?;
  let mut previous = saved_controllers(card, &resources)?;
  let mut encoders = HashMap::new();
  let discovered = discover_outputs(card, &resources, &mut previous, &mut encoders, &mut rank)?;
  let routes = output_routes(card, &resources, &previous, discovered, &mut encoders)?;
  let Ok(configurations) = configurations(routes, &previous);

  Ok(configurations)
}

fn saved_controllers(
  card: &Card,
  resources: &ResourceHandles,
) -> io::Result<HashMap<crtc::Handle, Previous>> {
  let mut previous = HashMap::new();

  for (position, handle) in resources.crtcs().iter().enumerate() {
    let Ok(order) = fitted::<_, u64>(position);
    let controller = card.get_crtc(*handle)?;
    let _before = previous.insert(
      *handle,
      Previous {
        order,
        controller,
        connectors: Vec::new(),
      },
    );
  }

  Ok(previous)
}

fn discover_outputs(
  card: &Card,
  resources: &ResourceHandles,
  previous: &mut HashMap<crtc::Handle, Previous>,
  encoders: &mut HashMap<encoder::Handle, encoder::Info>,
  rank: &mut impl FnMut(&str, Size<u32>, u32) -> Option<u32>,
) -> io::Result<Vec<DiscoveredOutput>> {
  let mut discovered = Vec::new();

  for handle in resources.connectors() {
    let connector = card.get_connector(*handle, true)?;
    let original = match connector.current_encoder() {
      Some(attached) => {
        let current = read_encoder(card, encoders, attached)?;

        current.crtc()
      }
      None => None,
    };

    match original {
      Some(id) => match previous.get_mut(&id) {
        Some(state) => state.connectors.push(*handle),
        None => {}
      },
      None => {}
    }

    let Ok(timing) = select_mode(&connector, rank);
    discovered.push(DiscoveredOutput {
      connector,
      original,
      timing,
    });
  }

  Ok(discovered)
}

fn read_encoder(
  card: &Card,
  encoders: &mut HashMap<encoder::Handle, encoder::Info>,
  handle: encoder::Handle,
) -> io::Result<encoder::Info> {
  match encoders.entry(handle) {
    Entry::Occupied(info) => Ok(*info.get()),
    Entry::Vacant(slot) => {
      let info = card.get_encoder(handle)?;

      Ok(*slot.insert(info))
    }
  }
}

fn output_routes(
  card: &Card,
  resources: &ResourceHandles,
  previous: &HashMap<crtc::Handle, Previous>,
  discovered: Vec<DiscoveredOutput>,
  encoders: &mut HashMap<encoder::Handle, encoder::Info>,
) -> io::Result<Vec<Route>> {
  let protected: HashSet<_> = discovered
    .iter()
    .flat_map(
      |DiscoveredOutput {
         connector,
         original,
         timing,
       }| {
        original
          .reject(|_| connector.state() == connector::State::Disconnected)
          .reject(|_| timing.is_some())
      },
    )
    .collect();
  let mut routes = Vec::new();

  for DiscoveredOutput {
    connector,
    original,
    timing,
  } in discovered
  {
    let mode = match timing {
      Some(valid) => valid,
      None => continue,
    };
    let mut controllers = Vec::new();
    let mut seen = HashSet::new();

    match original
      .reject(|id| !previous.contains_key(id))
      .reject(|id| protected.contains(id))
    {
      Some(preferred) => {
        let _first = seen.insert(preferred);
        controllers.push(preferred);
      }
      None => {}
    }

    for handle in connector.encoders() {
      let available = read_encoder(card, encoders, *handle)?;

      let candidates = resources.filter_crtcs(available.possible_crtcs());

      for candidate in candidates.into_iter().reject(|id| protected.contains(id)) {
        controllers.extend(seen.insert(candidate).then_some(candidate));
      }
    }

    let output = ConnectedOutput {
      connector: Connector(connector.handle()),
      interface: connector.interface().as_str(),
      number: connector.interface_id(),
      timing: mode,
    };
    routes.push(Route {
      output,
      controllers,
      original,
    });
  }

  Ok(routes)
}

fn configurations(
  mut routes: Vec<Route>,
  previous: &HashMap<crtc::Handle, Previous>,
) -> Result<Vec<Configuration>, Never> {
  routes.sort_by_key(|route| {
    let output = route.output;
    (
      output.interface != connector::Interface::EmbeddedDisplayPort.as_str(),
      output.interface,
      output.number,
    )
  });
  let choices: Vec<_> = routes
    .iter_mut()
    .map(|route| core::mem::take(&mut route.controllers))
    .collect();
  let Ok(assigned) = routing::assign(&choices);
  let mut configured = Vec::new();

  for (route, assigned_controller) in routes.into_iter().zip(assigned) {
    let controller = match assigned_controller {
      Some(assigned_route) => assigned_route,
      None => {
        console_core_logging::warn!(
          "DRM output {}-{} has no available controller",
          route.output.interface,
          route.output.number
        );
        continue;
      }
    };
    let original = route.original.reject(|id| *id == controller);
    let mut restore: Vec<_> = [Some(controller), original]
      .into_iter()
      .flatten()
      .flat_map(|id| previous.get(&id))
      .cloned()
      .collect();
    restore.sort_by_key(|snapshot| snapshot.order);
    configured.push(Configuration {
      output: route.output,
      controller,
      previous: restore,
    });
  }

  Ok(configured)
}

fn select_mode(
  output: &connector::Info,
  rank: &mut impl FnMut(&str, Size<u32>, u32) -> Option<u32>,
) -> Result<Option<control::Mode>, Never> {
  let usable = matches!(
    (
      output.state(),
      output.interface() != connector::Interface::Writeback
    ),
    (connector::State::Connected, true)
  );
  let connected = match usable.then_some(output) {
    Some(connected_output) => connected_output,
    None => return Ok(None),
  };
  let name = connected.to_string();
  let mut best = None;

  for mode in connected
    .modes()
    .iter()
    .reject(|mode| !matches!(mode.size(), (1..=4096, 1..=4096)))
  {
    let Ok(size) = mode_size(*mode);
    let Ok(refresh) = mode_refresh(*mode);
    let distance = rank(&name, size, refresh);
    let preference = match mode.mode_type() & ModeTypeFlags::PREFERRED {
      ModeTypeFlags::PREFERRED => Preference::Preferred,
      _unpreferred => Preference::Fallback,
    };
    let Ok(order) = mode_order(distance, preference);

    match best.as_ref().map(|(earlier, _)| order.cmp(earlier)) {
      Some(Ordering::Equal | Ordering::Greater) => {}
      Some(Ordering::Less) | None => best = Some((order, *mode)),
    }
  }

  Ok(best.map(|(_, mode)| mode))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Preference {
  Preferred,
  Fallback,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ModeOrder {
  Configured(u32, Preference),
  Unranked(Preference),
}

fn mode_order(distance: Option<u32>, preference: Preference) -> Result<ModeOrder, Never> {
  Ok(match distance {
    Some(ranked) => ModeOrder::Configured(ranked, preference),
    None => ModeOrder::Unranked(preference),
  })
}

fn mode_size(mode: control::Mode) -> Result<Size<u32>, Never> {
  let (width, height) = mode.size();
  Ok(Size {
    width: u32::from(width),
    height: u32::from(height),
  })
}

fn mode_refresh(mode: control::Mode) -> Result<u32, Never> {
  let (_, _, horizontal) = mode.hsync();
  let (_, _, vertical) = mode.vsync();
  refresh_millihertz(RefreshTiming {
    clock_khz: mode.clock(),
    horizontal,
    vertical,
    vscan: mode.vscan(),
    flags: mode.flags(),
    reported_hertz: mode.vrefresh(),
  })
}

#[derive(Clone, Copy)]
struct RefreshTiming {
  clock_khz: u32,
  horizontal: u16,
  vertical: u16,
  vscan: u16,
  flags: ModeFlags,
  reported_hertz: u32,
}

fn refresh_millihertz(timing: RefreshTiming) -> Result<u32, Never> {
  let RefreshTiming {
    clock_khz,
    horizontal,
    vertical,
    vscan,
    flags,
    reported_hertz,
  } = timing;

  match (clock_khz, horizontal, vertical) {
    (0, _, _) | (_, 0, _) | (_, _, 0) => return Ok(reported_hertz.within_limits_multiply(1000)),
    (1.., 1.., 1..) => {}
  }

  let fields = match flags & ModeFlags::INTERLACE {
    ModeFlags::INTERLACE => 2,
    _progressive => 1,
  };
  let Ok(scans) = refresh_millihertz_scans(flags);
  let numerator = u64::from(clock_khz)
    .within_limits_multiply(1_000_000)
    .within_limits_multiply(fields);
  let divisor = u64::from(horizontal)
    .within_limits_multiply(u64::from(vertical))
    .within_limits_multiply(scans)
    .within_limits_multiply(u64::from(vscan.max(1)));
  let rounded = numerator
    .within_limits_add(divisor.within_limits_divide(2))
    .within_limits_divide(divisor);

  fitted(rounded)
}

fn refresh_millihertz_scans(flags: ModeFlags) -> Result<u64, Never> {
  Ok(match flags & ModeFlags::DBLSCAN {
    ModeFlags::DBLSCAN => 2,
    _single_scan => 1,
  })
}

fn attached_controller(
  card: &Card,
  output: &connector::Info,
) -> io::Result<Option<crtc::Handle>> {
  match output.current_encoder() {
    Some(encoder) => {
      let info = card.get_encoder(encoder)?;
      Ok(info.crtc())
    }
    None => Ok(None),
  }
}

impl Frame {
  fn open(card: &Card, size: Size<u32>) -> io::Result<Self> {
    Self::open_format(card, size, DynamicRange::Sdr)
  }

  fn open_format(card: &Card, size: Size<u32>, range: DynamicRange) -> io::Result<Self> {
    let (format, depth) = match range {
      DynamicRange::Sdr => (DrmFourcc::Xrgb8888, 24),
      DynamicRange::Hdr10 => (DrmFourcc::Xrgb2101010, 30),
    };
    Self::open_pixels(card, size, format, depth)
  }

  fn open_pixels(
    card: &Card,
    size: Size<u32>,
    format: DrmFourcc,
    depth: u32,
  ) -> io::Result<Self> {
    let buffer = card.create_dumb_buffer((size.width, size.height), format, 32)?;
    let registered = card.add_framebuffer(&buffer, depth, 32);
    let framebuffer = match registered {
      Ok(handle) => handle,
      Err(fault) => {
        let destroyed = card.destroy_dumb_buffer(buffer);

        match destroyed {
          Err(cleanup) => {
            console_core_logging::debug!(
              "could not destroy an unregistered DRM buffer: {cleanup}"
            );
          }
          ::core::result::Result::Ok(_) => {}
        }

        return Err(fault);
      }
    };
    let mut frame = Self {
      staging: hdr::Staging::default(),
      buffer,
      framebuffer,
    };
    let cleared = card
      .map_dumb_buffer(&mut frame.buffer)
      .map(|mut mapping| mapping.fill(0));

    match cleared {
      Ok(()) => {}
      Err(fault) => {
        let Ok(()) = frame.release(card);
        return Err(fault);
      }
    }

    Ok(frame)
  }

  fn release(&self, card: &Card) -> Result<(), Never> {
    match card.destroy_framebuffer(self.framebuffer) {
      Err(fault) => {
        console_core_logging::debug!("could not remove DRM framebuffer: {fault}");
      }
      ::core::result::Result::Ok(_) => {}
    }

    match card.destroy_dumb_buffer(self.buffer) {
      Err(fault) => {
        console_core_logging::debug!("could not destroy DRM buffer: {fault}");
      }
      ::core::result::Result::Ok(_) => {}
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[cfg(feature = "vulkan")]
  #[test]
  #[ignore = "requires an accessible primary DRM node and matching Vulkan device"]
  fn vulkan_writes_a_private_dumb_buffer_without_modesetting() -> io::Result<()> {
    use crate::vulkan::{DeviceSelection, LinearLayout, Vulkan};
    use console_core_geometry::Bounds;

    struct TestCard(OwnedFd);
    impl AsFd for TestCard {
      fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
      }
    }
    impl drm::Device for TestCard {}
    impl Device for TestCard {}

    let node = (0..16)
      .find_map(|index| {
        rustix::fs::open(
          format!("/dev/dri/card{index}"),
          OFlags::RDWR | OFlags::CLOEXEC,
          rustix::fs::Mode::empty(),
        )
        .ok()
      })
      .ok_or_else(|| io::Error::other("no accessible DRM card"))?;
    let card = TestCard(node);
    let selection = DeviceSelection::display(&card)?;
    let mut device = Vulkan::open(selection)?;
    let mut buffer = card.create_dumb_buffer((41, 68), DrmFourcc::Xrgb8888, 32)?;
    let fd = card.buffer_to_prime_fd(buffer.handle(), (OFlags::CLOEXEC | OFlags::RDWR).bits())?;
    let layout = LinearLayout {
      size: Size {
        width: 41,
        height: 68,
      },
      stride: buffer.pitch(),
      offset: 0,
    };
    card.map_dumb_buffer(&mut buffer)?.as_mut().fill(0x5a);
    let Ok(region) = Bounds::new(1, 1, 3, 2);
    let Ok(mut scene) = device.scene(region);
    scene.fill(region, [3, 2, 1])?;
    device.submit_display(&scene, fd.as_fd(), layout)?;
    device.finish_display()?;
    {
      let mapped = card.map_dumb_buffer(&mut buffer)?;
      let Ok(pitch) = index(layout.stride);
      let row = mapped
        .as_ref()
        .chunks_exact(pitch)
        .nth(1)
        .ok_or_else(|| io::Error::other("missing row"))?;
      assert_eq!(
        row.get(..16),
        Some(
          [
            0x5a, 0x5a, 0x5a, 0x5a, 1, 2, 3, 255, 1, 2, 3, 255, 0x5a, 0x5a, 0x5a, 0x5a
          ]
          .as_slice()
        )
      );
    }
    card.destroy_dumb_buffer(buffer)
  }

  #[test]
  fn an_output_power_failure_restores_earlier_outputs_in_reverse_order() -> io::Result<()> {
    let changes = [
      ("left", Slot::Second),
      ("center", Slot::First),
      ("right", Slot::Second),
    ];
    let mut attempted = Vec::new();
    let failed = apply_power(
      changes,
      Power::Off,
      &mut attempted,
      |output, power, slot, calls| {
        calls.push((*output, power, slot));

        match (*output, power) {
          ("right", Power::Off) => Err(io::Error::from(io::ErrorKind::NotConnected)),
          _ => Ok(()),
        }
      },
    );
    let fault = failed.expect_err("the batch should report the output failure");

    assert_eq!(fault.kind(), io::ErrorKind::NotConnected);
    assert_eq!(
      attempted,
      [
        ("left", Power::Off, Slot::Second),
        ("center", Power::Off, Slot::First),
        ("right", Power::Off, Slot::Second),
        ("center", Power::On, Slot::First),
        ("left", Power::On, Slot::Second),
      ]
    );

    Ok(())
  }

  #[test]
  fn drm_clock_and_totals_keep_fractional_refresh_and_account_for_scan_flags() {
    let timing = RefreshTiming {
      clock_khz: 148_352,
      horizontal: 2200,
      vertical: 1125,
      vscan: 0,
      flags: ModeFlags::empty(),
      reported_hertz: 60,
    };

    assert_eq!(refresh_millihertz(timing), Ok(59_940));
    assert_eq!(
      refresh_millihertz(RefreshTiming {
        clock_khz: 74_250,
        flags: ModeFlags::INTERLACE,
        ..timing
      }),
      Ok(60_000)
    );
    assert_eq!(
      refresh_millihertz(RefreshTiming {
        clock_khz: 148_500,
        flags: ModeFlags::DBLSCAN,
        ..timing
      }),
      Ok(30_000)
    );
    assert_eq!(
      refresh_millihertz(RefreshTiming {
        clock_khz: 0,
        reported_hertz: 144,
        ..timing
      }),
      Ok(144_000)
    );
  }

  #[test]
  fn configured_timings_take_priority_and_unranked_modes_use_the_preferred_fallback() {
    let Ok(closest) = mode_order(Some(0), Preference::Fallback);
    let Ok(further) = mode_order(Some(60), Preference::Preferred);
    let Ok(preferred) = mode_order(None, Preference::Preferred);
    let Ok(fallback) = mode_order(None, Preference::Fallback);

    assert!(closest < further);
    assert!(further < preferred);
    assert!(preferred < fallback);
  }
}
