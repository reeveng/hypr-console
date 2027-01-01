//! One seat owns all requested DRM cards. Connector handles, page-flip
//! sequence numbers and completion events are local to the originating card.
//! Each connector can submit and complete independently.

use super::{HardwareSettings, ModePreferences, Power, ScanoutScene, drm_power, mode_rank};
use console_compositor_wayland_buffers::graphics::scanout::Lease;
use console_core_computer_concepts::Equality;
use console_core_effect_hosted::LiveClock;
use console_core_geometry::Size;
use console_core_never::Never;
use console_operating_system::Effect;
use console_operating_system::descriptor_wait::LocalPolling;
use console_operating_system::kms::{self, PresentationClock, Scanout, Session, Submission};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

type Card = Option<u8>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Connector {
  pub card: Card,
  pub local: kms::Connector,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ConnectedOutput {
  pub connector: Connector,
  pub physical: kms::ConnectedOutput,
}

impl ConnectedOutput {
  fn new(card: Card, physical: kms::ConnectedOutput) -> Result<Self, Never> {
    Ok(Self {
      connector: Connector {
        card,
        local: physical.connector,
      },
      physical,
    })
  }
}

pub(super) struct Presented {
  pub clock: PresentationClock,
  pub port: Connector,
  pub stamp: kms::PresentedOutput,
}

pub(super) struct Cards {
  pub graphics: Option<super::graphics::Graphics>,
  pub devices: BTreeMap<Card, Scanout>,
  submitted: Vec<(Connector, Lease)>,
  visible: Vec<(Connector, Lease)>,
  power: kms::Power,
  pub secondary_cards: SecondaryCards,
  pub signals: SignalSetup,
}

pub(super) enum SignalSetup {
  Ready,
  DeferredUntilWake,
}

pub(super) enum SecondaryCards {
  Available,
  Absent,
}

fn name(card: Card, connector: &str) -> Result<String, Never> {
  Ok(match card {
    None => connector.to_owned(),
    Some(index) => format!("card{index}:{connector}"),
  })
}

impl Cards {
  pub fn open(
    session: &Session,
    primary: &Path,
    hardware: &HardwareSettings,
    preferences: &ModePreferences,
    power: Power,
  ) -> io::Result<Self> {
    let Ok(device_power) = drm_power(power);
    let open = |path: &Path, card| {
      Scanout::open_with_signals(
        session,
        path,
        device_power,
        |connector, size, refresh| {
          let Ok(output_name) = name(card, connector);
          let Ok(rank) = mode_rank(preferences, &output_name, size, refresh);
          rank
        },
        |connector| {
          use console_core_display_modes::{DynamicRange, SignalSettings, SyncMode};
          let Ok(output_name) = name(card, connector);
          let signal = match hardware.signals.get(&output_name) {
            Some(requested) => *requested,
            None => SignalSettings {
              adaptive_sync: SyncMode::Default,
              hdr: DynamicRange::Sdr,
            },
          };
          kms::Signal {
            adaptive_sync: match signal.adaptive_sync {
              SyncMode::Default => kms::AdaptiveSync::Default,
              SyncMode::On => kms::AdaptiveSync::On,
              SyncMode::Off => kms::AdaptiveSync::Off,
            },
            range: match signal.hdr {
              DynamicRange::Sdr => kms::DynamicRange::Sdr,
              DynamicRange::Hdr10 => kms::DynamicRange::Hdr10,
            },
          }
        },
      )
    };
    let primary_output = open(primary, None)?;

    let graphics = match super::graphics::Graphics::open(&primary_output) {
      Ok(queue) => queue,
      Err(fault) => {
        console_core_logging::debug!("compositor: display queue unavailable: {fault}");
        None
      }
    };
    let Ok(primary_node) = primary_output.node_number();
    let mut devices = BTreeMap::from([(None, primary_output)]);
    let mut secondary_cards = SecondaryCards::Available;

    for index in &hardware.additional_cards {
      let path = format!("/dev/dri/card{index}");

      match Equality::from(primary_node == u32::from(*index)) {
        Equality::Equal => continue,
        Equality::Unequal => {}
      }

      match open(Path::new(&path), Some(*index)) {
        Ok(device) => {
          let _previous = devices.insert(Some(*index), device);
        }
        Err(fault) => {
          secondary_cards = SecondaryCards::Absent;
          console_core_logging::warn!("compositor: could not activate secondary {path}: {fault}");
        }
      }
    }

    let signals = match (device_power, hardware.signals.is_empty()) {
      (kms::Power::Off, false) => SignalSetup::DeferredUntilWake,
      _ => SignalSetup::Ready,
    };
    Ok(Self {
      graphics,
      devices,
      submitted: Vec::new(),
      visible: Vec::new(),
      power: device_power,
      secondary_cards,
      signals,
    })
  }

  pub fn outputs(&self) -> Result<Vec<ConnectedOutput>, Never> {
    let mut outputs = Vec::new();

    for (&card, device) in &self.devices {
      let Ok(heads) = device.outputs();

      for head in heads {
        let Ok(output) = ConnectedOutput::new(card, head);
        outputs.push(output);
      }
    }

    Ok(outputs)
  }

  pub fn available_modes(&self, port: Connector) -> io::Result<Vec<(Size<u32>, u32)>> {
    let device = self
      .devices
      .get(&port.card)
      .ok_or_else(|| io::Error::other("missing DRM device"))?;
    device.available_modes(port.local)
  }

  pub fn probe_outputs_with_modes(
    &self,
    rank: impl Fn(&str, Size<u32>, u32) -> Option<u32>,
  ) -> io::Result<Vec<ConnectedOutput>> {
    let mut outputs = Vec::new();

    for (&card, device) in &self.devices {
      let heads = device.probe_outputs_with_modes(|connector, size, refresh| {
        let Ok(output_name) = name(card, connector);
        rank(&output_name, size, refresh)
      })?;

      for head in heads {
        let Ok(output) = ConnectedOutput::new(card, head);
        outputs.push(output);
      }
    }

    Ok(outputs)
  }

  pub fn presentation_clock(&self) -> Result<PresentationClock, Never> {
    for device in self.devices.values() {
      match device.presentation_clock() {
        Ok(PresentationClock::Unverified) => return Ok(PresentationClock::Unverified),
        Ok(PresentationClock::Monotonic) => {}
      }
    }

    Ok(PresentationClock::Monotonic)
  }

  pub fn power(&self) -> Result<kms::Power, Never> {
    for device in self.devices.values() {
      let Ok(power) = device.power();

      match power {
        kms::Power::On => return Ok(kms::Power::On),
        kms::Power::Off => {}
      }
    }

    Ok(kms::Power::Off)
  }

  pub fn set_power(&mut self, power: kms::Power, scene: &mut ScanoutScene<'_>) -> io::Result<()> {
    let mut changed = Vec::new();

    for (&card, device) in &mut self.devices {
      match switch_power(device, card, power, scene) {
        Ok(()) => changed.push((card, device)),
        Err(fault) => {
          let Ok(()) = restore_power(changed, self.power, scene);
          return Err(fault);
        }
      }
    }

    match power {
      kms::Power::Off => self.visible.clear(),
      kms::Power::On => {}
    }

    self.power = power;
    Ok(())
  }

  pub fn direct(&mut self, port: Connector, lease: Lease) -> io::Result<kms::SharedSubmission> {
    let device = self
      .devices
      .get_mut(&port.card)
      .ok_or_else(|| io::Error::other("missing DRM device"))?;
    let Ok(source) = lease.frame();
    let frame = source.ok_or_else(|| io::Error::other("lost DMA buffer"))?;
    let outcome = device.submit_shared(port.local, frame, &mut LocalPolling)?;

    match outcome {
      kms::SharedSubmission::Queued => self.submitted.push((port, lease)),
      kms::SharedSubmission::WaitingForDisplay
      | kms::SharedSubmission::WaitingForProducer
      | kms::SharedSubmission::Interrupted => {}
    }

    Ok(outcome)
  }

  pub fn submit(
    &mut self,
    port: Connector,
    scene: &mut ScanoutScene<'_>,
  ) -> io::Result<Submission> {
    let device = self
      .devices
      .get_mut(&port.card)
      .ok_or_else(|| io::Error::other("missing DRM device"))?;
    device.submit_output(port.local, scene, |frame, _, pixels, mode| {
      frame.paint(port, pixels, mode)
    })
  }

  pub fn presented(&mut self) -> io::Result<Vec<Presented>> {
    let mut events = Vec::new();
    self.collect(&mut events, Scanout::presented_outputs)?;
    Ok(events)
  }

  #[doc = "Deliver earlier completions even when a later card times out."]
  pub fn finish_pending(&mut self, events: &mut Vec<Presented>) -> io::Result<()> {
    self.collect(events, |device| {
      let Ok(clock) = LiveClock::started();
      device.finish_pending().run(&mut (clock, LocalPolling))
    })
  }

  fn collect(
    &mut self,
    events: &mut Vec<Presented>,
    mut read: impl FnMut(&mut Scanout) -> io::Result<Option<kms::Presented>>,
  ) -> io::Result<()> {
    for (&card, device) in &mut self.devices {
      let completed = read(device)?;
      let frame = match completed {
        Some(frame) => frame,
        None => continue,
      };

      for stamp in frame.outputs {
        let port = Connector {
          card,
          local: stamp.connector,
        };
        self.visible.retain(|(previous, _)| *previous != port);
        self.visible.extend(
          self
            .submitted
            .extract_if(.., |(pending, _)| *pending == port),
        );
        events.push(Presented {
          clock: frame.clock,
          port,
          stamp,
        });
      }
    }

    Ok(())
  }
}

fn restore_power(
  changed: Vec<(Card, &mut Scanout)>,
  power: kms::Power,
  scene: &mut ScanoutScene<'_>,
) -> Result<(), Never> {
  for (previous, device) in changed.into_iter().rev() {
    match switch_power(device, previous, power, scene) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("could not restore DRM power: {fault}"),
    }
  }

  Ok(())
}

fn switch_power(
  device: &mut Scanout,
  card: Card,
  power: kms::Power,
  scene: &mut ScanoutScene<'_>,
) -> io::Result<()> {
  device.set_power_with(power, scene, |frame, local, pixels, mode| {
    frame.paint(Connector { card, local }, pixels, mode)
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn connector_names_are_scoped_by_card() {
    let Ok(primary) = name(None, "DP-1");
    let Ok(secondary) = name(Some(2), "DP-1");

    assert_eq!(primary, "DP-1");
    assert_eq!(secondary, "card2:DP-1");
  }
}
