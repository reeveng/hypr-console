//! Palette roles for Console chrome and custom content.

use console_core_color::Oklch;
use console_core_color::palette::Wearing;
use console_core_never::Never;
pub use console_operating_system_palette::LocalPalette;
pub use console_palette::{
  Installation, Snapshot, Sources, bundled, current, current_settings, local_colors,
  save_settings, spent, spent_with, worn,
};

pub enum Ink {
  Text,
  Secondary,
  Disabled,
  Accent,
  Error,
  OnAccent,
}

impl Ink {
  pub fn color(self, theme: &Wearing) -> Result<Oklch, Never> {
    Ok(match self {
      Self::Text => theme.text,
      Self::Secondary => theme.soft,
      Self::Disabled => theme.edge,
      Self::Accent => theme.pink,
      Self::Error => theme.coral,
      Self::OnAccent => theme.night,
    })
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
