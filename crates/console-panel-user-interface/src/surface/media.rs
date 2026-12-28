//! A moving picture can use the compositor layer only at its fitted size.
//! Replacing it clears the old layer before redirecting the frame producer.
//! An unchanged layer still needs removal when the producer retires a frame.

use super::{DmaBufSupport, Moving, Path, Surface};
use crate::frames::DeviceRetired;
use crate::page::Same;
use crate::zoom::Zoomed;
use console_core_effect::portable::Effect;
use console_core_never::Never;

trait Layers {
  fn clear(&mut self) -> Result<(), Never>;

  fn target(&mut self, path: Option<&Path>) -> Result<DeviceRetired, Never>;
}

impl Layers for Surface {
  fn clear(&mut self) -> Result<(), Never> {
    self.perform(Surface::clear_layer())
  }

  fn target(&mut self, path: Option<&Path>) -> Result<DeviceRetired, Never> {
    crate::frames::set_device_target(path)
  }
}

struct Transition<'a> {
  placement: Same,
  target: Option<&'a Path>,
}

impl<'a> Transition<'a> {
  fn plan(
    placement: Same,
    path: Option<&'a Path>,
    support: DmaBufSupport,
    zoomed: Option<&Path>,
  ) -> Result<Self, Never> {
    let target = match (support, path) {
      (DmaBufSupport::Unavailable, _) | (_, None) => None,
      (DmaBufSupport::Available, Some(candidate)) => {
        (Some(candidate) != zoomed).then_some(candidate)
      }
    };

    Ok(Self { placement, target })
  }

  #[must_use = "this effect does nothing until it is run"]
  fn apply<Provider: Layers>(self) -> impl Effect<(), Never, Provider> {
    move |layers: &mut Provider| {
      match self.placement {
        Same::No => {
          let Ok(()) = layers.clear();
        }
        Same::Yes => {}
      }

      let Ok(retired) = layers.target(self.target);

      match (self.placement, retired) {
        (Same::Yes, DeviceRetired::Yes) => layers.clear(),
        (Same::No, _) | (Same::Yes, DeviceRetired::No) => Ok(()),
      }
    }
  }
}

pub(super) fn synchronize(
  surface: &mut Surface,
  previous: Option<&Moving>,
  next: Option<&Moving>,
  zoom: Option<&(std::path::PathBuf, crate::zoom::Zoom)>,
) -> Result<(), Never> {
  let Ok(support) = surface.dma_buf_support();
  let zoomed = zoom.and_then(|(path, view)| {
    let Ok(scale) = view.zoomed();
    (scale == Zoomed::ZoomedIn).then_some(path.as_path())
  });
  let Ok(change) = Transition::plan(
    Same::from(previous == next),
    next.map(|moving| moving.of.as_path()),
    support,
    zoomed,
  );

  change.apply().run(surface)
}

#[cfg(test)]
mod tests {
  use super::*;

  struct Recorder {
    clears: u32,
    targets: Vec<Option<std::path::PathBuf>>,
    retired: DeviceRetired,
  }

  impl Layers for Recorder {
    fn clear(&mut self) -> Result<(), Never> {
      use console_core_arithmetic::WithinLimitsAdd;
      self.clears = self.clears.within_limits_add(1);
      Ok(())
    }

    fn target(&mut self, path: Option<&Path>) -> Result<DeviceRetired, Never> {
      self.targets.push(path.map(Path::to_path_buf));
      Ok(std::mem::replace(&mut self.retired, DeviceRetired::No))
    }
  }

  #[test]
  fn zoom_only_blocks_the_matching_source_and_missing_support_always_detaches() {
    let film = Path::new("film");
    let other = Path::new("other");

    for path in [None, Some(film)] {
      for (zoomed, expected) in [(None, path), (Some(film), None), (Some(other), path)] {
        let Ok(on) = Transition::plan(Same::Yes, path, DmaBufSupport::Available, zoomed);
        let Ok(off) = Transition::plan(Same::Yes, path, DmaBufSupport::Unavailable, zoomed);
        assert_eq!(on.target, expected);
        assert_eq!(off.target, None);
      }
    }
  }

  #[test]
  fn replacing_and_retiring_together_clears_the_layer_only_once() {
    for (placement, retired, expected) in [
      (Same::Yes, DeviceRetired::No, 0),
      (Same::Yes, DeviceRetired::Yes, 1),
      (Same::No, DeviceRetired::No, 1),
      (Same::No, DeviceRetired::Yes, 1),
    ] {
      let mut layers = Recorder {
        clears: 0,
        targets: Vec::new(),
        retired,
      };
      let target = Some(Path::new("film"));
      let change = Transition { placement, target }.apply();
      assert!(layers.targets.is_empty());
      let Ok(()) = change.run(&mut layers);
      assert_eq!(layers.clears, expected);
      assert_eq!(layers.targets, [target.map(Path::to_path_buf)]);
    }
  }
}
