//! Console's drawing-surface API.

use console_core_iteration::reject::*;

pub use console_operating_system::Effect;
pub use console_operating_system::wayland::memory;
pub use console_operating_system::wayland::surface::{
  Activation, Anchor, Closed, Composition, Damage, DmaBufView, Drawing, Hover, InputContent,
  KeyPress, KeyPressKind, Keyboard, KeyboardEvent, KeyboardFocus, Keysym, LayerSupport,
  LocalSurfaces, Lock, Margin, Part, PhysicalKeyPress, PointerCursor, PointerEvent, RepaintHover,
  Room, Scale, ShortcutPress, Surface, SurfaceError, SurfaceProvider, Surrounding,
  TextInputChange, TextInputState, Under, Unlocked, Visible, Wanted, Window, WindowCloseRequest,
  fingers, layer_focus, on_the_device, retained, scale, standing,
};
pub use console_operating_system::wayland::waiting::Activity;

use console_core_geometry::Size;
use console_core_never::Never;

#[doc = "Keep one immutable frame across showings. The key covers every input except geometry."]
pub struct CachedFrame<Key> {
  key: Key,
  logical: Size<u32>,
  pixels: standing::PreparedFrame,
}

impl<Key: PartialEq> CachedFrame<Key> {
  #[must_use = "this effect does nothing until it is run"]
  pub fn draw(
    cache: &mut Option<Self>,
    key: Key,
    paint: impl Fn(&mut [u8], Size<u32>, Size<u32>) -> Result<(), Never>,
  ) -> impl Effect<(), SurfaceError, Surface> {
    move |surface: &mut Surface| {
      let logical = match surface.logical() {
        Ok(Some(size)) => size,
        Ok(None) => return Ok(()),
      };
      Self::draw_at(cache, key, surface, logical, paint)
    }
  }

  fn draw_at(
    cache: &mut Option<Self>,
    key: Key,
    surface: &mut Surface,
    logical: Size<u32>,
    paint: impl Fn(&mut [u8], Size<u32>, Size<u32>) -> Result<(), Never>,
  ) -> Result<(), SurfaceError> {
    let Ok(scale) = surface.scale();
    let Ok(device) = scale.device(logical);
    let matching = cache.as_ref().reject(|saved| {
      (&saved.logical, &saved.key, saved.pixels.size()) != (&logical, &key, Ok(device))
    });
    let saved = match matching {
      Some(saved) => saved,
      None => {
        *cache = None;
        let pixels =
          standing::PreparedFrame::paint(device, |target| paint(target, device, logical))
            .map_err(SurfaceError::Memory)?;
        cache.insert(Self {
          key,
          logical,
          pixels,
        })
      }
    };
    saved.present(surface, paint)
  }

  fn present(
    &self,
    surface: &mut Surface,
    paint: impl Fn(&mut [u8], Size<u32>, Size<u32>) -> Result<(), Never>,
  ) -> Result<(), SurfaceError> {
    let shown = surface.perform(Surface::present_prepared(&self.pixels))?;

    match shown {
      Visible::Yes => Ok(()),
      Visible::NotYet => surface.perform(Surface::redraw(|target, size, _scale| {
        paint(target, size, self.logical)
      })),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{Effect, Surface, SurfaceError, SurfaceProvider};

  struct Unavailable;

  impl SurfaceProvider for Unavailable {
    fn open_surface(&mut self) -> Result<Surface, SurfaceError> {
      Err(SurfaceError::Hung)
    }
  }

  #[test]
  fn opening_uses_the_supplied_surface_provider() {
    let opened = Surface::connect().run(&mut Unavailable);
    assert!(matches!(opened, Err(SurfaceError::Hung)));
  }
}
