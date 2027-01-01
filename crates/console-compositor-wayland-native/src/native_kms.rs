//! Connect the Wayland event loop to the Linux session and scanout adapter.

use crate::Command;
use crate::Wakeup;
use crate::native::Inputs;
use console_compositor_core::output::{ModePreference, OutputId, Power};
use console_compositor_wayland_desktop::desktop::frame_feedback;
use console_compositor_wayland_desktop::desktop::output::{
  AvailableMode, ConnectorLabel, HardwareSettings, OutputSettings, OutputSpec,
};
use console_compositor_wayland_desktop::desktop::{Desktop, OUTPUT, OutputMode, Paint};
use console_compositor_wayland_desktop::presentation::accelerated::Accelerated;
use console_compositor_wayland_desktop::presentation::{self, Cursor, InputDelivery};
use console_compositor_wayland_desktop::presentation::{FrameLayout, retained::RetainedScanout};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use console_core_effect_hosted::Clock;
use console_core_geometry::Size;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_operating_system::descriptor_wait::{self, Polling, Readiness};
use console_operating_system::input::{Service, hotplug};
use console_operating_system::kms::{
  AdaptiveSync, DisplayChange, Hotplug, PresentationClock, Session, SessionEvent,
  SharedSubmission, Submission,
};
use console_operating_system::wayland::server::DisplayHandle;
use console_operating_system::wayland::server::backend::ObjectId;
use console_operating_system::wayland::server::protocol::{wl_callback, wl_seat};
use console_operating_system::{Effect, run_shared};
use console_operating_system_descriptors::{Conditions, WatchSource};
use std::cmp::Ordering;
use std::collections::{BTreeMap, btree_map::Entry};
use std::io;
use std::num::NonZeroU32;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;

mod cards;
mod deadlines;
mod graphics;
use cards::{Cards, ConnectedOutput, Connector, Presented};
use console_compositor_core::frame;

enum Display {
  Active {
    scanout: Box<Cards>,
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
  stop: io::PipeReader,
  card: PathBuf,
  watch: Option<Hotplug>,
  hardware: HardwareSettings,
  mirrors: BTreeMap<OutputId, OutputId>,
  outputs: Vec<ConnectedOutput>,
  ids: BTreeMap<ConnectorLabel, OutputId>,
  connectors: BTreeMap<OutputId, Connector>,
  deadlines: deadlines::Deadlines,
  delivery: frame::Schedule<wl_callback::WlCallback, ObjectId, frame_feedback::Submitted>,
  retained: BTreeMap<OutputId, RetainedScanout>,
  accelerated: Option<Accelerated>,
  mode_request: ModeRequest,
  active_modes: ModePreferences,
  requested_power: Power,
}

impl NativeKms {
  pub fn register_sync(
    &self,
    desktop: &mut Desktop,
    handle: &DisplayHandle,
  ) -> Result<(), Never> {
    use console_operating_system::kms::Timelines;
    if self.accelerated.is_some() {
      let Ok(()) = desktop.retain_graphics_buffers();
    }
    let device = match &self.display {
      Display::Active { scanout, .. } => scanout.devices.get(&None),
      Display::Paused | Display::Unavailable { .. } => None,
    };

    match device.map(Timelines::open) {
      Some(Ok(timelines)) => {
        console_compositor_wayland_desktop::desktop::explicit_sync::register(
          desktop, handle, timelines,
        )
      }
      Some(Err(fault)) => {
        console_core_logging::debug!("DRM timeline synchronization unavailable: {fault}");
        Ok(())
      }
      None => Ok(()),
    }
  }

  pub fn graphics_buffer_importer(
    &self,
  ) -> Result<Option<Box<dyn console_compositor_wayland_buffers::graphics::Importer>>, Never> {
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
    let (stop, session) = Self::open_stop()?;
    let Ok(watch) = Inputs::watch();
    let mut input = watch.run(devices)?;
    input.open_session(&session)?;
    let Ok(watch_2) = Self::open_watch(&card, settings);
    let Ok(observed_modes) = collect_modes(settings);
    let (display, active_modes) = Self::open_display(&card, settings, &session, &observed_modes)?;
    let Ok(outputs) = display.outputs();
    let Ok(()) = warn_unavailable_modes(&active_modes, &outputs);
    let device = display
      .devices
      .get(&None)
      .ok_or_else(|| io::Error::other("missing primary display card"))?;
    let accelerated = match Accelerated::open(console_compositor_graphics::Selection::Display(
      device.as_fd(),
    )) {
      Ok(renderer) => renderer,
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
      hardware: settings.hardware.clone(),
      mirrors: BTreeMap::new(),
      outputs,
      ids: BTreeMap::new(),
      connectors: BTreeMap::new(),
      delivery: frame::Schedule::default(),
      deadlines: deadlines::Deadlines::default(),
      retained: BTreeMap::new(),
      accelerated,
      mode_request: ModeRequest::Observed(observed_modes),
      active_modes,
      requested_power: Power::On,
    };
    native.remember_outputs()?;

    Ok(native)
  }

  fn open_stop() -> io::Result<(io::PipeReader, Session)> {
    let stop = console_operating_system_signals::stop_pipe()?;
    let session = Session::open()?;
    session.activate()?;
    Ok((stop, session))
  }

  fn open_watch(
    card: &PathBuf,
    settings: &OutputSettings,
  ) -> core::result::Result<Option<Hotplug>, Never> {
    Ok(
      match Hotplug::watch_cards(card, &settings.hardware.additional_cards) {
        Ok(monitor) => Some(monitor),
        Err(fault) => {
          console_core_logging::warn!("could not subscribe to DRM connector events: {fault}");
          None
        }
      },
    )
  }

  fn open_display(
    card: &PathBuf,
    settings: &OutputSettings,
    session: &Session,
    observed_modes: &BTreeMap<String, ModePreference>,
  ) -> io::Result<(Cards, BTreeMap<String, ModePreference>)> {
    Ok(
      match Cards::open(session, card, &settings.hardware, observed_modes, Power::On) {
        Ok(scanout) => (scanout, observed_modes.clone()),
        Err(fault) => match Equality::from(observed_modes.is_empty()) {
          Equality::Unequal => {
            console_core_logging::warn!(
              "could not apply the configured DRM modes: {fault}; using preferred modes"
            );
            let preferred = Cards::open(
              session,
              card,
              &settings.hardware,
              &ModePreferences::new(),
              Power::On,
            )?;

            (preferred, ModePreferences::new())
          }
          Equality::Equal => return Err(fault),
        },
      },
    )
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
    let mut hdr = std::collections::BTreeSet::new();

    let scanout = match &self.display {
      Display::Active { scanout, .. } => scanout,
      Display::Paused | Display::Unavailable { .. } => {
        let Ok(()) = desktop.update_hdr_outputs(hdr);
        return desktop.publish_output_modes(available);
      }
    };

    'output: for output in &self.outputs {
      let Ok(label) = connector_label(*output);
      let identifier = match self.ids.get(&label) {
        Some(identifier) => *identifier,
        None => continue 'output,
      };

      let range = scanout
        .devices
        .get(&output.connector.card)
        .and_then(|device| {
          let Ok(range) = device.dynamic_range(output.connector.local);
          range
        });

      match range {
        Some(console_operating_system::kms::DynamicRange::Hdr10) => {
          let _added = hdr.insert(identifier);
        }
        Some(console_operating_system::kms::DynamicRange::Sdr) | None => {}
      }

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

    let Ok(()) = desktop.update_hdr_outputs(hdr);
    desktop.publish_output_modes(available)
  }

  pub fn presentation_clock(&self) -> Result<PresentationClock, Never> {
    match &self.display {
      Display::Active { scanout, .. } => scanout.presentation_clock(),
      Display::Paused | Display::Unavailable { .. } => Ok(PresentationClock::Unverified),
    }
  }

  pub fn set_power(&mut self, desktop: &mut Desktop, requested: Power) -> io::Result<()> {
    if let Display::Active { scanout, .. } = &mut self.display {
      if let Some(graphics) = &mut scanout.graphics {
        if let graphics::Progress::Discard = graphics.cancel()? {
          let Ok(()) = self
            .delivery
            .invalidate(console_operating_system::wayland::server::Resource::is_alive);
          let Ok(()) = desktop.request_repaint();
        }
      }
      if self.accelerated.is_some() {
        let Ok(()) = desktop.resolve_buffers();
      }
    }
    let Ok(()) = self.deadlines.reset();
    self.retained.clear();
    let mut finished = Vec::new();
    let changed = match &mut self.display {
      Display::Active { scanout, .. } => {
        let drained = scanout.finish_pending(&mut finished);
        let Ok(power) = drm_power(requested);
        let mut scene = ScanoutScene {
          desktop,
          outputs: &self.outputs,
          ids: &self.ids,
          mirrors: &self.mirrors,
          retained: &mut self.retained,
          accelerated: self.accelerated.as_mut(),
        };

        match drained {
          Ok(()) => scanout.set_power(power, &mut scene),
          Err(fault) => Err(fault),
        }
      }
      Display::Paused | Display::Unavailable { .. } => {
        self.requested_power = requested;
        return Ok(());
      }
    };

    for presented in finished {
      let Ok(()) = self.complete_presentation(desktop, presented, None);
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

    match Equality::from(self.hardware == settings.hardware) {
      Equality::Equal => {}
      Equality::Unequal => {
        let Ok(requested) = collect_modes(settings);
        self.mode_request = ModeRequest::Pending(requested);
        self.hardware.clone_from(&settings.hardware);

        match Hotplug::watch_cards(&self.card, &self.hardware.additional_cards) {
          Ok(watch) => self.watch = Some(watch),
          Err(fault) => {
            console_core_logging::warn!("could not renew DRM hotplug subscription: {fault}")
          }
        }

        return self.refresh_modes_reopen(now, desktop, wayland);
      }
    }

    match (self.requested_power, &self.display) {
      (Power::On, Display::Active { scanout, .. }) => match scanout.signals {
        cards::SignalSetup::Ready => {}
        cards::SignalSetup::DeferredUntilWake => return self.reopen(now, desktop, wayland),
      },
      (Power::Off, _) | (Power::On, Display::Unavailable { .. } | Display::Paused) => {}
    }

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

  fn refresh_modes_reopen(
    &mut self,
    now: Duration,
    desktop: &mut Desktop,
    wayland: &DisplayHandle,
  ) -> io::Result<()> {
    match self.display {
      Display::Active { .. } => self.reopen(now, desktop, wayland),
      Display::Unavailable { .. } | Display::Paused => Ok(()),
    }
  }

  fn remember_outputs(&mut self) -> io::Result<()> {
    let Ok(mut assigned) = fixed_index(self.ids.len());
    self.connectors.clear();
    let mut names = BTreeMap::new();

    for output in &self.outputs {
      let Ok(label) = connector_label(*output);

      let name = label.to_string();
      let identifier = match self.ids.entry(label) {
        Entry::Occupied(slot) => *slot.get(),
        Entry::Vacant(slot) => {
          assigned = assigned.within_limits_add(1);
          let id = u32::try_from(assigned).map_err(io::Error::other)?;
          *slot.insert(OutputId(id))
        }
      };
      let _previous = self.connectors.insert(identifier, output.connector);
      let _known = names.insert(name, identifier);
    }

    let Ok(mirrors) = self.hardware.mirror_links(&names);
    self.mirrors = mirrors;

    Ok(())
  }

  fn output_specs(&self) -> Result<Vec<OutputSpec>, Never> {
    Ok(
      self
        .outputs
        .iter()
        .flat_map(|output| {
          let Ok(mode) = output_mode(*output);
          let Ok(label) = connector_label(*output);

          self
            .ids
            .get(&label)
            .reject(|id| self.mirrors.contains_key(*id))
            .map(|id| OutputSpec {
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
      console_operating_system::kms::Power::Off => {
        let Ok(frame) = desktop.lock_frame();
        let Ok(()) = desktop.lock_presented(frame);
        let Ok(()) = desktop.discard_presentation_feedback();
        let Ok(()) = desktop.retire_unused_buffers(std::iter::empty());
        return Ok(Command::Continue);
      }
      console_operating_system::kms::Power::On => {}
    }

    match paint {
      Paint::Current => {}
      Paint::Pending => {
        let Ok(()) = self.delivery.damage(self.connectors.keys().copied());
        let Ok(()) = desktop.begin_paint();
      }
    }

    let Ok(()) = self.delivery.ready_into(&mut self.deadlines.ready);
    let Ok(dispatch) = clock.elapsed();
    let Ok(()) = self.deadlines.order(dispatch);

    for &id in self.deadlines.ready.iter().rev() {
      let connector = self
        .connectors
        .get(&id)
        .copied()
        .ok_or_else(|| io::Error::other("missing scheduled output"))?;
      let origin = match (self.connectors.len(), self.mirrors.len()) {
        (1, 0) => {
          let Ok(origin) = desktop.plane_origin(id);
          origin
        }
        _ => None,
      };
      let device = display
        .devices
        .get_mut(&connector.card)
        .ok_or_else(|| io::Error::other("missing scheduled card"))?;
      let plane = device.place_pointer(connector.local, origin, |bytes, extent, pitch| {
        presentation::paint_desktop_pointer(desktop, bytes, extent, pitch)
      })?;
      let primary_cursor = match plane {
        Some(()) => Cursor::Hidden,
        None => Cursor::Visible,
      };
      self.retained.entry(id).or_default().primary_cursor = primary_cursor;
      let Ok(candidate) = desktop.take_scanout(id, primary_cursor);
      let direct = match candidate {
        Some(lease) => match display.direct(connector, lease) {
          Ok(outcome) => Some(outcome),
          Err(fault) => {
            console_core_logging::debug!("direct scanout unavailable: {fault}");
            None
          }
        },
        None => None,
      };
      let scheduled = match direct {
        Some(SharedSubmission::Queued) => Some(Submission::Queued),
        Some(SharedSubmission::WaitingForDisplay) => Some(Submission::WaitingForFlip),
        Some(SharedSubmission::WaitingForProducer | SharedSubmission::Interrupted) | None => None,
      };
      let scheduled = match (
        scheduled,
        &mut display.graphics,
        self.connectors.len(),
        connector.card,
      ) {
        (None, Some(graphics), 1, None) => {
          let card = display
            .devices
            .get(&None)
            .ok_or_else(|| io::Error::other("missing primary display"))?;
          let Ok(result) = graphics.submit(
            card,
            connector,
            desktop,
            id,
            self.retained.entry(id).or_default(),
            clock,
          );
          result
        }
        (outcome, Some(graphics), _, _) => {
          let Ok(()) = graphics.skip();
          outcome
        }
        (outcome, None, _, _) => outcome,
      };
      let submitted = match scheduled {
        Some(outcome) => Ok(outcome),
        None => {
          if self.accelerated.is_some() {
            let Ok(()) = desktop.resolve_buffers();
          }
          let mut scene = ScanoutScene {
            desktop,
            outputs: &self.outputs,
            ids: &self.ids,
            mirrors: &self.mirrors,
            retained: &mut self.retained,
            accelerated: self.accelerated.as_mut(),
          };
          display.submit(connector, &mut scene)
        }
      };

      match submitted {
        Ok(Submission::Queued) => {
          let Ok(lock) = desktop.lock_frame();
          let Ok(callbacks) = desktop.presented_on(Some(id));
          let Ok(feedback) = desktop.feedback_on(id);
          let Ok(()) = self.delivery.submit(
            id,
            frame::Frame {
              callbacks,
              lock,
              feedback,
            },
          );
        }
        Ok(Submission::WaitingForFlip) => {}
        Err(fault) => match self.display_change() {
          Ok(DisplayChange::Modified) => {
            console_core_logging::debug!(
              "DRM topology changed during scanout submission: {fault}"
            );
            let Ok(now) = clock.elapsed();
            self.reopen(now, desktop, wayland)?;
            return Ok(Command::Continue);
          }
          Ok(DisplayChange::Current) => return Err(fault),
        },
      }
    }

    let Ok(unsubmitted) = self.delivery.unsubmitted();
    let Ok(()) = desktop.retire_unused_buffers(unsubmitted);
    let Ok(still_unsubmitted) = self.delivery.unsubmitted();
    let Ok(()) = desktop.discard_hidden_feedback(still_unsubmitted);
    Ok(Command::Continue)
  }

  pub fn pending_render(&self) -> Result<Option<(BorrowedFd<'_>, Duration)>, Never> {
    match &self.display {
      Display::Active { scanout, .. } => match &scanout.graphics {
        Some(graphics) => graphics.pending(),
        None => Ok(None),
      },
      Display::Paused | Display::Unavailable { .. } => Ok(None),
    }
  }

  pub fn wait(
    &mut self,
    sources: &[BorrowedFd<'_>],
    desktop: &mut Desktop,
    wayland: &mut DisplayHandle,
    clock: &impl Clock,
    polling: &mut impl Polling,
  ) -> io::Result<(Command, Wakeup)> {
    let next = match &mut self.display {
      Display::Active { next, .. } => std::mem::replace(next, DisplayWake::Poll),
      Display::Paused | Display::Unavailable { .. } => DisplayWake::Poll,
    };

    match next {
      DisplayWake::Repaint => return Ok((Command::Continue, Wakeup::General)),
      DisplayWake::Poll => {}
    }

    let Ok(before_poll) = clock.elapsed();
    let ready = self.poll(sources, before_poll, polling)?;
    let mut wakeup = ready.wakeup;

    match ready.stop {
      Readiness::Readable | Readiness::Failed => return Ok((Command::Stop, Wakeup::General)),
      Readiness::Idle => {}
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

            return Ok((Command::Continue, Wakeup::General));
          }
        }
      }
      Readiness::Idle => {}
    }

    let Ok(change) = self.connector_event(ready.connectors);
    let Ok(action) = self.display_action(ready.output, change, now);

    match (action, &mut self.display) {
      (
        DisplayAction::Hold,
        Display::Paused | Display::Active { .. } | Display::Unavailable { .. },
      ) => return Ok((Command::Continue, Wakeup::General)),
      (
        DisplayAction::Reopen,
        Display::Paused | Display::Active { .. } | Display::Unavailable { .. },
      ) => self.reopen(now, desktop, wayland)?,
      (DisplayAction::ReadEvents, Display::Active { scanout, .. }) => match scanout.presented() {
        Ok(events) => {
          for presented in events {
            let Ok(()) = self.complete_presentation(desktop, presented, Some(now));
          }
        }
        Err(fault) => {
          console_core_logging::debug!("could not read DRM presentation events: {fault}");
          self.reopen(now, desktop, wayland)?;
        }
      },
      (
        DisplayAction::Retain,
        Display::Paused | Display::Active { .. } | Display::Unavailable { .. },
      )
      | (DisplayAction::ReadEvents, Display::Paused | Display::Unavailable { .. }) => {}
    }

    let Ok(delivered) = self.input.dispatch(ready.input, now, desktop);

    match (delivered, ready.output) {
      (InputDelivery::Delivered, Readiness::Idle | Readiness::Readable | Readiness::Failed)
      | (InputDelivery::None, Readiness::Readable) => wayland.flush_clients()?,
      (InputDelivery::None, Readiness::Idle | Readiness::Failed) => {}
    }

    if let Display::Active { scanout, .. } = &mut self.display {
      if let (Some(graphics), Some(card)) =
        (&mut scanout.graphics, scanout.devices.get_mut(&None))
      {
        match graphics.complete(card, desktop, now, ready.render) {
          Ok(graphics::Progress::Current) => {}
          Ok(graphics::Progress::Discard) => {
            wakeup = Wakeup::General;
            self.retained.clear();
            let Ok(()) = self
              .delivery
              .invalidate(console_operating_system::wayland::server::Resource::is_alive);
            let Ok(()) = self.delivery.damage(self.connectors.keys().copied());
          }
          Err(fault) => {
            console_core_logging::warn!(
              "compositor: retiring failed display submission: {fault}"
            );
            wakeup = Wakeup::General;
            self.reopen(now, desktop, wayland)?;
          }
        }
      }
    }

    let hotplug = self.input.changed(ready.hotplug)?;

    match hotplug {
      hotplug::Observation::Current => {}
      hotplug::Observation::Modified => self.input.open_session(&self.session)?,
    }

    let Ok(()) = self.input.publish(desktop);

    Ok((Command::Continue, wakeup))
  }

  fn complete_presentation(
    &mut self,
    desktop: &mut Desktop,
    presented: Presented,
    received: Option<Duration>,
  ) -> Result<(), Never> {
    let connected = match self
      .outputs
      .iter()
      .find(|output| output.connector == presented.port)
    {
      Some(output) => output,
      None => return Ok(()),
    };
    let Ok(label) = connector_label(*connected);
    let id = match self.ids.get(&label) {
      Some(id) => *id,
      None => return Ok(()),
    };
    let Ok(count) = fixed_index(self.outputs.len());
    let Ok(completed) = self.delivery.complete(id, count);
    let frame::Frame {
      callbacks,
      lock,
      feedback,
    } = match completed {
      Some(frame) => frame,
      None => return Ok(()),
    };

    match received {
      Some(now) => {
        let Ok(rate) = connected.physical.refresh_millihertz();
        let Ok(()) = self.deadlines.observe(
          id,
          now,
          presented.stamp.adaptive_sync,
          NonZeroU32::new(rate),
        );
      }
      None => {}
    }

    let Ok(()) = desktop.lock_presented(lock);
    let Ok(timestamp) = crate::time(presented.stamp.timestamp);

    for callback in callbacks {
      callback.done(timestamp);
    }

    match presented.clock {
      PresentationClock::Monotonic => feedback.presented(desktop, |output| {
        let stamp = (output == id).then_some(&presented.stamp)?;
        let refresh_millihertz = match stamp.adaptive_sync {
          AdaptiveSync::On => None,
          AdaptiveSync::Default | AdaptiveSync::Off => {
            let Ok(rate) = connected.physical.refresh_millihertz();
            NonZeroU32::new(rate)
          }
        };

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
      (_, Readiness::Idle) | (None, _) => DisplayChange::Current,
      (Some(_), Readiness::Failed) => {
        self.watch = None;
        console_core_logging::warn!("DRM connector event descriptor closed");
        DisplayChange::Modified
      }
      (Some(watch), Readiness::Readable) => match run_shared(Hotplug::observe(), watch) {
        Ok(observed) => observed,
        Err(fault) => {
          self.watch = None;
          console_core_logging::warn!("DRM connector event stream closed: {fault}");
          DisplayChange::Modified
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
      (Display::Unavailable { .. }, _, DisplayChange::Modified)
      | (Display::Active { .. }, Readiness::Failed, _) => DisplayAction::Reopen,
      (Display::Unavailable { retry }, _, DisplayChange::Current) => match now.cmp(retry) {
        Ordering::Less => DisplayAction::Retain,
        Ordering::Equal | Ordering::Greater => DisplayAction::Reopen,
      },
      (Display::Active { scanout, .. }, event, change) => {
        let Ok(topology) = self.display_action_for_change(scanout, change);

        {
          let Ok(resolved) = Self::display_action_on_change(event, topology);
          resolved
        }
      }
    };

    Ok(action)
  }

  fn display_action_on_change(
    event: Readiness,
    topology: DisplayChange,
  ) -> Result<DisplayAction, Never> {
    Ok(match (event, topology) {
      (_, DisplayChange::Modified) | (Readiness::Failed, _) => DisplayAction::Reopen,
      (Readiness::Readable, DisplayChange::Current) => DisplayAction::ReadEvents,
      (Readiness::Idle, DisplayChange::Current) => DisplayAction::Retain,
    })
  }

  fn display_action_for_change(
    &self,
    scanout: &Box<Cards>,
    change: DisplayChange,
  ) -> Result<DisplayChange, Never> {
    Ok(match change {
      DisplayChange::Current => DisplayChange::Current,
      DisplayChange::Modified => match scanout.secondary_cards {
        cards::SecondaryCards::Absent => DisplayChange::Modified,
        cards::SecondaryCards::Available => {
          let Ok(topology) = self.display_change();

          topology
        }
      },
    })
  }

  fn display_change(&self) -> Result<DisplayChange, Never> {
    Ok(match &self.display {
      Display::Active { scanout, .. } => {
        match scanout.probe_outputs_with_modes(|name, size, refresh| {
          let Ok(rank) = mode_rank(&self.active_modes, name, size, refresh);
          rank
        }) {
          Ok(observed) => {
            let Ok(selected_observed) = self.display_change_observed(&observed);
            selected_observed
          }
          Err(fault) => {
            console_core_logging::debug!("could not probe DRM outputs: {fault}");
            DisplayChange::Modified
          }
        }
      }
      Display::Unavailable { .. } => DisplayChange::Modified,
      Display::Paused => DisplayChange::Current,
    })
  }

  fn display_change_observed(
    &self,
    observed: &[ConnectedOutput],
  ) -> Result<DisplayChange, Never> {
    Ok(match Equality::from(observed == self.outputs) {
      Equality::Equal => DisplayChange::Current,
      Equality::Unequal => DisplayChange::Modified,
    })
  }

  fn reopen(
    &mut self,
    now: Duration,
    desktop: &mut Desktop,
    wayland: &DisplayHandle,
  ) -> io::Result<()> {
    self.display = Display::Unavailable {
      retry: now.within_limits_add(Duration::from_secs(1)),
    };
    self.retained.clear();
    let Ok(()) = self.deadlines.reset();
    let Ok(()) = self
      .delivery
      .invalidate(console_operating_system::wayland::server::Resource::is_alive);

    match self.open_replacement() {
      Ok((scanout, installed)) => {
        let Ok(()) = self.mode_request.settled(installed, &mut self.active_modes);
        let Ok(outputs) = scanout.outputs();
        self.outputs = outputs;
        let Ok(()) = warn_unavailable_modes(&self.active_modes, &self.outputs);
        let Ok(next) = self.reopen_for_installed();
        self.display = Display::Active {
          scanout: Box::new(scanout),
          next,
        };
      }
      Err(fault) => {
        console_core_logging::warn!("could not reopen the DRM card: {fault}");
        self.outputs.clear();
        self.connectors.clear();
      }
    }

    self.remember_outputs()?;
    let Ok(specs) = self.output_specs();
    desktop.reconcile_outputs(wayland, &specs)?;
    let Ok(()) = self.publish_output_modes(desktop);
    let Ok(()) = desktop.request_repaint();

    Ok(())
  }

  fn reopen_for_installed(&mut self) -> core::result::Result<DisplayWake, Never> {
    Ok(match self.outputs.as_slice() {
      [] => DisplayWake::Poll,
      [_, ..] => DisplayWake::Repaint,
    })
  }

  fn open_replacement(&self) -> io::Result<(Cards, InstalledModes)> {
    match &self.mode_request {
      ModeRequest::Pending(requested) => {
        match Cards::open(
          &self.session,
          &self.card,
          &self.hardware,
          requested,
          self.requested_power,
        ) {
          Ok(scanout) => return Ok((scanout, InstalledModes::Requested)),
          Err(fault) => console_core_logging::warn!(
            "could not apply the configured DRM modes: {fault}; restoring the previous modes"
          ),
        }
      }
      ModeRequest::Observed(_) => {}
    }

    let restored = Cards::open(
      &self.session,
      &self.card,
      &self.hardware,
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
      (
        SessionEvent::Disabled,
        Display::Paused | Display::Active { .. } | Display::Unavailable { .. },
      ) => {
        let Ok(()) = self.input.suspend(now, desktop);
        self.display = Display::Paused;
        self.retained.clear();
        let Ok(()) = self.deadlines.reset();
        let Ok(()) = self
          .delivery
          .invalidate(console_operating_system::wayland::server::Resource::is_alive);
        self.session.acknowledge_disable()?;
      }
      (SessionEvent::Enabled, Display::Paused) => {
        self.session_changed_for_paused(now, desktop, wayland)?;
      }
      (SessionEvent::Enabled, Display::Active { .. } | Display::Unavailable { .. }) => {}
    }

    Ok(())
  }

  fn session_changed_for_paused(
    &mut self,
    now: Duration,
    desktop: &mut Desktop,
    wayland: &DisplayHandle,
  ) -> io::Result<()> {
    self.input.open_session(&self.session)?;
    self.reopen(now, desktop, wayland)?;
    let Ok(()) = self.input.publish(desktop);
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
        WatchSource::from((self.session.as_fd(), Conditions::READABLE)),
      ),
      (
        Watch::Stop,
        WatchSource::from((self.stop.as_fd(), Conditions::READABLE)),
      ),
    ];
    let connectors = self.watch.as_ref().map(|watch| {
      (
        Watch::Connectors,
        WatchSource::from((watch.as_fd(), Conditions::READABLE)),
      )
    });
    let scanout = match &self.display {
      Display::Active { scanout, .. } => Some(scanout.devices.values().map(|device| {
        (
          Watch::Scanout,
          WatchSource::from((device.as_fd(), Conditions::READABLE)),
        )
      })),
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
    let external = sources.iter().enumerate().map(|(index, fd)| {
      let role = match index {
        0 => Watch::Wayland,
        1.. => Watch::External,
      };
      (role, WatchSource::from((*fd, Conditions::READABLE)))
    });
    let Ok(pending) = self.pending_render();
    let render =
      pending.map(|(fd, _)| (Watch::Render, WatchSource::from((fd, Conditions::READABLE))));
    let (roles, mut watched): (Vec<_>, Vec<_>) = fixed
      .into_iter()
      .chain(connectors)
      .chain(render)
      .chain(scanout.into_iter().flatten())
      .chain(input.into_iter().flatten())
      .chain(external)
      .unzip();

    let timeout = match &self.display {
      Display::Active { .. } => pending.map(|(_, until)| until.within_limits_subtract(now)),
      Display::Unavailable { retry } => Some(retry.within_limits_subtract(now)),
      Display::Paused => None,
    };
    let wake = descriptor_wait::wait(&mut watched, timeout).run(polling)?;

    if let (descriptor_wait::Wake::TimedOut, Display::Active { .. }, Some(_)) =
      (wake, &self.display, timeout)
    {
      let Ok(mut ready) = Ready::collect(roles.into_iter().map(|role| (role, Conditions::EMPTY)));
      ready.wakeup = Wakeup::Interactive;
      return Ok(ready);
    }
    let Ok(ready) = Ready::collect(
      roles
        .into_iter()
        .zip(watched.iter().map(|source| source.observed)),
    );

    Ok(ready)
  }
}

#[must_use = "iterators are lazy and must be consumed"]
fn mode_preferences(
  settings: &OutputSettings,
) -> Result<impl Iterator<Item = (&str, ModePreference)> + '_, Never> {
  Ok(
    settings
      .per_output
      .iter()
      .flat_map(|(name, setting)| setting.mode.map(|mode| (name.as_str(), mode))),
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

fn drm_power(power: Power) -> Result<console_operating_system::kms::Power, Never> {
  use console_operating_system::kms;

  Ok(match power {
    Power::On => kms::Power::On,
    Power::Off => kms::Power::Off,
  })
}

struct ScanoutScene<'desktop> {
  desktop: &'desktop Desktop,
  outputs: &'desktop [ConnectedOutput],
  ids: &'desktop BTreeMap<ConnectorLabel, OutputId>,
  mirrors: &'desktop BTreeMap<OutputId, OutputId>,
  retained: &'desktop mut BTreeMap<OutputId, RetainedScanout>,
  accelerated: Option<&'desktop mut Accelerated>,
}

impl ScanoutScene<'_> {
  fn paint(
    &mut self,
    connector: Connector,
    pixels: &mut [u8],
    mode: console_operating_system::kms::OutputMode,
  ) -> io::Result<()> {
    let output = self
      .outputs
      .iter()
      .find(|output| output.connector == connector)
      .and_then(|output| {
        let Ok(label) = connector_label(*output);
        let id = self.ids.get(&label)?;
        let source = self.mirrors.get(id).copied();
        let selected = match source {
          Some(primary) => primary,
          None => *id,
        };
        let Ok(found) = self.desktop.display(selected);
        found.map(|display| (display, source))
      });
    let (display, source) =
      output.ok_or_else(|| io::Error::other("KMS scanout is missing its desktop output"))?;

    let layout = FrameLayout {
      pitch: mode.pitch,
      extent: mode.size,
    };

    match source {
      Some(_source) => return presentation::mirror(self.desktop, display, pixels, layout),
      None => {}
    }

    let retained = self.retained.entry(display.id).or_default();

    match self.accelerated.as_deref_mut() {
      Some(renderer) => {
        return retained.paint_accelerated(
          self.desktop,
          display,
          pixels,
          layout,
          mode.slot,
          renderer,
        );
      }
      None => {}
    }

    retained.paint(self.desktop, display, pixels, layout, mode.slot)
  }
}

fn warn_unavailable_modes(
  preferences: &ModePreferences,
  outputs: &[ConnectedOutput],
) -> Result<(), Never> {
  for output in outputs {
    let Ok(label) = connector_label(*output);
    let name = label.to_string();

    let requested = {
      let optional_requested = preferences.get(&name);

      match optional_requested {
        Some(matched_requested) => matched_requested,
        ::core::option::Option::None => continue,
      }
    };

    let Ok(size) = output.physical.size();
    let Ok(refresh) = output.physical.refresh_millihertz();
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
  let Ok(size) = output.physical.size();
  let Ok(refresh_millihertz) = output.physical.refresh_millihertz();

  Ok(OutputMode {
    size,
    refresh_millihertz,
    name: "Linux DRM/KMS",
  })
}

fn connector_label(output: ConnectedOutput) -> Result<ConnectorLabel, Never> {
  Ok(ConnectorLabel {
    secondary: output.connector.card,
    interface: output.physical.interface,
    number: output.physical.number,
  })
}

enum DisplayAction {
  Hold,
  Retain,
  ReadEvents,
  Reopen,
}

#[derive(Clone, Copy)]
enum Watch {
  Seat,
  Stop,
  Scanout,
  Render,
  Connectors,
  InputChanges,
  InputDevice,
  Wayland,
  External,
}

impl Watch {
  #[doc = "Any management event or descriptor failure keeps the full turn, even when input is also ready."]
  fn wake(self, flags: Conditions, previous: Option<Wakeup>) -> Result<Option<Wakeup>, Never> {
    Ok(match Readiness::from(flags) {
      Readiness::Idle => previous,
      Readiness::Failed => Some(Wakeup::General),
      Readiness::Readable => match self {
        Self::Render => previous,
        Self::Wayland | Self::InputDevice | Self::Scanout => {
          previous.or(Some(Wakeup::Interactive))
        }
        Self::Seat | Self::Stop | Self::Connectors | Self::InputChanges | Self::External => {
          Some(Wakeup::General)
        }
      },
    })
  }
}

struct Ready {
  wakeup: Wakeup,
  render: Readiness,
  session: Readiness,
  stop: Readiness,
  output: Readiness,
  connectors: Readiness,
  hotplug: Conditions,
  input: Vec<Conditions>,
}

impl Ready {
  fn collect(reports: impl Iterator<Item = (Watch, Conditions)>) -> Result<Self, Never> {
    let mut wakeup = None;
    let mut ready = Self {
      wakeup: Wakeup::General,
      render: Readiness::Idle,
      session: Readiness::Idle,
      stop: Readiness::Idle,
      output: Readiness::Idle,
      connectors: Readiness::Idle,
      hotplug: Conditions::EMPTY,
      input: Vec::new(),
    };

    for (role, flags) in reports {
      let Ok(next) = role.wake(flags, wakeup);
      wakeup = next;

      match role {
        Watch::Seat => ready.session = Readiness::from(flags),
        Watch::Stop => ready.stop = Readiness::from(flags),
        Watch::Scanout => {
          ready.output = {
            let Ok(readiness) = Self::collect_for_scanout(&ready, flags);
            readiness
          }
        }
        Watch::Connectors => ready.connectors = Readiness::from(flags),
        Watch::InputChanges => ready.hotplug = flags,
        Watch::InputDevice => ready.input.push(flags),
        Watch::Render => ready.render = Readiness::from(flags),
        Watch::Wayland | Watch::External => {}
      }
    }

    ready.wakeup = match wakeup {
      Some(active) => active,
      None if ready.render == Readiness::Readable => Wakeup::RenderOnly,
      None => Wakeup::General,
    };
    Ok(ready)
  }

  fn collect_for_scanout(ready: &Ready, flags: Conditions) -> Result<Readiness, Never> {
    Ok(match (ready.output, Readiness::from(flags)) {
      (Readiness::Failed, _) | (_, Readiness::Failed) => Readiness::Failed,
      (Readiness::Readable, _) | (_, Readiness::Readable) => Readiness::Readable,
      _ => Readiness::Idle,
    })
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
  fn a_worker_wake_skips_dispatch_only_when_no_other_source_is_ready() {
    let render = (Watch::Render, Conditions::READABLE);
    let Ok(only) = Ready::collect([render].into_iter());
    assert_eq!(only.wakeup, Wakeup::RenderOnly);
    for (role, expected) in [
      (Watch::Seat, Wakeup::General),
      (Watch::Stop, Wakeup::General),
      (Watch::External, Wakeup::General),
      (Watch::InputDevice, Wakeup::Interactive),
      (Watch::Wayland, Wakeup::Interactive),
      (Watch::Scanout, Wakeup::Interactive),
    ] {
      let event = (role, Conditions::READABLE);
      for events in [[render, event], [event, render]] {
        let Ok(mixed) = Ready::collect(events.into_iter());
        assert_eq!(mixed.wakeup, expected);
        assert_eq!(mixed.render, Readiness::Readable);
      }
    }
  }

  #[test]
  fn pure_frame_work_skips_management_and_mixed_wakes_preserve_it() {
    let Ok(timeout) = Ready::collect(std::iter::empty());
    assert_eq!(timeout.wakeup, Wakeup::General);

    for role in [Watch::InputDevice, Watch::Scanout, Watch::Wayland] {
      let input = (role, Conditions::READABLE);
      let Ok(only) = Ready::collect([input, (Watch::External, Conditions::EMPTY)].into_iter());
      assert_eq!(only.wakeup, Wakeup::Interactive);
      let Ok(failed) = Ready::collect([(role, Conditions::FAILED)].into_iter());
      assert_eq!(failed.wakeup, Wakeup::General);

      for other in [
        Watch::External,
        Watch::InputChanges,
        Watch::Seat,
        Watch::Stop,
        Watch::Connectors,
      ] {
        let control = (other, Conditions::READABLE);

        for reports in [[control, input], [input, control]] {
          let Ok(mixed) = Ready::collect(reports.into_iter());
          assert_eq!(mixed.wakeup, Wakeup::General);
        }
      }
    }
  }

  #[test]
  fn missing_optional_descriptors_do_not_shift_device_events() {
    let Ok(ready) = Ready::collect(
      [
        (Watch::Seat, Conditions::EMPTY),
        (Watch::Stop, Conditions::EMPTY),
        (Watch::Scanout, Conditions::READABLE | Conditions::FAILED),
        (Watch::Scanout, Conditions::EMPTY),
        (Watch::InputChanges, Conditions::READABLE),
        (Watch::InputDevice, Conditions::EMPTY),
        (Watch::InputDevice, Conditions::READABLE),
        (Watch::External, Conditions::READABLE),
      ]
      .into_iter(),
    );

    assert_eq!(ready.output, Readiness::Failed);
    assert_eq!(ready.connectors, Readiness::Idle);
    assert_eq!(ready.hotplug, Conditions::READABLE);
    assert_eq!(ready.input, [Conditions::EMPTY, Conditions::READABLE]);
  }
}
