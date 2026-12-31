//! DRM signal negotiation. These changes are optional and independent of
//! one another. Keep the known-good SDR buffers until the kernel has accepted
//! the complete HDR property and framebuffer change in a single transaction.
//! Normal scanout teardown restores the CRTC and its previous framebuffer.

use super::{Card, Frame, Head, Power, hdr};
use console_core_iteration::reject::*;
use console_core_never::Never;
use drm::control::{
  AtomicCommitFlags, Device, RawResourceHandle, ResourceHandle,
  atomic::AtomicModeReq,
  property::{self, ValueType},
};
use std::cmp::Ordering;
use std::io;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum AdaptiveSync {
  #[default]
  Default,
  On,
  Off,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DynamicRange {
  #[default]
  Sdr,
  Hdr10,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Signal {
  pub adaptive_sync: AdaptiveSync,
  pub range: DynamicRange,
}

#[derive(Default)]
pub(super) struct Applied {
  sync: Option<(AdaptiveSync, AtomicModeReq)>,
  pub(super) color: AppliedColor,
}

#[derive(Default)]
pub(super) enum AppliedColor {
  #[default]
  Sdr,
  Hdr10 {
    restore: AtomicModeReq,
    tables: hdr::Tables,
  },
}

struct Property {
  info: property::Info,
  value: u64,
}

pub(super) fn plane_value(
  card: &Card,
  plane: drm::control::plane::Handle,
  name: &str,
) -> io::Result<u64> {
  Ok(read(card, plane, name)?.value)
}

fn read(card: &Card, object: impl ResourceHandle, name: &str) -> io::Result<Property> {
  let properties = card.get_properties(object)?;

  for (&handle, &value) in properties.iter() {
    let info = card.get_property(handle)?;

    match info.name().to_bytes().cmp(name.as_bytes()) {
      Ordering::Equal => return Ok(Property { info, value }),
      Ordering::Less | Ordering::Greater => {}
    }
  }

  Err(io::Error::new(
    io::ErrorKind::Unsupported,
    format!("no {name} property"),
  ))
}

#[derive(Default)]
struct Change {
  apply: AtomicModeReq,
  restore: AtomicModeReq,
}

impl Change {
  fn set(
    &mut self,
    object: impl ResourceHandle,
    property: Property,
    value: u64,
  ) -> Result<(), Never> {
    let handle = Into::<RawResourceHandle>::into(object);
    self
      .apply
      .add_raw_property(handle, property.info.handle(), value);
    self
      .restore
      .add_raw_property(handle, property.info.handle(), property.value);

    Ok(())
  }

  fn commit(self, card: &Card) -> io::Result<AtomicModeReq> {
    let mut device = card;

    self.commit_with(&mut device, |display, flags, request| {
      display.atomic_commit(flags, request)
    })
  }

  fn commit_with<Dependency>(
    self,
    dependency: &mut Dependency,
    commit: impl Fn(&mut Dependency, AtomicCommitFlags, AtomicModeReq) -> io::Result<()>,
  ) -> io::Result<AtomicModeReq> {
    let flags = AtomicCommitFlags::ALLOW_MODESET;
    commit(
      dependency,
      flags | AtomicCommitFlags::TEST_ONLY,
      self.apply.clone(),
    )?;
    commit(dependency, flags, self.apply)?;

    Ok(self.restore)
  }
}

impl Applied {
  pub fn adaptive_sync(&self) -> Result<AdaptiveSync, Never> {
    Ok(
      self
        .sync
        .as_ref()
        .map_or(AdaptiveSync::Default, |(mode, _)| *mode),
    )
  }

  pub fn restore(&mut self, card: &Card) -> Result<(), Never> {
    let sync = self.sync.take().map(|(_, previous)| previous);
    let color = match std::mem::take(&mut self.color) {
      AppliedColor::Sdr => None,
      AppliedColor::Hdr10 { restore, .. } => Some(restore),
    };

    for previous in [sync, color].into_iter().flatten() {
      match card.atomic_commit(AtomicCommitFlags::ALLOW_MODESET, previous) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("could not restore previous display properties: {fault}")
        }
      }
    }

    Ok(())
  }
}

impl Head {
  pub(super) fn configure_signal(&mut self, card: &Card, signal: Signal) -> Result<(), Never> {
    match (signal, self.power) {
      (
        Signal {
          adaptive_sync: AdaptiveSync::Default,
          range: DynamicRange::Sdr,
        },
        _,
      )
      | (_, Power::Off) => return Ok(()),
      (_, Power::On) => {}
    }

    let port = format!("{}-{}", self.output.interface, self.output.number);

    match drm::Device::set_client_capability(card, drm::ClientCapability::Atomic, true) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("{port}: atomic display properties unavailable: {fault}");
        return Ok(());
      }
    }

    self.configure_signal_range(card, signal, port)
  }

  fn configure_signal_range(
    &mut self,
    card: &Card,
    signal: Signal,
    port: String,
  ) -> Result<(), Never> {
    match signal.range {
      DynamicRange::Sdr => {}
      DynamicRange::Hdr10 => match self.enable_hdr(card) {
        Ok(()) => console_core_logging::info!("{port}: HDR10 scanout enabled"),
        Err(fault) => console_core_logging::warn!("{port}: retaining SDR scanout: {fault}"),
      },
    }

    self.configure_signal_with_port(card, signal, port)
  }

  fn configure_signal_with_port(
    &mut self,
    card: &Card,
    signal: Signal,
    port: std::string::String,
  ) -> Result<(), Never> {
    match signal.adaptive_sync {
      AdaptiveSync::Default => {}
      mode @ (AdaptiveSync::On | AdaptiveSync::Off) => match self.adaptive_sync(card, mode) {
        Ok(restore) => {
          self.signal.sync = Some((mode, restore));
          console_core_logging::info!("{port}: applied adaptive sync preference");
        }
        Err(fault) => {
          console_core_logging::warn!("{port}: adaptive sync request rejected: {fault}")
        }
      },
    }

    Ok(())
  }

  fn adaptive_sync(&self, card: &Card, mode: AdaptiveSync) -> io::Result<AtomicModeReq> {
    let mut change = Change::default();
    let enabled = self.adaptive_sync_enabled(card, mode)?;

    let property = read(card, self.controller, "VRR_ENABLED")?;
    let Ok(()) = change.set(self.controller, property, enabled);

    change.commit(card)
  }

  fn adaptive_sync_enabled(&self, card: &Card, mode: AdaptiveSync) -> io::Result<u64> {
    Ok(match mode {
      AdaptiveSync::Default | AdaptiveSync::Off => 0,
      AdaptiveSync::On => {
        let advertised = read(card, self.output.connector.0, "vrr_capable")?;

        match advertised.value {
          0 => {
            return Err(io::Error::other(
              "display does not advertise variable refresh",
            ));
          }
          1.. => 1,
        }
      }
    })
  }

  fn enable_hdr(&mut self, card: &Card) -> io::Result<()> {
    let mut change = Change::default();
    let connector = self.output.connector.0;
    let metadata = Self::enable_hdr_metadata(card, connector)?;

    let space = Self::enable_hdr_space(card, connector, &metadata)?;
    let bt2020 = Self::enable_hdr_bt(&space)?;
    let depth = Self::enable_hdr_depth(card, connector)?;

    let Ok(()) = change.set(connector, depth, 10);
    let Ok(()) = change.set(connector, space, bt2020);

    let mut active = None;

    let plane_handles = card.plane_handles()?;

    for handle in plane_handles {
      let plane = card.get_plane(handle)?;

      let primary = plane
        .crtc()
        .zip(plane.framebuffer())
        .reject(|(controller, framebuffer)| {
          (&(*controller), &(*framebuffer)) != (&self.controller, &self.first.framebuffer)
        })
        .map(|_| handle);

      match primary {
        Some(assigned) => {
          active = Some(assigned);
          break;
        }
        None => {}
      }
    }

    let plane = active.ok_or_else(|| io::Error::other("no current primary plane"))?;
    let fb = read(card, plane, "FB_ID")?;
    let tables = hdr::Tables::new()?;
    let Ok(size) = self.output.size();
    let (first, second) = Self::enable_hdr_open_format(card, size)?;
    let applied = (|| {
      let Ok(packet) = hdr::metadata();
      let blob = card.create_property_blob(&packet)?;
      let id = u64::from(blob);
      let Ok(()) = change.set(connector, metadata, id);
      change.apply.add_raw_property(
        RawResourceHandle::from(plane),
        fb.info.handle(),
        u64::from(u32::from(first.framebuffer)),
      );
      let result = change.commit(card);

      match card.destroy_property_blob(id) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::debug!("could not release HDR metadata reference: {fault}")
        }
      }

      result
    })();

    match applied {
      Ok(restore) => {
        self.signal.color = AppliedColor::Hdr10 { restore, tables };
        let Ok(()) = std::mem::replace(&mut self.first, first).release(card);
        let Ok(()) = std::mem::replace(&mut self.second, second).release(card);
        Ok(())
      }
      Err(fault) => {
        let Ok(()) = first.release(card);
        let Ok(()) = second.release(card);
        Err(fault)
      }
    }
  }

  fn enable_hdr_metadata(
    card: &Card,
    connector: drm::control::connector::Handle,
  ) -> io::Result<Property> {
    let edid = read(card, connector, "EDID")?;
    let data = card.get_property_blob(edid.value)?;

    let Ok(supported) = hdr::supported(&data);

    match supported {
      DynamicRange::Sdr => {
        return Err(io::Error::other(
          "display does not advertise PQ and BT.2020 RGB",
        ));
      }
      DynamicRange::Hdr10 => {}
    }

    read(card, connector, "HDR_OUTPUT_METADATA")
  }

  fn enable_hdr_space(
    card: &Card,
    connector: drm::control::connector::Handle,
    metadata: &Property,
  ) -> io::Result<Property> {
    match metadata.value {
      0 => {}
      1.. => return Err(io::Error::other("another HDR metadata blob is active")),
    }

    read(card, connector, "Colorspace")
  }

  fn enable_hdr_bt(space: &Property) -> io::Result<u64> {
    match space.info.value_type() {
      ValueType::Enum(values) => values
        .values()
        .1
        .iter()
        .find(|value| value.name().to_bytes() == b"BT2020_RGB")
        .map(|value| value.value()),
      ValueType::Unknown
      | ValueType::Boolean
      | ValueType::UnsignedRange(_, _)
      | ValueType::SignedRange(_, _)
      | ValueType::Bitmask
      | ValueType::Blob
      | ValueType::Object
      | ValueType::CRTC
      | ValueType::Connector
      | ValueType::Encoder
      | ValueType::Framebuffer
      | ValueType::Plane
      | ValueType::Property => None,
    }
    .ok_or_else(|| io::Error::other("BT.2020 RGB unavailable on this connector"))
  }

  fn enable_hdr_depth(
    card: &Card,
    connector: drm::control::connector::Handle,
  ) -> io::Result<Property> {
    let depth = read(card, connector, "max bpc")?;

    match depth.info.value_type() {
      ValueType::UnsignedRange(0..=10, 10..) => {}
      ValueType::Unknown
      | ValueType::Boolean
      | ValueType::UnsignedRange(_, _)
      | ValueType::SignedRange(_, _)
      | ValueType::Enum(_)
      | ValueType::Bitmask
      | ValueType::Blob
      | ValueType::Object
      | ValueType::CRTC
      | ValueType::Connector
      | ValueType::Encoder
      | ValueType::Framebuffer
      | ValueType::Plane
      | ValueType::Property => {
        return Err(io::Error::other("10-bit output unavailable"));
      }
    }

    Ok(depth)
  }

  fn enable_hdr_open_format(
    card: &Card,
    size: console_core_geometry::Size<u32>,
  ) -> io::Result<(Frame, Frame)> {
    let first = Frame::open_format(card, size, DynamicRange::Hdr10)?;
    let second = match Frame::open_format(card, size, DynamicRange::Hdr10) {
      Ok(frame) => frame,
      Err(fault) => {
        let Ok(()) = first.release(card);
        return Err(fault);
      }
    };
    Ok((first, second))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_failed_driver_test_never_attempts_the_live_change() {
    let mut calls = Vec::new();
    let result = Change::default().commit_with(&mut calls, |observed, flags, _| {
      observed.push(flags);
      Err(io::Error::other("unsupported combination"))
    });

    assert!(matches!(
      result.map_err(|fault| fault.kind()),
      Err(io::ErrorKind::Other)
    ));
    assert_eq!(
      calls,
      [AtomicCommitFlags::ALLOW_MODESET | AtomicCommitFlags::TEST_ONLY]
    );
  }

  #[test]
  fn rejects_a_live_failure_after_a_successful_probe() {
    let mut calls = Vec::new();
    let result = Change::default().commit_with(&mut calls, |observed, flags, _| {
      observed.push(flags);

      match flags.intersection(AtomicCommitFlags::TEST_ONLY) {
        AtomicCommitFlags::TEST_ONLY => Ok(()),
        _live => Err(io::Error::other("monitor detached")),
      }
    });

    assert!(matches!(
      result.map_err(|fault| fault.kind()),
      Err(io::ErrorKind::Other)
    ));
    assert_eq!(
      calls,
      [
        AtomicCommitFlags::ALLOW_MODESET | AtomicCommitFlags::TEST_ONLY,
        AtomicCommitFlags::ALLOW_MODESET,
      ]
    );
  }
}
