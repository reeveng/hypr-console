//! Console's drawing-surface API.

pub use console_wayland::memory;
pub use console_wayland::surface::{
  Activation, Anchor, Closed, Composition, Damage, DmaBufView, Drawing, Hover, InputContent,
  KeyPress, KeyPressKind, Keyboard, KeyboardEvent, KeyboardFocus, Keysym, LayerSupport, Lock,
  Margin, Part, PhysicalKeyPress, PointerCursor, PointerEvent, RepaintHover, Room, Scale,
  ShortcutPress, Surface, SurfaceError, Surrounding, TextInputChange, TextInputState, Under,
  Unlocked, Visible, Wanted, Window, WindowCloseRequest, fingers, layer_focus, on_the_device,
  retained, scale, standing,
};
pub use console_wayland::waiting::Activity;
pub use console_wayland::{Connections, Effect, LocalWayland};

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
      let Ok(scale) = surface.scale();
      let Ok(device) = scale.device(logical);
      let matching = cache.as_ref().filter(|saved| {
        saved.logical == logical && saved.key == key && saved.pixels.size() == Ok(device)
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
      let shown = surface.perform(Surface::present_prepared(&saved.pixels))?;

      match shown {
        Visible::Yes => Ok(()),
        Visible::NotYet => surface.perform(Surface::redraw(|target, size, _scale| {
          paint(target, size, logical)
        })),
      }
    }
  }
}
