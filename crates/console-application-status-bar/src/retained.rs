//! Retained device pixels for pointer feedback and changes to the sound icon.

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_computer_concepts::Equality;
use std::io;

use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_panel_user_interface::ui::shapes::Shape;
use console_panel_user_interface::ui::painting::{Frame, onto, over};
use console_panel_user_interface::ui::surface::Part;
use console_panel_user_interface::ui::surface::retained::{Area, Geometry, Patch, Retained, Tile};

use crate::arrangement::Widget;
use crate::measuring::{compact, sized};
use crate::preferences::{Placement, Preferences};
use crate::reading::{Reading, StatusItem, Tone};
use crate::showing::{self, BarAction, Filling, Fitting, HitRegion, Rendered, Slot, Wearing};
use crate::state::BarState;
use console_panel_user_interface::settings::SettingsTab;

mod viewport;
pub use viewport::{AppletSlots, visible_state};

#[derive(Clone, Copy)]
pub struct Scene<'a> {
  pub held: &'a BarState,
  pub preferences: &'a Preferences,
  pub slots: &'a [(Widget, Slot)],
  pub wearing: Wearing,
  pub room: Size<u32>,
  pub fitting: Fitting,
  pub filling: Filling,
  pub focus: Option<BarAction>,
}

impl Scene<'_> {
  pub fn render(self) -> Result<Rendered, Never> {
    let Ok(layout) = self
      .held
      .configured_with(self.preferences, self.filling, self.slots);
    let Ok(mut bar) = sized(&layout, self.fitting);
    let placement = self.preferences.placement;

    let Ok(mut rendered) = match placement {
      Placement::Top | Placement::Bottom => showing::along_arranged(
        &mut bar,
        &self.wearing,
        self.room.width,
        placement,
        self.fitting,
      ),
      Placement::Left | Placement::Right => {
        let Ok(width) = self.fitting.sidebar_content_width(self.room.width);

        for group in [&mut bar.left, &mut bar.middle, &mut bar.right] {
          let Ok(()) = compact(group, self.fitting, width);
        }

        showing::sidebar_arranged(&mut bar, &self.wearing, self.room, placement, self.fitting)
      }
    };

    match self
      .focus
      .and_then(|action| rendered.touching.iter().find(|hit| hit.action == action))
    {
      Some(hit) => {
        let Ok(outline) = hit.panel.focus_outline(self.wearing.text);
        rendered.shapes.extend(outline.map(Shape::Line));
      }
      None => {}
    }

    Ok(rendered)
  }
}

pub fn pixels(drawn: &Rendered, device: Size<u32>) -> io::Result<Vec<u8>> {
  let mut pixels = frame_storage(device)?;
  paint_pixels(drawn, device, &mut pixels)?;

  Ok(pixels)
}

pub struct HoverFrame {
  frame: Frame,
  plain: Vec<u8>,
}

impl HoverFrame {
  pub fn new(drawn: &Rendered, device: Size<u32>) -> io::Result<Self> {
    let plain = pixels(drawn, device)?;

    Ok(Self {
      frame: Frame {
        device,
        points: drawn.room,
      },
      plain,
    })
  }

  pub fn show(
    &self,
    target: Option<HitRegion>,
    wearing: Wearing,
    retained: &mut Retained,
  ) -> io::Result<()> {
    let mut image = Vec::new();
    image
      .try_reserve_exact(self.plain.len().min(2_147_483_647))
      .map_err(io::Error::other)?;
    image.extend_from_slice(&self.plain);

    match target {
      Some(hit) => {
        let Ok(indicator) = hit.indicator(wearing);
        over(&mut image, self.frame, &indicator).map_err(io::Error::other)?;
      }
      None => {}
    }

    retained.replace(self.frame.device, image)
  }
}

fn frame_storage(device: Size<u32>) -> io::Result<Vec<u8>> {
  let bytes = u64::from(device.width)
    .within_limits_multiply(u64::from(device.height))
    .within_limits_multiply(4);

  match bytes {
    0..=2_147_483_647 => {}
    _ => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
  }

  let Ok(length) = index(bytes);
  let mut pixels = Vec::new();
  pixels
    .try_reserve_exact(length.min(2_147_483_647))
    .map_err(io::Error::other)?;
  pixels.resize(pixels.capacity().min(length), 0);

  Ok(pixels)
}

fn paint_pixels(drawn: &Rendered, device: Size<u32>, pixels: &mut [u8]) -> io::Result<()> {
  let frame = Frame {
    device,
    points: drawn.room,
  };

  onto(pixels, frame, &drawn.shapes).map_err(io::Error::other)
}

#[must_use]
fn sound(state: &BarState) -> Result<Option<&Reading>, Never> {
  Ok(
    state
      .readings
      .iter()
      .find_map(|(item, reading)| match item {
        StatusItem::Sound => Some(reading),
        StatusItem::Battery | StatusItem::Bluetooth | StatusItem::Network => None,
      }),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Volume {
  Unavailable,
  Silent,
  Low,
  Medium,
  High,
}

const ALL: [Volume; 5] = [
  Volume::Unavailable,
  Volume::Silent,
  Volume::Low,
  Volume::Medium,
  Volume::High,
];

impl Volume {
  pub fn reading(self) -> Result<Reading, Never> {
    let Ok((icon, tone)) = self.appearance();

    Reading::new(icon, tone)
  }

  #[must_use]
  fn appearance(self) -> Result<(&'static str, Tone), Never> {
    Ok(match self {
      Self::Unavailable => (crate::reading::SILENT, Tone::Plain),
      Self::Silent => (crate::reading::SILENT, Tone::Secondary),
      Self::Low => ("\u{f057f}", Tone::Plain),
      Self::Medium => ("\u{f0580}", Tone::Plain),
      Self::High => ("\u{f057e}", Tone::Plain),
    })
  }

  pub fn observed(state: &BarState) -> Result<Option<Self>, Never> {
    let Ok(observed) = sound(state);
    Ok(observed.and_then(|reading| {
      ALL.iter().copied().find(|volume| {
        let Ok((icon, tone)) = volume.appearance();

        (
          reading.beside.as_deref(),
          reading.icon.as_str(),
          reading.tone,
        ) == (None, icon, tone)
      })
    }))
  }
}

pub struct VolumeTiles {
  patches: Vec<VolumePixels>,
  placement: Option<Part>,
}

struct VolumePixels {
  volume: Volume,
  patch: Patch,
  tile: Option<Patch>,
}

enum Retention {
  Available,
  Fallback,
}

impl From<bool> for Retention {
  fn from(available: bool) -> Self {
    match available {
      true => Self::Available,
      false => Self::Fallback,
    }
  }
}

impl VolumeTiles {
  pub fn prepare(scene: Scene<'_>, device: Size<u32>) -> io::Result<Option<Self>> {
    let Ok(base_volume) = Volume::observed(scene.held);

    match Retention::from(base_volume.is_some()) {
      Retention::Available => {}
      Retention::Fallback => return Ok(None),
    }

    let Ok(baseline) = scene.render();
    let Ok(owning_slot) = sound_bounds(&baseline, device);
    let variants = variants(scene, &baseline, device, owning_slot)?;
    let geometry = Geometry {
      logical: baseline.room,
      device,
    };

    match variants {
      Some(ready) => Self::from_variants(ready, owning_slot, geometry),
      None => Ok(None),
    }
  }

  fn from_variants(
    Variants { painted, damage }: Variants,
    owning_slot: Option<Area>,
    geometry: Geometry,
  ) -> io::Result<Option<Self>> {
    let area = match damage {
      Some(area) => area,
      None => {
        return Ok(Some(Self {
          patches: Vec::new(),
          placement: None,
        }));
      }
    };

    match owning_slot {
      Some(bounds) => Self::fit(painted, geometry, area, bounds),
      None => Ok(None),
    }
  }

  fn fit(
    painted: Vec<(Volume, Patch)>,
    geometry: Geometry,
    area: Area,
    bounds: Area,
  ) -> io::Result<Option<Self>> {
    let Ok(combined) = bounds.union(area);

    match Retention::from(combined == bounds) {
      Retention::Available => Self::aligned_patches(painted, geometry, area, bounds),
      Retention::Fallback => Ok(None),
    }
  }

  fn aligned_patches(
    painted: Vec<(Volume, Patch)>,
    geometry: Geometry,
    area: Area,
    bounds: Area,
  ) -> io::Result<Option<Self>> {
    let Ok(aligned) = Tile::aligned(geometry, area, bounds);
    let mut patches = Vec::with_capacity(painted.len());

    for (volume, image) in painted {
      Self::prepare_image(area, aligned, &mut patches, volume, &image)?;
    }

    Ok(Some(Self {
      patches,
      placement: aligned.map(|tile| tile.part),
    }))
  }

  fn prepare_image(
    area: Area,
    aligned: Option<Tile>,
    patches: &mut Vec<VolumePixels>,
    volume: Volume,
    image: &Patch,
  ) -> io::Result<()> {
    let patch = image.crop(area)?;
    let tile = match aligned {
      Some(tile) => {
        let packed = image.crop(tile.area)?;
        Some(packed)
      }
      None => None,
    };
    patches.push(VolumePixels {
      volume,
      patch,
      tile,
    });
    Ok(())
  }

  pub fn update(&self, volume: Volume, retained: &mut Retained) -> io::Result<()> {
    let Ok(prepared) = self.pixels_for(volume);

    match prepared {
      Some(pixels) => retained.patch(&pixels.patch),
      None => Ok(()),
    }
  }

  pub fn tile(&self, volume: Volume) -> Result<Option<(Part, &Patch)>, Never> {
    let Ok(prepared) = self.pixels_for(volume);

    Ok(
      self
        .placement
        .zip(prepared.and_then(|pixels| pixels.tile.as_ref())),
    )
  }

  fn pixels_for(&self, volume: Volume) -> Result<Option<&VolumePixels>, Never> {
    Ok(self.patches.iter().find(|pixels| pixels.volume == volume))
  }
}

struct Variants {
  painted: Vec<(Volume, Patch)>,
  damage: Option<Area>,
}

fn variants(
  scene: Scene<'_>,
  baseline: &Rendered,
  device: Size<u32>,
  bounds: Option<Area>,
) -> io::Result<Option<Variants>> {
  let baseline_pixels = pixels(baseline, device)?;
  let scratch = frame_storage(device)?;
  let offset = scene
    .held
    .readings
    .iter()
    .enumerate()
    .find_map(|(position, (item, _))| match item {
      StatusItem::Sound => {
        let Ok(index) = fixed_index(position);
        Some(index)
      }
      StatusItem::Battery | StatusItem::Bluetooth | StatusItem::Network => None,
    })
    .ok_or(io::ErrorKind::InvalidData)?;
  let mut painter = VolumePainter {
    device,
    baseline_pixels,
    scratch,
    bounds,
    offset,
  };
  painter.paint(scene, baseline)
}

struct VolumePainter {
  device: Size<u32>,
  baseline_pixels: Vec<u8>,
  scratch: Vec<u8>,
  bounds: Option<Area>,
  offset: u64,
}

impl VolumePainter {
  fn paint(&mut self, scene: Scene<'_>, baseline: &Rendered) -> io::Result<Option<Variants>> {
    let mut variants = Variants {
      damage: None,
      painted: Vec::with_capacity(ALL.len()),
    };
    let mut held = scene.held.clone();

    for volume in ALL {
      let drawn = draw_volume(scene, &mut held, self.offset, volume)?;

      match Equality::from(baseline.touching == drawn.touching) {
        Equality::Equal => {}
        Equality::Unequal => return Ok(None),
      }

      self.record(&drawn, volume, &mut variants)?;
    }

    Ok(Some(variants))
  }

  fn record(
    &mut self,
    drawn: &Rendered,
    volume: Volume,
    variants: &mut Variants,
  ) -> io::Result<()> {
    paint_pixels(drawn, self.device, &mut self.scratch)?;
    let Ok(changed) = Area::between(self.device, &self.baseline_pixels, &self.scratch);
    let Ok(()) = variants_for_volume(&mut variants.damage, changed);

    match self.bounds {
      Some(area) => {
        let piece = Patch::extract(self.device, &self.scratch, area)?;
        variants.painted.push((volume, piece));
      }
      None => {}
    }

    Ok(())
  }
}

fn draw_volume(
  scene: Scene<'_>,
  held: &mut BarState,
  position: u64,
  volume: Volume,
) -> io::Result<Rendered> {
  let Ok(offset) = index(position);
  let Ok(reading) = volume.reading();
  let (_, current_reading) = held
    .readings
    .get_mut(offset)
    .ok_or(io::ErrorKind::InvalidData)?;
  *current_reading = reading;
  let Ok(drawn) = (Scene { held, ..scene }).render();
  Ok(drawn)
}

fn variants_for_volume(damage: &mut Option<Area>, changed: Option<Area>) -> Result<(), Never> {
  *damage = match (*damage, changed) {
    (Some(previous), Some(area)) => {
      let Ok(combined) = previous.union(area);
      Some(combined)
    }
    (previous, None) | (None, previous) => previous,
  };
  Ok(())
}

fn sound_bounds(baseline: &Rendered, device: Size<u32>) -> Result<Option<Area>, Never> {
  let hit = baseline
    .touching
    .iter()
    .find(|hit| hit.action == BarAction::Settings(SettingsTab::Sound));
  let panel = match hit {
    Some(sound) => sound.panel,
    None => return Ok(None),
  };
  let geometry = Geometry {
    logical: baseline.room,
    device,
  };

  geometry.area(Part {
    at: panel.at,
    size: panel.size,
  })
}
