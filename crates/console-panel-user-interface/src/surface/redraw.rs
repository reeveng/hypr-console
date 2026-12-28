//! Decide how much of the panel to rebuild before touching the compositor.
//! A marker is valid only on the scene that produced it. A changed palette
//! invalidates that scene. An idle turn never consults the palette provider.

use super::{Dirty, RepaintHover, theme};
use console_core_color::palette::PaletteError;
use console_core_effect::portable::Effect;
use console_core_never::Never;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Redraw {
  Idle,
  Marker(u32),
  Rebuild,
}

impl Redraw {
  pub(super) fn requested(
    dirty: Dirty,
    hover: Option<RepaintHover>,
    marker: Option<u32>,
  ) -> Result<Self, Never> {
    Ok(match (dirty, hover, marker) {
      (Dirty::No, None, _) => Self::Idle,
      (Dirty::No, Some(RepaintHover), Some(start)) => Self::Marker(start),
      (Dirty::Yes, _, _) | (Dirty::No, Some(RepaintHover), None) => Self::Rebuild,
    })
  }

  pub(super) fn resolve<Dependency: theme::Sources>(
    self,
    palette: &mut theme::Snapshot,
  ) -> impl Effect<Self, PaletteError, Dependency> {
    move |sources: &mut Dependency| {
      match self {
        Self::Idle => return Ok(Self::Idle),
        Self::Marker(_) | Self::Rebuild => {}
      }

      let changed = palette.changed().run(sources)?;

      match changed {
        Some(next) => {
          *palette = next;
          Ok(Self::Rebuild)
        }
        None => Ok(self),
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  use console_core_color::palette::{Appearance, ThemeSettings, WearingError};

  #[derive(Default)]
  struct Settings {
    saved: Option<ThemeSettings>,
    reads: u32,
  }

  impl theme::Sources for Settings {
    fn installed(&mut self, _: theme::Installation) -> Result<Option<String>, WearingError> {
      Ok(None)
    }

    fn configured(&mut self) -> Result<Option<ThemeSettings>, Never> {
      use console_core_arithmetic::WithinLimitsAdd;
      self.reads = self.reads.within_limits_add(1);
      Ok(self.saved.clone())
    }

    fn save(&mut self, settings: &ThemeSettings) -> std::io::Result<()> {
      self.saved = Some(settings.clone());
      Ok(())
    }

    fn desktop(&mut self) -> Result<Appearance, Never> {
      Ok(Appearance::default())
    }
  }

  #[test]
  fn a_palette_change_promotes_marker_work_once_and_idle_turns_do_no_io()
  -> Result<(), PaletteError> {
    let mut sources = Settings::default();
    let mut snapshot = theme::Snapshot::load().run(&mut sources)?;
    sources.saved = Some(ThemeSettings::default());
    let idle = Redraw::Idle.resolve(&mut snapshot).run(&mut sources)?;
    assert_eq!((idle, sources.reads), (Redraw::Idle, 1));
    let marker = Redraw::Marker(3);
    let first = marker.resolve(&mut snapshot).run(&mut sources)?;
    assert_eq!((first, sources.reads), (Redraw::Rebuild, 2));
    let second = marker.resolve(&mut snapshot).run(&mut sources)?;
    assert_eq!((second, sources.reads), (marker, 3));
    Ok(())
  }

  #[test]
  fn only_hover_on_a_retained_scene_can_repaint_a_marker() {
    let hover = Some(RepaintHover);

    for marker in [None, Some(0), Some(u32::MAX)] {
      let feedback = marker.map_or(Redraw::Rebuild, Redraw::Marker);

      for (dirty, moved, expected) in [
        (Dirty::No, None, Redraw::Idle),
        (Dirty::No, hover, feedback),
        (Dirty::Yes, None, Redraw::Rebuild),
        (Dirty::Yes, hover, Redraw::Rebuild),
      ] {
        assert_eq!(Redraw::requested(dirty, moved, marker), Ok(expected));
      }
    }
  }
}
