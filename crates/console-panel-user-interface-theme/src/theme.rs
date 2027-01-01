//! Palette roles for Console chrome and custom content.

use console_core_color::Oklch;
use console_core_color::palette::Wearing;
use console_core_never::Never;
pub use console_operating_system_palette::LocalPalette;
pub use console_device_palette::{
  Installation, Snapshot, Sources, bundled, current, current_settings, local_colors,
  save_settings, spent, spent_with, worn,
};

#[derive(Clone, Copy)]
pub struct Ink(fn(&Wearing) -> Oklch);

impl Ink {
  pub const TEXT: Self = Self(|colors| colors.text);
  pub const SECONDARY: Self = Self(|colors| colors.soft);
  pub const DISABLED: Self = Self(|colors| colors.edge);
  pub const ACCENT: Self = Self(|colors| colors.pink);
  pub const ERROR: Self = Self(|colors| colors.coral);
  pub const ON_ACCENT: Self = Self(|colors| colors.night);

  pub fn color(self, theme: &Wearing) -> Result<Oklch, Never> {
    Ok((self.0)(theme))
  }
}

pub enum Surface {
  Window,
  Content,
  Recessed,
  Tinted,
}

impl Surface {
  pub fn color(self, theme: &Wearing) -> Result<Oklch, Never> {
    Ok(match self {
      Self::Window => theme.panel,
      Self::Content => theme.ground,
      Self::Recessed => theme.night,
      Self::Tinted => theme.fill,
    })
  }
}
