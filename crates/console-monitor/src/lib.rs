//! Monitor identity, mode selection and per-connector signal preferences.
//! Changes retain automatic placement and any compatible mode preference when possible.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{collections::BTreeMap, string::String, vec::Vec};
pub mod output;
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{Float, toward_zero_u32};
use console_core_screen_orientation::Transform;
pub use output::{DisplayScale, ModePreference, OutputId};

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
#[allow(
  unknown_lints,
  reason = "the input rule checks serde before cfg_attr expands"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "the versioned event client limits the complete snapshot frame before deserializing this record"
)]
pub struct Monitor {
  pub named: String,
  pub size: Option<(i64, i64)>,
  pub scale: Option<f64>,
  pub refresh: Option<f64>,
  pub transform: Option<i64>,
}

impl Monitor {
  pub fn logical(&self) -> Result<Option<Size<u32>>, Never> {
    let ((wide, tall), scale) = match self.size.zip(self.scale) {
      Some(both) => both,
      None => return Ok(None),
    };

    let turned = match self.transform.map(Transform::of) {
      Some(Ok(transform)) => transform,
      Some(Err(_flipped_which_this_desktop_draws_none_of)) => return Ok(None),
      None => Transform::Normal,
    };
    let Ok(picture) = turned.picture_size(Size {
      width: wide,
      height: tall,
    });

    let Ok(wide_2) = picture.width.float();
    let Ok(tall_2) = picture.height.float();

    let Ok(across) = toward_zero_u32(wide_2 / scale.max(f64::EPSILON));
    let Ok(down) = toward_zero_u32(tall_2 / scale.max(f64::EPSILON));

    Ok(Some(Size {
      width: across,
      height: down,
    }))
  }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ConnectorLabel {
  pub secondary: Option<u8>,
  pub interface: &'static str,
  pub number: u32,
}

impl core::fmt::Display for ConnectorLabel {
  fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self.secondary {
      Some(card) => write!(formatter, "card{card}:")?,
      None => {}
    }

    write!(formatter, "{}-{}", self.interface, self.number)
  }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct HardwareSettings {
  pub additional_cards: Vec<u8>,
  pub mirrors: BTreeMap<String, String>,
  pub signals: BTreeMap<String, SignalSettings>,
}

impl HardwareSettings {
  #[doc = "Resolve currently connected mirror pairs so the sink remains usable while its source is disconnected."]
  pub fn mirror_links(
    &self,
    connected: &BTreeMap<String, OutputId>,
  ) -> Result<BTreeMap<OutputId, OutputId>, Never> {
    Ok(
      self
        .mirrors
        .iter()
        .filter_map(|(target, source)| {
          let sink = connected.get(target)?;
          let origin = connected.get(source)?;

          Some((*sink, *origin))
        })
        .collect(),
    )
  }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields, default))]
pub struct SignalSettings {
  pub adaptive_sync: SyncMode,
  pub hdr: DynamicRange,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum SyncMode {
  #[default]
  Default,
  Off,
  On,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum DynamicRange {
  #[default]
  Sdr,
  Hdr10,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct AvailableMode {
  pub width: u32,
  pub height: u32,
  pub refresh_millihertz: u32,
}

impl AvailableMode {
  pub fn size(self) -> Result<Size<u32>, Never> {
    Ok(Size {
      width: self.width,
      height: self.height,
    })
  }

  pub fn preference(self) -> Result<ModePreference, Never> {
    let Ok(size) = self.size();

    Ok(ModePreference {
      size,
      refresh_millihertz: Some(self.refresh_millihertz),
    })
  }

  pub fn include_in(self, modes: Option<&[Self]>) -> Result<Vec<Self>, Never> {
    let mut available = match modes {
      Some(configured) => configured.to_vec(),
      None => Vec::new(),
    };

    match Equality::from(available.contains(&self)) {
      Equality::Equal => {}
      Equality::Unequal => available.push(self),
    }

    Ok(available)
  }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct OutputSettings {
  pub hardware: HardwareSettings,
  pub default_scale: DisplayScale,
  pub per_output: BTreeMap<String, OutputPreference>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OutputPreference {
  pub scale: Option<DisplayScale>,
  pub transform: Transform,
  pub position: Option<Point<i32>>,
  pub mode: Option<ModePreference>,
}

impl Default for OutputPreference {
  fn default() -> Self {
    Self {
      scale: None,
      transform: Transform::Normal,
      position: None,
      mode: None,
    }
  }
}

impl OutputPreference {
  pub fn apply_change(
    &mut self,
    origin: Point<i32>,
    active: AvailableMode,
    change: &OutputChange<'_>,
  ) -> Result<(), Never> {
    self.scale = Some(change.scale);
    self.transform = change.transform;
    self.position = match Equality::from(origin == change.position) {
      Equality::Equal => self.position,
      Equality::Unequal => Some(change.position),
    };

    self.mode = match (Equality::from(active == change.mode), self.mode) {
      (Equality::Unequal, _) => {
        let Ok(requested) = change.mode.preference();
        Some(requested)
      }
      (Equality::Equal, Some(configured)) => {
        let Ok(size) = active.size();
        let Ok(distance) = configured.rank(size, active.refresh_millihertz);

        match distance.map(|_| configured) {
          Some(matching) => Some(matching),
          None => {
            let Ok(installed) = active.preference();
            Some(installed)
          }
        }
      }
      (Equality::Equal, None) => None,
    };

    Ok(())
  }
}

pub struct OutputChange<'connector> {
  pub output: OutputId,
  pub connector: &'connector str,
  pub mode: AvailableMode,
  pub position: Point<i32>,
  pub scale: DisplayScale,
  pub transform: Transform,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_missing_source_leaves_the_mirror_as_a_desktop() {
    let source = OutputId(1);
    let target = OutputId(2);
    let settings = HardwareSettings {
      mirrors: BTreeMap::from([(String::from("card2:DP-1"), String::from("eDP-1"))]),
      ..HardwareSettings::default()
    };
    let mut connected = BTreeMap::from([(String::from("card2:DP-1"), target)]);
    assert_eq!(settings.mirror_links(&connected), Ok(BTreeMap::new()));
    let _prior = connected.insert(String::from("eDP-1"), source);
    assert_eq!(
      settings.mirror_links(&connected),
      Ok(BTreeMap::from([(target, source)]))
    );
  }

  #[test]
  fn changing_rotation_preserves_automatic_placement_and_fractional_refresh() {
    let active = AvailableMode {
      width: 1920,
      height: 1080,
      refresh_millihertz: 59_940,
    };
    let Ok(size) = active.size();
    let preferred = ModePreference {
      size,
      refresh_millihertz: Some(60_000),
    };
    let mut preference = OutputPreference {
      mode: Some(preferred),
      ..OutputPreference::default()
    };
    let mut change = OutputChange {
      output: OutputId(2),
      connector: "DP-1",
      position: Point { x: 1920, y: 0 },
      scale: DisplayScale::default(),
      transform: Transform::Degrees90,
      mode: active,
    };
    let origin = change.position;
    let Ok(()) = preference.apply_change(origin, active, &change);
    assert_eq!(preference.position, None);
    assert_eq!(preference.mode, Some(preferred));
    assert_eq!(preference.transform, Transform::Degrees90);

    change.mode.refresh_millihertz = 144_000;
    change.position = Point { x: 0, y: 1200 };
    let Ok(()) = preference.apply_change(origin, active, &change);
    assert_eq!(preference.position, Some(change.position));
    assert_eq!(
      preference.mode.and_then(|mode| mode.refresh_millihertz),
      Some(144_000)
    );
  }
}
