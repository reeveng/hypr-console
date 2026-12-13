//! Connect the Wayland event loop to the Linux session and scanout adapter.

use crate::control::Command;
use crate::desktop::frame_feedback;
use crate::desktop::output::{AvailableMode, ConnectorLabel, OutputSettings, OutputSpec};
use crate::desktop::{Desktop, OUTPUT, OutputMode, Paint};
use crate::native::Inputs;
use crate::presentation::{FrameLayout, retained::RetainedScanout};
#[cfg(feature = "vulkan")]
use crate::presentation::accelerated::Accelerated;
use console_compositor_core::output::{ModePreference, OutputId, Power};
use console_core_computer_concepts::Equality;
use console_core_effect::{Clock, LiveClock};
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_core_time::Duration;
use console_operating_system_linux::descriptor_wait::{self, LocalPolling, Polling, Readiness};
use console_operating_system_linux::input::{Service, hotplug};
use console_operating_system_linux::kms::{
  ConnectedOutput, Connector, DisplayChange, Hotplug, PresentationClock, Presented, Scanout,
  Session, SessionEvent, Submission,
};
use console_operating_system_linux::{Effect, run_shared};
use console_wayland::server::DisplayHandle;
use console_wayland::server::backend::ObjectId;
use console_wayland::server::protocol::{wl_callback, wl_seat};
use rustix::event::{PollFd, PollFlags};
use std::cmp::Ordering;
use std::collections::{BTreeMap, btree_map::Entry};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

mod frame;

enum Display {
  Active {
    scanout: Box<Scanout>,
    next: DisplayWake,
  },
  Paused,
  Unavailable {
    retry: Duration,
  },
}

enum DisplayWake {
  Poll,
  Repaint,
}

type ModePreferences = BTreeMap<String, ModePreference>;

enum ModeRequest {
  Observed(ModePreferences),
  Pending(ModePreferences),
}

enum InstalledModes {
  Previous,
  Requested,
}

impl ModeRequest {
  fn preferences(&self) -> Result<&ModePreferences, Never> {
    Ok(match self {
      Self::Observed(preferences) | Self::Pending(preferences) => preferences,
    })
  }

  fn settled(
    &mut self,
    installed: InstalledModes,
    active: &mut ModePreferences,
  ) -> Result<(), Never> {
    match self {
      Self::Pending(requested) => {
        match installed {
          InstalledModes::Requested => active.clone_from(requested),
          InstalledModes::Previous => {}
        }

        *self = Self::Observed(std::mem::take(requested));
      }
      Self::Observed(_) => {}
    }

    Ok(())
  }
}

pub struct NativeKms {
  display: Display,
  input: Inputs,
  session: Session,
  stop: OwnedFd,
  card: PathBuf,
  watch: Option<Hotplug>,
  outputs: Vec<ConnectedOutput>,
  ids: BTreeMap<ConnectorLabel, OutputId>,
  delivery: frame::Delivery<wl_callback::WlCallback, ObjectId>,
  retained: BTreeMap<OutputId, RetainedScanout>,
  #[cfg(feature = "vulkan")]
  accelerated: Option<Accelerated>,
  mode_request: ModeRequest,
  active_modes: ModePreferences,
  requested_power: Power,
}

impl NativeKms {
  #[cfg(feature = "vulkan")]
  pub(crate) fn graphics_buffer_importer(&self) -> Result<Option<Box<dyn crate::graphics_buffers::Importer>>, Never> {
    match &self.accelerated {
      Some(renderer) => renderer.importer(),
      None => Ok(None),
    }
  }

  pub fn open(
    card: PathBuf,
    settings: &OutputSettings,
    devices: &mut impl Service,
  ) -> io::Result<Self> {
    let stop = console_signals::stop_pipe()?;
    let session = Session::open()?;
    session.activate()?;
    let Ok(watch) = Inputs::watch();
    let mut input = watch.run(devices)?;
    input.open_session(&session)?;
    let watch_2 = match Hotplug::watch(&card) {
      Ok(monitor) => Some(monitor),
      Err(fault) => {
        console_core_logging::warn!("could not subscribe to DRM connector events: {fault}");
        None
      }
    };
    let Ok(observed_modes) = collect_modes(settings);
    let (display, active_modes) = match open_scanout(&session, &card, &observed_modes, Power::On)
    {
      Ok(scanout) => (scanout, observed_modes.clone()),
      Err(fault) => match Equality::from(observed_modes.is_empty()) {
        Equality::Unequal => {
          console_core_logging::warn!(
            "could not apply the configured DRM modes: {fault}; using preferred modes"
          );
          let preferred = Scanout::open(&session, &card)?;

          (preferred, ModePreferences::new())
        }
        Equality::Equal => return Err(fault),
      },
    };
    let Ok(outputs) = collect_outputs(&display);
    let Ok(()) = warn_unavailable_modes(&active_modes, &outputs);
    #[cfg(feature = "vulkan")]
    let accelerated = match console_operating_system_linux::vulkan::DeviceSelection::display(&display).and_then(Accelerated::open) {
      Ok(renderer) => {
        console_core_logging::info!("compositor: using Vulkan for native composition");
        Some(renderer)
      }
      Err(fault) => {
        console_core_logging::warn!("compositor: using software composition: {fault}");
        None
      }
    };

    let mut native = Self {
      display: Display::Active {
        scanout: Box::new(display),
        next: DisplayWake::Poll,
      },
      input,
      session,
      stop,
      card,
      watch: watch_2,
      outputs,
      ids: BTreeMap::new(),
      delivery: frame::Delivery::default(),
      retained: BTreeMap::new(),
      #[cfg(feature = "vulkan")]
      accelerated,
      mode_request: ModeRequest::Observed(observed_modes),
      active_modes,
      requested_power: Power::On,
    };
    native.remember_outputs()?;

    Ok(native)
  }

  pub fn mode(&self) -> io::Result<OutputMode> {
    Ok(match self.outputs.first() {
      Some(primary) => {
        let Ok(mode) = output_mode(*primary);
        mode
      }
      None => OUTPUT,
    })
  }

  pub fn configure_outputs(&self, desktop: &mut Desktop) -> io::Result<()> {
    let Ok(specs) = self.output_specs();
    desktop.set_outputs(&specs)?;
    let Ok(()) = self.publish_output_modes(desktop);
    Ok(())
  }

  fn publish_output_modes(&self, desktop: &mut Desktop) -> Result<(), Never> {
    let mut available = BTreeMap::new();

    let scanout = match &self.display {
      Display::Active { scanout, .. } => scanout,
      Display::Paused | Display::Unavailable { .. } => {
        return desktop.publish_output_modes(available);
      }
    };

    'output: for output in &self.outputs {
      let Ok(label) = connector_label(*output);
      let identifier = match self.ids.get(&label) {
        Some(identifier) => *identifier,
        None => continue 'output,
      };

      match scanout.available_modes(output.connector) {
        Ok(modes) => {
          let timings = modes
            .into_iter()
            .map(|(size, refresh_millihertz)| AvailableMode {
              width: size.width,
              height: size.height,
              refresh_millihertz,
            })
            .collect();
          let _earlier = available.insert(identifier, timings);
        }
        Err(fault) => console_core_logging::debug!(
          "could not read display modes for {}-{}: {fault}",
          label.interface,
          label.number
        ),
      }
    }

    desktop.publish_output_modes(available)
  }

  pub fn presentation_clock(&self) -> Result<PresentationClock, Never> {
    match &self.display {
      Display::Active { scanout, .. } => scanout.presentation_clock(),
      Display::Paused | Display::Unavailable { .. } => Ok(PresentationClock::Unverified),
    }
  }

  pub fn set_power(&mut self, desktop: &mut Desktop, requested: Power) -> io::Result<()> {
    let (finished, changed) = match &mut self.display {
      Display::Active { scanout, .. } => {
        let Ok(clock) = LiveClock::started();
        let finished = scanout.finish_pending().run(&mut (clock, LocalPolling))?;
        let Ok(power) = drm_power(requested);
        let mut scene = ScanoutScene {
          desktop,
          outputs: &self.outputs,
          ids: &self.ids,
          retained: &mut self.retained,
          #[cfg(feature = "vulkan")]
          accelerated: self.accelerated.as_mut(),
        };
        let changed = scanout.set_power_with(power, &mut scene, ScanoutScene::paint);

        (finished, changed)
      }
      Display::Paused | Display::Unavailable { .. } => {
        self.requested_power = requested;
        return Ok(());
      }
    };

    match finished {
      Some(presented) => {
        let Ok(()) = self.complete_presentation(desktop, presented);
      }
      ::core::option::Option::None => {}
    }

    let Ok(()) = desktop.request_repaint();
    changed?;
    self.requested_power = requested;

    Ok(())
  }

  pub fn refresh_modes(
    &mut self,
    now: Duration,
    desktop: &mut Desktop,
    wayland: &DisplayHandle,
  ) -> io::Result<()> {
    let Ok(settings) = desktop.output_settings();
    let Ok(requests) = mode_preferences(settings);
    let Ok(observed) = self.mode_request.preferences();

    match Equality::from(requests.eq(observed.iter().map(|(name, mode)| (name.as_str(), *mode))))
    {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let Ok(requested) = collect_modes(settings);

    match Equality::from(requested == self.active_modes) {
      Equality::Equal => {
        self.mode_request = ModeRequest::Observed(requested);
        return Ok(());
      }
      Equality::Unequal => {}
    }

    let scanout = match &self.display {
      Display::Active { scanout, .. } => scanout,
      Display::Paused | Display::Unavailable { .. } => {
        self.mode_request = ModeRequest::Pending(requested);
        return Ok(());
      }
    };
    let candidate = scanout.probe_outputs_with_modes(|name, size, refresh| {
      let Ok(rank) = mode_rank(&requested, name, size, refresh);
      rank
    });
    let changed = match candidate {
      Ok(outputs) => Equality::from(outputs == self.outputs),
      Err(fault) => {
        console_core_logging::debug!("could not probe requested DRM modes: {fault}");
        Equality::Unequal
      }
    };
    self.mode_request = ModeRequest::Pending(requested);

    match changed {
      Equality::Equal => {
        let Ok(()) = self
          .mode_request
          .settled(InstalledModes::Requested, &mut self.active_modes);
        let Ok(()) = warn_unavailable_modes(&self.active_modes, &self.outputs);
        Ok(())
      }
      Equality::Unequal => self.reopen(now, desktop, wayland),
    }
  }

  fn remember_outputs(&mut self) -> io::Result<()> {
    let Ok(mut assigned) = fixed_index(self.ids.len());

    for output in &self.outputs {
      let Ok(label) = connector_label(*output);

      match self.ids.entry(label) {
        Entry::Occupied(_) => {}
        Entry::Vacant(slot) => {
          let next = assigned.saturating_add(1);
          let id = u32::try_from(next).map_err(io::Error::other)?;
          let _assigned = slot.insert(OutputId(id));
          assigned = next;
        }
      }
    }

    Ok(())
  }

  fn output_specs(&self) -> Result<Vec<OutputSpec>, Never> {
    Ok(
      self
        .outputs
        .iter()
        .filter_map(|output| {
          let Ok(mode) = output_mode(*output);
          let Ok(label) = connector_label(*output);

          self.ids.get(&label).map(|id| OutputSpec {
            id: *id,
            mode,
            connector: Some(label),
          })
        })
        .collect(),
    )
  }

  #[must_use]
  pub fn capabilities(
    &self,
  ) -> core::result::Result<wl_seat::Capability, console_core_never::Never> {
    let Ok(capabilities) = self.input.capabilities();

    Ok(capabilities)
  }

  pub fn draw(
    &mut self,
    desktop: &mut Desktop,
    paint: Paint,
    wayland: &DisplayHandle,
    clock: &impl Clock,
  ) -> io::Result<Command> {
    let display = match &mut self.display {
      Display::Active { scanout, .. } => scanout,
      Display::Paused | Display::Unavailable { .. } => return Ok(Command::Continue),
    };
    let Ok(power) = display.power();

    match power {
      console_operating_system_linux::kms::Power::Off => {
        let Ok(frame) = desktop.lock_frame();
        let Ok(()) = desktop.lock_presented(frame);
        let Ok(()) = desktop.discard_presentation_feedback();
        return Ok(Command::Continue);
      }
      console_operating_system_linux::kms::Power::On => {}
    }

    match paint {
      Paint::Current => return Ok(Command::Continue),
      Paint::Pending => {}
    }

    let mut scene = ScanoutScene {
      desktop,
      outputs: &self.outputs,
      ids: &self.ids,
      retained: &mut self.retained,
      #[cfg(feature = "vulkan")]
      accelerated: self.accelerated.as_mut(),
    };
    let submitted = display.submit_with(&mut scene, ScanoutScene::paint);
    let queued = match submitted {
      Ok(outcome) => outcome,
      Err(fault) => match self.display_change() {
        Ok(DisplayChange::Changed) => {
          console_core_logging::debug!("DRM topology changed during scanout submission: {fault}");
          let Ok(now) = clock.elapsed();
          self.reopen(now, desktop, wayland)?;
          return Ok(Command::Continue);
        }
        Ok(DisplayChange::Current) => return Err(fault),
      },
    };

    match queued {
      Submission::Queued => {
        let Ok(lock) = desktop.lock_frame();
        let Ok(callbacks) = desktop.presented();
        let Ok(feedback) = desktop.submit_presentation_feedback();
        let Ok(_no_completion) = self.delivery.request(frame::Request::Submit(frame::Frame {
          callbacks,
          lock,
          feedback,
        }));
      }
      Submission::WaitingForFlip => {}
    }

    Ok(Command::Continue)
  }

  pub fn wait(
    &mut self,
    sources: &[BorrowedFd<'_>],
    desktop: &mut Desktop,
    wayland: &DisplayHandle,
    clock: &impl Clock,
    polling: &mut impl Polling,
  ) -> io::Result<Command> {
    let next = match &mut self.display {
      Display::Active { next, .. } => std::mem::replace(next, DisplayWake::Poll),
      Display::Paused | Display::Unavailable { .. } => DisplayWake::Poll,
    };

    match next {
      DisplayWake::Repaint => return Ok(Command::Continue),
      DisplayWake::Poll => {}
    }

    let Ok(before_poll) = clock.elapsed();
    let ready = self.poll(sources, before_poll, polling)?;

    match ready.stop {
      Readiness::Readable | Readiness::Failed => return Ok(Command::Stop),
      Readiness::Quiet => {}
    }

    let Ok(now) = clock.elapsed();

    match ready.session {
      Readiness::Failed => {
        return Err(io::Error::other(
          "the connection to the display seat closed",
        ));
      }
      Readiness::Readable => {
        let events = self.session.dispatch()?;

        match events.as_slice() {
          [] => {}
          [_, ..] => {
            for event in events {
              self.session_changed(event, now, desktop, wayland)?;
            }

            return Ok(Command::Continue);
          }
        }
      }
      Readiness::Quiet => {}
    }

    let Ok(change) = self.connector_event(ready.connectors);
    let Ok(action) = self.display_action(ready.output, change, now);

    match (action, &mut self.display) {
      (DisplayAction::Hold, _) => return Ok(Command::Continue),
      (DisplayAction::Reopen, _) => self.reopen(now, desktop, wayland)?,
      (DisplayAction::ReadEvents, Display::Active { scanout, .. }) => match scanout.presented() {
        Ok(Some(presented)) => {
          let Ok(()) = self.complete_presentation(desktop, presented);
        }
        Ok(None) => {}
        Err(fault) => {
          console_core_logging::debug!("could not read DRM presentation events: {fault}");
          self.reopen(now, desktop, wayland)?;
        }
      },
      (DisplayAction::Keep, _)
      | (DisplayAction::ReadEvents, Display::Paused | Display::Unavailable { .. }) => {}
    }

    let Ok(()) = self.input.dispatch(ready.input, now, desktop);

    let hotplug = self.input.changed(ready.hotplug)?;

    match hotplug {
      hotplug::Observation::Current => {}
      hotplug::Observation::Changed => self.input.open_session(&self.session)?,
    }

    let Ok(()) = self.input.publish(desktop);

    Ok(Command::Continue)
  }

  fn complete_presentation(
    &mut self,
    desktop: &mut Desktop,
    presented: Presented,
  ) -> Result<(), Never> {
    let Ok(completed) = self.delivery.request(frame::Request::Presented);
    let frame::Frame {
      callbacks,
      lock,
      feedback,
    } = match completed {
      Some(frame) => frame,
      None => return Ok(()),
    };
    let Ok(()) = desktop.lock_presented(lock);
    let Ok(timestamp) = crate::time(presented.latest);

    for callback in callbacks {
      callback.done(timestamp);
    }

    match presented.clock {
      PresentationClock::Monotonic => feedback.presented(desktop, |output| {
        let connected = self.outputs.iter().find(|connected| {
          let Ok(label) = connector_label(**connected);

          self.ids.get(&label) == Some(&output)
        })?;
        let stamp = presented
          .outputs
          .iter()
          .find(|stamp| stamp.connector == connected.connector)?;
        let Ok(refresh_millihertz) = connected.refresh_millihertz();

        Some(frame_feedback::Presented {
          timestamp: stamp.timestamp,
          refresh_millihertz,
          retrace: frame_feedback::Retrace::Display(stamp.sequence),
        })
      }),
      PresentationClock::Unverified => {
        drop(feedback);
        Ok(())
      }
    }
  }

  fn connector_event(&mut self, event: Readiness) -> Result<DisplayChange, Never> {
    let change = match (&self.watch, event) {
      (_, Readiness::Quiet) | (None, _) => DisplayChange::Current,
      (Some(_), Readiness::Failed) => {
        self.watch = None;
        console_core_logging::warn!("DRM connector event descriptor closed");
        DisplayChange::Changed
      }
      (Some(watch), Readiness::Readable) => match run_shared(Hotplug::observe(), watch) {
        Ok(observed) => observed,
        Err(fault) => {
          self.watch = None;
          console_core_logging::warn!("DRM connector event stream closed: {fault}");
          DisplayChange::Changed
        }
      },
    };

    Ok(change)
  }

  fn display_action(
    &self,
    output: Readiness,
    connectors: DisplayChange,
    now: Duration,
  ) -> Result<DisplayAction, Never> {
    let action = match (&self.display, output, connectors) {
      (Display::Paused, _, _) => DisplayAction::Hold,
      (Display::Unavailable { .. }, _, DisplayChange::Changed)
      | (Display::Active { .. }, Readiness::Failed, _) => DisplayAction::Reopen,
      (Display::Unavailable { retry }, _, DisplayChange::Current) => match now.cmp(retry) {
        Ordering::Less => DisplayAction::Keep,
        Ordering::Equal | Ordering::Greater => DisplayAction::Reopen,
      },
      (Display::Active { .. }, event, change) => {
        let topology = match change {
          DisplayChange::Current => DisplayChange::Current,
          DisplayChange::Changed => {
            let Ok(topology) = self.display_change();
            topology
          }
        };

        match (event, topology) {
          (_, DisplayChange::Changed) | (Readiness::Failed, _) => DisplayAction::Reopen,
          (Readiness::Readable, DisplayChange::Current) => DisplayAction::ReadEvents,
          (Readiness::Quiet, DisplayChange::Current) => DisplayAction::Keep,
        }
      }
    };

    Ok(action)
  }

  fn display_change(&self) -> Result<DisplayChange, Never> {
    Ok(match &self.display {
      Display::Active { scanout, .. } => {
        match scanout.probe_outputs_with_modes(|name, size, refresh| {
          let Ok(rank) = mode_rank(&self.active_modes, name, size, refresh);
          rank
        }) {
          Ok(observed) => match Equality::from(observed == self.outputs) {
            Equality::Equal => DisplayChange::Current,
            Equality::Unequal => DisplayChange::Changed,
          },
          Err(fault) => {
            console_core_logging::debug!("could not probe DRM outputs: {fault}");
            DisplayChange::Changed
          }
        }
      }
      Display::Unavailable { .. } => DisplayChange::Changed,
      Display::Paused => DisplayChange::Current,
    })
  }

  fn reopen(
    &mut self,
    now: Duration,
    desktop: &mut Desktop,
    wayland: &DisplayHandle,
  ) -> io::Result<()> {
    self.display = Display::Unavailable {
      retry: now.saturating_add(Duration::from_secs(1)),
    };
    self.retained.clear();
    let Ok(_no_completion) = self.delivery.request(frame::Request::Invalidate);

    match self.open_replacement() {
      Ok((scanout, installed)) => {
        let Ok(()) = self.mode_request.settled(installed, &mut self.active_modes);
        let Ok(outputs) = collect_outputs(&scanout);
        self.outputs = outputs;
        let Ok(()) = warn_unavailable_modes(&self.active_modes, &self.outputs);
        let next = match self.outputs.as_slice() {
          [] => DisplayWake::Poll,
          [_, ..] => DisplayWake::Repaint,
        };
        self.display = Display::Active {
          scanout: Box::new(scanout),
          next,
        };
      }
      Err(fault) => {
        console_core_logging::warn!("could not reopen the DRM card: {fault}");
        self.outputs.clear();
      }
    }

    self.remember_outputs()?;
    let Ok(specs) = self.output_specs();
    desktop.reconcile_outputs(wayland, &specs)?;
    let Ok(()) = self.publish_output_modes(desktop);
    let Ok(()) = desktop.request_repaint();

    Ok(())
  }

  fn open_replacement(&self) -> io::Result<(Scanout, InstalledModes)> {
    match &self.mode_request {
      ModeRequest::Pending(requested) => {
        match open_scanout(&self.session, &self.card, requested, self.requested_power) {
          Ok(scanout) => return Ok((scanout, InstalledModes::Requested)),
          Err(fault) => console_core_logging::warn!(
            "could not apply the configured DRM modes: {fault}; restoring the previous modes"
          ),
        }
      }
      ModeRequest::Observed(_) => {}
    }

    let restored = open_scanout(
      &self.session,
      &self.card,
      &self.active_modes,
      self.requested_power,
    )?;

    Ok((restored, InstalledModes::Previous))
  }

  fn session_changed(
    &mut self,
    event: SessionEvent,
    now: Duration,
    desktop: &mut Desktop,
    wayland: &DisplayHandle,
  ) -> io::Result<()> {
    match (event, &self.display) {
      (SessionEvent::Disabled, _) => {
        let Ok(()) = self.input.suspend(now, desktop);
        self.display = Display::Paused;
        self.retained.clear();
        let Ok(_no_completion) = self.delivery.request(frame::Request::Invalidate);
        let Ok(()) = self
          .delivery
          .retain(console_wayland::server::Resource::is_alive);
        self.session.acknowledge_disable()?;
      }
      (SessionEvent::Enabled, Display::Paused) => {
        self.input.open_session(&self.session)?;
        self.reopen(now, desktop, wayland)?;
        let Ok(()) = self.input.publish(desktop);
      }
      (SessionEvent::Enabled, Display::Active { .. } | Display::Unavailable { .. }) => {}
    }

    Ok(())
  }

  fn poll(
    &self,
    sources: &[BorrowedFd<'_>],
    now: Duration,
    polling: &mut impl Polling,
  ) -> io::Result<Ready> {
    let fixed = [
      (
        Watch::Seat,
        PollFd::from_borrowed_fd(self.session.as_fd(), PollFlags::IN),
      ),
      (
        Watch::Stop,
        PollFd::from_borrowed_fd(self.stop.as_fd(), PollFlags::IN),
      ),
    ];
    let connectors = self.watch.as_ref().map(|watch| {
      (
        Watch::Connectors,
        PollFd::from_borrowed_fd(watch.as_fd(), PollFlags::IN),
      )
    });
    let scanout = match &self.display {
      Display::Active { scanout, .. } => Some((
        Watch::Scanout,
        PollFd::from_borrowed_fd(scanout.as_fd(), PollFlags::IN),
      )),
      Display::Paused | Display::Unavailable { .. } => None,
    };
    let input = match self.display {
      Display::Paused => None,
      Display::Active { .. } | Display::Unavailable { .. } => {
        let Ok(monitor) = self.input.watch_changes();
        let Ok(nodes) = self.input.watch_nodes();
        Some(
          std::iter::once((Watch::InputChanges, monitor))
            .chain(nodes.map(|node| (Watch::InputDevice, node))),
        )
      }
    };
    let external = sources.iter().map(|fd| {
      (
        Watch::External,
        PollFd::from_borrowed_fd(*fd, PollFlags::IN),
      )
    });
    let (roles, mut watched): (Vec<_>, Vec<_>) = fixed
      .into_iter()
      .chain(connectors)
      .chain(scanout)
      .chain(input.into_iter().flatten())
      .chain(external)
      .unzip();

    let timeout = match self.display {
      Display::Unavailable { retry } => Some(retry.saturating_sub(now)),
      Display::Active { .. } | Display::Paused => None,
    };
    let _wake = descriptor_wait::wait(&mut watched, timeout).run(polling)?;
    let Ok(ready) = Ready::collect(roles.into_iter().zip(watched.iter().map(PollFd::revents)));

    Ok(ready)
  }
}

#[must_use]
fn mode_preferences(
  settings: &OutputSettings,
) -> Result<impl Iterator<Item = (&str, ModePreference)> + '_, Never> {
  Ok(
    settings
      .per_output
      .iter()
      .filter_map(|(name, setting)| setting.mode.map(|mode| (name.as_str(), mode))),
  )
}

#[must_use]
fn collect_modes(settings: &OutputSettings) -> Result<ModePreferences, Never> {
  let Ok(preferences) = mode_preferences(settings);

  Ok(
    preferences
      .map(|(name, mode)| (name.to_owned(), mode))
      .collect(),
  )
}

#[must_use]
fn mode_rank(
  preferences: &ModePreferences,
  name: &str,
  size: Size<u32>,
  refresh: u32,
) -> Result<Option<u32>, Never> {
  match preferences.get(name) {
    Some(preference) => preference.rank(size, refresh),
    None => Ok(None),
  }
}

fn open_scanout(
  session: &Session,
  card: &Path,
  preferences: &ModePreferences,
  power: Power,
) -> io::Result<Scanout> {
  let Ok(drm) = drm_power(power);
  Scanout::open_with_power(session, card, drm, |name, size, refresh| {
    let Ok(rank) = mode_rank(preferences, name, size, refresh);
    rank
  })
}

fn drm_power(power: Power) -> Result<console_operating_system_linux::kms::Power, Never> {
  use console_operating_system_linux::kms;

  Ok(match power {
    Power::On => kms::Power::On,
    Power::Off => kms::Power::Off,
  })
}

struct ScanoutScene<'desktop> {
  desktop: &'desktop Desktop,
  outputs: &'desktop [ConnectedOutput],
  ids: &'desktop BTreeMap<ConnectorLabel, OutputId>,
  retained: &'desktop mut BTreeMap<OutputId, RetainedScanout>,
  #[cfg(feature = "vulkan")]
  accelerated: Option<&'desktop mut Accelerated>,
}

impl ScanoutScene<'_> {
  fn paint(
    &mut self,
    connector: Connector,
    pixels: &mut [u8],
    mode: console_operating_system_linux::kms::OutputMode,
  ) -> io::Result<()> {
    let output = self
      .outputs
      .iter()
      .find(|output| output.connector == connector)
      .and_then(|output| {
        let Ok(label) = connector_label(*output);
        let id = self.ids.get(&label)?;
        let Ok(display) = self.desktop.display(*id);

        display
      });
    let display =
      output.ok_or_else(|| io::Error::other("KMS scanout is missing its desktop output"))?;

    let layout = FrameLayout {
      pitch: mode.pitch,
      extent: mode.size,
    };

    let retained = self.retained.entry(display.id).or_default();

    #[cfg(feature = "vulkan")]
    match self.accelerated.as_deref_mut() {
      Some(renderer) => {
        return retained.paint_with(
          self.desktop, display, pixels, layout, mode.slot, (renderer, Accelerated::paint),
        );
      }
      None => {}
    }

    retained.paint(
      self.desktop,
      display,
      pixels,
      layout,
      mode.slot,
    )
  }
}

fn collect_outputs(scanout: &Scanout) -> Result<Vec<ConnectedOutput>, Never> {
  let Ok(outputs) = scanout.outputs();
  Ok(outputs.collect())
}

fn warn_unavailable_modes(
  preferences: &ModePreferences,
  outputs: &[ConnectedOutput],
) -> Result<(), Never> {
  for output in outputs {
    let name = format!("{}-{}", output.interface, output.number);

    let requested = {
      let optional_requested = preferences.get(&name);

      match optional_requested {
        Some(matched_requested) => matched_requested,
        ::core::option::Option::None => continue,
      }
    };

    let Ok(size) = output.size();
    let Ok(refresh) = output.refresh_millihertz();
    let Ok(distance) = requested.rank(size, refresh);

    match Equality::from(distance.is_some()) {
      Equality::Equal => {}
      Equality::Unequal => console_core_logging::warn!(
        "requested mode {requested:?} unavailable for {name}; using {}x{} at {refresh} mHz",
        size.width,
        size.height
      ),
    }
  }

  Ok(())
}

fn output_mode(output: ConnectedOutput) -> Result<OutputMode, Never> {
  let Ok(size) = output.size();
  let Ok(refresh_millihertz) = output.refresh_millihertz();

  Ok(OutputMode {
    size,
    refresh_millihertz,
    name: "Linux DRM/KMS",
  })
}

fn connector_label(output: ConnectedOutput) -> Result<ConnectorLabel, Never> {
  Ok(ConnectorLabel {
    interface: output.interface,
    number: output.number,
  })
}

enum DisplayAction {
  Hold,
  Keep,
  ReadEvents,
  Reopen,
}

enum Watch {
  Seat,
  Stop,
  Scanout,
  Connectors,
  InputChanges,
  InputDevice,
  External,
}

struct Ready {
  session: Readiness,
  stop: Readiness,
  output: Readiness,
  connectors: Readiness,
  hotplug: PollFlags,
  input: Vec<PollFlags>,
}

impl Ready {
  fn collect(reports: impl Iterator<Item = (Watch, PollFlags)>) -> Result<Self, Never> {
    let mut ready = Self {
      session: Readiness::Quiet,
      stop: Readiness::Quiet,
      output: Readiness::Quiet,
      connectors: Readiness::Quiet,
      hotplug: PollFlags::empty(),
      input: Vec::new(),
    };

    for (role, flags) in reports {
      match role {
        Watch::Seat => ready.session = Readiness::from(flags),
        Watch::Stop => ready.stop = Readiness::from(flags),
        Watch::Scanout => ready.output = Readiness::from(flags),
        Watch::Connectors => ready.connectors = Readiness::from(flags),
        Watch::InputChanges => ready.hotplug = flags,
        Watch::InputDevice => ready.input.push(flags),
        Watch::External => {}
      }
    }

    Ok(ready)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_installed_fallback_settles_the_request_without_changing_active_preferences() {
    let preference = ModePreference {
      size: Size {
        width: 1920,
        height: 1080,
      },
      refresh_millihertz: Some(60_000),
    };
    let desired = ModePreferences::from([(String::from("HDMI-A-1"), preference)]);
    let mut request = ModeRequest::Pending(desired.clone());
    let mut active = ModePreferences::new();
    let Ok(()) = request.settled(InstalledModes::Previous, &mut active);
    assert!(matches!(request, ModeRequest::Observed(ref settings) if settings == &desired));
    assert!(active.is_empty());

    request = ModeRequest::Pending(desired.clone());
    let Ok(()) = request.settled(InstalledModes::Requested, &mut active);
    assert!(matches!(request, ModeRequest::Observed(ref settings) if settings == &desired));
    assert_eq!(active, desired);
  }

  #[test]
  fn missing_optional_descriptors_do_not_shift_device_events() {
    let Ok(ready) = Ready::collect(
      [
        (Watch::Seat, PollFlags::empty()),
        (Watch::Stop, PollFlags::empty()),
        (Watch::Scanout, PollFlags::IN | PollFlags::ERR),
        (Watch::InputChanges, PollFlags::IN),
        (Watch::InputDevice, PollFlags::empty()),
        (Watch::InputDevice, PollFlags::IN),
        (Watch::External, PollFlags::IN),
      ]
      .into_iter(),
    );

    assert_eq!(ready.output, Readiness::Failed);
    assert_eq!(ready.connectors, Readiness::Quiet);
    assert_eq!(ready.hotplug, PollFlags::IN);
    assert_eq!(ready.input, [PollFlags::empty(), PollFlags::IN]);
  }
}
