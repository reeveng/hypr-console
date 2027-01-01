//! Wayland surfaces for drawing, receiving input, and locking the screen.

pub mod fingers;
pub mod layer_focus;
mod region;
pub mod retained;
pub mod standing;
mod text_input;

pub use crate::scale::{self, Scale};
pub use console_core_highlight::Activation;
pub use console_core_pointer::{Hover, RepaintHover};
pub use standing::{
  Anchor, Closed, Damage, DmaBufView, Drawing, KeyPress, KeyPressKind, Keyboard, KeyboardEvent,
  KeyboardFocus, Keysym, LayerSupport, LocalSurfaces, Lock, Margin, Part, PhysicalKeyPress,
  PointerCapture, PointerCursor, PointerEvent, PresentationFeedback, RelativePointerSupport,
  Room, SeatEvent, ShortcutPress, Surface, SurfaceError, SurfaceProvider, Under, Unlocked,
  Visible, Wanted, Window, WindowCloseRequest, on_the_device,
};
pub use text_input::{Composition, InputContent, Surrounding, TextInputChange, TextInputState};
