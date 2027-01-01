//! Direct framebuffer and evdev dispatch for the Linux host.

use crate::control::Command;
use crate::desktop::{Desktop, OutputMode, Paint};
use crate::input::{Capabilities, EventNode, PhysicalSeat, TouchSupport};
use crate::presentation::{FrameLayout, InputDelivery, paint_scanout};
use console_core_arithmetic::WithinLimitsDivide;
use console_core_computer_concepts::Equality;
use console_core_effect::Clock;
use console_core_never::Never;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_operating_system::descriptor_wait::{self, Polling, Readiness};
use console_operating_system::display::{Framebuffer, Terminal, TerminalActivity};
use console_operating_system::input::{Device, Service, hotplug};
use console_operating_system::wayland::server::DisplayHandle;
use console_operating_system::wayland::server::backend::ObjectId;
use console_operating_system::wayland::server::protocol::wl_seat;
use console_operating_system::{Effect, run_shared};
use console_operating_system_descriptors::{Conditions, WatchSource};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

pub struct Native {
  display: Framebuffer,
  terminal: Terminal,
  stop: OwnedFd,
  input: Inputs,
  period: Duration,
  next_frame: Duration,
  blank_frame: Option<ObjectId>,
  rotated: Vec<u8>,
}

enum PollEvent {
  Ready,
  Idle,
}

impl From<bool> for PollEvent {
  fn from(ready: bool) -> Self {
    match ready {
      true => Self::Ready,
      false => Self::Idle,
    }
  }
}

impl Native {
  pub fn open(path: &Path, devices: &mut impl Service) -> io::Result<Self> {
    let stop = console_signals::stop_pipe()?;
    let terminal = Terminal::claim()?;
    let Ok(watch) = Inputs::watch();
    let mut input = watch.run(devices)?;
    input.open_direct(devices)?;
    let (display, rate) = Self::open_display(path)?;
    let period =
      Duration::from_nanos(1_000_000_000_000_u64.within_limits_divide(u64::from(rate)));
    Ok(Self {
      display,
      terminal,
      stop,
      input,
      period,
      next_frame: Duration::ZERO,
      blank_frame: None,
      rotated: Vec::new(),
    })
  }

  fn open_display(path: &Path) -> io::Result<(Framebuffer, u32)> {
    let display = Framebuffer::open(path)?;
    let Ok(mode) = display.mode();
    let rate = match mode.refresh_millihertz {
      0 => 60_000,
      refresh => refresh.clamp(1_000, 1_000_000),
    };
    Ok((display, rate))
  }

  #[must_use]
  pub fn capabilities(
    &self,
  ) -> core::result::Result<wl_seat::Capability, console_core_never::Never> {
    let Ok(capabilities) = self.input.capabilities();

    Ok(capabilities)
  }

  #[must_use]
  pub fn mode(&self) -> core::result::Result<OutputMode, console_core_never::Never> {
    let Ok(mode) = self.display.mode();

    Ok(OutputMode {
      size: mode.size,
      refresh_millihertz: mode.refresh_millihertz,
      name: "Linux framebuffer",
    })
  }

  pub fn draw(
    &mut self,
    desktop: &mut Desktop,
    paint: Paint,
    clock: &impl Clock,
  ) -> io::Result<Command> {
    let activity = self.terminal.activity()?;

    match activity {
      TerminalActivity::Active => {}
      TerminalActivity::Inactive => return Ok(Command::Stop),
    }

    let Ok(now) = clock.elapsed();

    match (now.cmp(&self.next_frame), self.blank_frame.as_ref()) {
      (Ordering::Equal | Ordering::Greater, Some(_written)) => {
        let Ok(()) = desktop.lock_presented(self.blank_frame.take());
      }
      (Ordering::Less, _) | (Ordering::Equal | Ordering::Greater, None) => {}
    }

    match (paint, now.cmp(&self.next_frame)) {
      (Paint::Pending, Ordering::Equal | Ordering::Greater) => {
        let Ok(display) = desktop.primary_display();
        self
          .display
          .try_present_with(&mut self.rotated, |rotated, pixels, mode| {
            paint_scanout(
              desktop,
              display,
              pixels,
              FrameLayout {
                pitch: mode.pitch,
                extent: mode.size,
              },
              rotated,
            )
          })?;
        let Ok(written) = clock.elapsed();
        self.next_frame = written.within_limits_add(self.period);
        let Ok(lock_frame) = desktop.lock_frame();
        self.blank_frame = lock_frame;
        let Ok(callbacks) = desktop.presented();
        let Ok(time) = crate::time(now);

        for callback in callbacks {
          callback.done(time);
        }
      }
      (Paint::Pending, Ordering::Less) | (Paint::Current, _) => {}
    }

    Ok(Command::Continue)
  }

  pub fn wait(
    &mut self,
    sources: &[BorrowedFd<'_>],
    (desktop, wayland): (&mut Desktop, &mut DisplayHandle),
    clock: &impl Clock,
    polling: &mut impl Polling,
    devices: &mut impl Service,
  ) -> io::Result<Command> {
    let Ok(paint) = desktop.paint();
    let timeout = match (paint, &self.blank_frame) {
      (Paint::Current, None) => None,
      (Paint::Pending, _) | (Paint::Current, Some(_)) => {
        let Ok(now) = clock.elapsed();
        Some(self.next_frame.within_limits_subtract(now))
      }
    };
    let (terminal, stdin, stop, hotplug, input) = self.ready(sources, timeout, polling)?;

    match PollEvent::from(stop & Conditions::READABLE == Conditions::READABLE) {
      PollEvent::Ready => return Ok(Command::Stop),
      PollEvent::Idle => {}
    }

    match PollEvent::from(
      terminal & (Conditions::PRIORITY | Conditions::FAILED) != Conditions::EMPTY,
    ) {
      PollEvent::Ready => {
        let activity = self.terminal.activity()?;

        match activity {
          TerminalActivity::Active => {}
          TerminalActivity::Inactive => return Ok(Command::Stop),
        }
      }
      PollEvent::Idle => {}
    }

    match PollEvent::from(
      stdin & (Conditions::CLOSED | Conditions::FAILED | Conditions::INVALID)
        != Conditions::EMPTY,
    ) {
      PollEvent::Ready => return Ok(Command::Stop),
      PollEvent::Idle => {}
    }

    self.wait_stdin(stdin)?;

    let Ok(now) = clock.elapsed();
    let Ok(delivered) = self.input.dispatch(input, now, desktop);

    match delivered {
      InputDelivery::Delivered => wayland.flush_clients()?,
      InputDelivery::None => {}
    }

    let change = self.input.changed(hotplug)?;

    match change {
      hotplug::Observation::Modified => self.input.open_direct(devices)?,
      hotplug::Observation::Current => {}
    }

    let Ok(()) = self.input.publish(desktop);

    Ok(Command::Continue)
  }

  fn wait_stdin(&mut self, stdin: Conditions) -> io::Result<()> {
    match PollEvent::from(stdin & Conditions::READABLE == Conditions::READABLE) {
      PollEvent::Ready => {
        self.terminal.discard_input()?;
      }
      PollEvent::Idle => {}
    }

    Ok(())
  }

  fn ready(
    &self,
    sources: &[BorrowedFd<'_>],
    timeout: Option<Duration>,
    polling: &mut impl Polling,
  ) -> io::Result<(
    Conditions,
    Conditions,
    Conditions,
    Conditions,
    Vec<Conditions>,
  )> {
    let Ok(terminal_input) = self.terminal.input();
    let mut watched = vec![
      WatchSource::from((self.terminal.as_fd(), Conditions::PRIORITY)),
      WatchSource::from((terminal_input, Conditions::READABLE)),
      WatchSource::from((self.stop.as_fd(), Conditions::READABLE)),
      WatchSource::from((self.input.watch.as_fd(), Conditions::READABLE)),
    ];
    let Ok(watch_nodes) = self.input.watch_nodes();
    watched.extend(watch_nodes);
    watched.extend(
      sources
        .iter()
        .map(|fd| WatchSource::from((*fd, Conditions::READABLE))),
    );

    let _wake = descriptor_wait::wait(&mut watched, timeout).run(polling)?;

    let (fixed, devices) = watched
      .split_first_chunk::<4>()
      .ok_or_else(|| io::Error::other("native poll sources are missing"))?;
    let [terminal, stdin, stop, change] = fixed;
    let Ok(input) = self.input.events(devices);

    Ok((
      terminal.observed,
      stdin.observed,
      stop.observed,
      change.observed,
      input,
    ))
  }
}

pub struct Inputs {
  watch: hotplug::Changes,
  nodes: Vec<EventNode>,
  seat: PhysicalSeat,
  next_device: u64,
}

impl Inputs {
  #[must_use = "this effect does nothing until it is run"]
  pub fn watch<Dependency: Service>()
  -> core::result::Result<impl Effect<Self, io::Error, Dependency>, console_core_never::Never> {
    Ok(|devices: &mut Dependency| {
      let watch = hotplug::Changes::open().run(devices)?;

      Ok(Self {
        watch,
        nodes: Vec::new(),
        seat: PhysicalSeat::default(),
        next_device: 0,
      })
    })
  }

  fn device_id(&mut self) -> io::Result<u64> {
    let id = self
      .next_device
      .checked_add(1)
      .ok_or_else(|| io::Error::other("input device identifiers exhausted"))?;
    self.next_device = id;
    Ok(id)
  }

  fn open_paths(&self) -> Result<HashSet<PathBuf>, Never> {
    Ok(
      self
        .nodes
        .iter()
        .map(|node| {
          let Ok(path) = node.path();

          path.to_path_buf()
        })
        .collect(),
    )
  }

  fn open_direct(&mut self, input: &mut impl Service) -> io::Result<()> {
    let Ok(devices) = Device::every().run(input);
    let Ok(mut existing) = self.open_paths();

    for device in devices {
      match Equality::from(existing.contains(&device.path)) {
        Equality::Equal => continue,
        Equality::Unequal => {}
      }

      let id = self.device_id()?;
      let opened = EventNode::from_device(device, id)?;

      match opened {
        Some(node) => {
          let Ok(path) = node.path();
          let _recorded = existing.insert(path.to_path_buf());
          self.nodes.push(node);
        }
        None => {}
      }
    }

    Ok(())
  }

  #[cfg(feature = "kms")]
  pub fn open_session(
    &mut self,
    session: &console_operating_system::kms::Session,
  ) -> io::Result<()> {
    let paths = session.input_paths()?;
    let Ok(mut existing) = self.open_paths();

    for path in paths {
      match Equality::from(existing.contains(&path)) {
        Equality::Equal => continue,
        Equality::Unequal => {}
      }

      let id = self.device_id()?;
      let Ok(opened) = Self::open_path(session, &path, id);

      match opened {
        Ok(Some(node)) => {
          let _recorded = existing.insert(path);
          self.nodes.push(node);
        }
        Ok(None) => {}
        Err(fault) => console_core_logging::debug!(
          "could not open {} through the seat: {fault}",
          path.display()
        ),
      }
    }

    Ok(())
  }

  #[cfg(feature = "kms")]
  fn open_path(
    session: &console_operating_system::kms::Session,
    path: &PathBuf,
    id: u64,
  ) -> Result<Result<Option<EventNode>, std::io::Error>, Never> {
    Ok(match session.open_input(path) {
      Ok((device, grant)) => EventNode::from_session(device, grant, id),
      Err(fault) => Err(fault),
    })
  }

  #[cfg(feature = "kms")]
  pub fn suspend(
    &mut self,
    elapsed: Duration,
    desktop: &mut Desktop,
  ) -> Result<(), console_core_never::Never> {
    for mut node in self.nodes.drain(..) {
      let Ok(()) = node.release(elapsed, &mut self.seat, desktop);
    }

    self.publish(desktop)
  }

  #[must_use]
  pub fn capabilities(
    &self,
  ) -> core::result::Result<wl_seat::Capability, console_core_never::Never> {
    Ok(
      self
        .nodes
        .iter()
        .fold(wl_seat::Capability::empty(), |available, node| {
          let Ok(capabilities) = node.capabilities();
          let Ok(support) = node.touch_support();
          let touch = match support {
            TouchSupport::Available => wl_seat::Capability::Touch,
            TouchSupport::Unavailable => wl_seat::Capability::empty(),
          };

          available
            | touch
            | match capabilities {
              Some(Capabilities::Keyboard | Capabilities::Hotkeys) => {
                wl_seat::Capability::Keyboard
              }
              Some(Capabilities::Pointer | Capabilities::Touchpad) => {
                wl_seat::Capability::Pointer
              }
              Some(Capabilities::KeyboardAndPointer) => {
                wl_seat::Capability::Keyboard | wl_seat::Capability::Pointer
              }
              None => wl_seat::Capability::empty(),
            }
        }),
    )
  }

  pub fn publish(&self, desktop: &mut Desktop) -> Result<(), console_core_never::Never> {
    match desktop.seat.as_mut() {
      Some(seat) => {
        let Ok(capabilities) = self.capabilities();
        let Ok(seat_capabilities) = seat.capabilities(capabilities);

        seat_capabilities
      }
      None => {}
    }

    Ok(())
  }

  #[cfg(feature = "kms")]
  #[must_use]
  pub fn watch_changes(
    &self,
  ) -> core::result::Result<WatchSource<'_>, console_core_never::Never> {
    Ok(WatchSource::from((
      self.watch.as_fd(),
      Conditions::READABLE,
    )))
  }

  #[must_use = "iterators are lazy and must be consumed"]
  pub fn watch_nodes(
    &self,
  ) -> core::result::Result<impl Iterator<Item = WatchSource<'_>>, console_core_never::Never> {
    Ok(
      self
        .nodes
        .iter()
        .map(|dev| WatchSource::from((dev.as_fd(), Conditions::READABLE))),
    )
  }

  #[must_use]
  pub fn events(
    &self,
    descriptors: &[WatchSource<'_>],
  ) -> core::result::Result<Vec<Conditions>, console_core_never::Never> {
    Ok(
      descriptors
        .iter()
        .take(self.nodes.len())
        .map(|source| source.observed)
        .collect(),
    )
  }

  pub fn changed(&self, flags: Conditions) -> io::Result<hotplug::Observation> {
    match Readiness::from(flags) {
      Readiness::Failed => Err(io::Error::other(
        "the input hotplug event descriptor closed",
      )),
      Readiness::Readable => run_shared(hotplug::Changes::observe(), &self.watch),
      Readiness::Idle => Ok(hotplug::Observation::Current),
    }
  }

  pub fn dispatch(
    &mut self,
    flags: Vec<Conditions>,
    elapsed: Duration,
    desktop: &mut Desktop,
  ) -> Result<InputDelivery, console_core_never::Never> {
    let mut delivered = InputDelivery::None;
    let mut retired = HashSet::new();

    for (node, ready) in self.nodes.iter_mut().zip(flags).rev() {
      match Readiness::from(ready) {
        Readiness::Idle => continue,
        Readiness::Failed => {}
        Readiness::Readable => {
          delivered = InputDelivery::Delivered;

          match node.read(elapsed, &mut self.seat, desktop) {
            Ok(()) => continue,
            Err(fault) => {
              console_core_logging::warn!("compositor: evdev read failed: {fault}");
            }
          }
        }
      }

      delivered = InputDelivery::Delivered;
      let Ok(()) = node.release(elapsed, &mut self.seat, desktop);
      let Ok(path) = node.path();
      let _recorded = retired.insert(path.to_path_buf());
    }

    let Ok(()) = self.dispatch_retired(&retired);
    Ok(delivered)
  }

  fn dispatch_retired(
    &mut self,
    retired: &HashSet<PathBuf>,
  ) -> Result<(), console_core_never::Never> {
    match Equality::from(retired.is_empty()) {
      Equality::Equal => {}
      Equality::Unequal => {
        self.nodes.retain(|node| {
          let Ok(path) = node.path();

          !retired.contains(path)
        });
      }
    }

    Ok(())
  }
}

impl Drop for Native {
  fn drop(&mut self) {
    match self.terminal.activity() {
      Ok(TerminalActivity::Active) => match self.display.restore() {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("compositor could not restore the framebuffer: {fault}");
        }
      },
      Ok(TerminalActivity::Inactive) => {}
      Err(fault) => {
        console_core_logging::debug!("could not read virtual terminal activity: {fault}");
      }
    }
  }
}
