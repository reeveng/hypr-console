//! Palette roles for Console chrome and custom content.

use console_core_atomic_writes::filesystem;
use console_core_color::Oklch;
pub use console_core_color::palette::LocalPalette;
use console_core_color::palette::{
  self, Effect, PaletteError, PaletteSources, ThemeSettings, Wearing,
};
use console_core_never::Never;

const BUNDLED: &str = include_str!("../../../files/usr/local/lib/console/palette.sh");

#[must_use]
pub fn current<Dependency: PaletteSources>() -> impl Effect<Wearing, PaletteError, Dependency> {
  |sources: &mut Dependency| current_with(sources)
}

fn current_with(sources: &mut impl PaletteSources) -> Result<Wearing, PaletteError> {
  let Ok(theme) = ThemeSettings::current().run(sources);

  match Wearing::for_theme(&theme).run(sources) {
    Ok(colors) => Ok(colors),
    Err(fault) => {
      console_core_logging::debug!("Console palette beside the executable: {fault}");
      let system_palette = std::path::Path::new("/").join(palette::SPENT);
      let system = match filesystem::read_text(&system_palette).run(sources.files()) {
        Ok(base) => match Wearing::from_base(&base, &theme) {
          Ok(colors) => return Ok(colors),
          Err(invalid) => invalid.to_string(),
        },
        Err(unreadable) => unreadable.to_string(),
      };
      console_core_logging::debug!("Console system palette: {system}");

      match Wearing::from_base(BUNDLED, &theme) {
        Ok(colors) => Ok(colors),
        Err(invalid) => {
          console_core_logging::warn!("Applying the Console palette: {invalid}");
          bundled()
        }
      }
    }
  }
}

#[doc(hidden)]
pub fn bundled() -> Result<Wearing, PaletteError> {
  let Ok(colors) = palette::read(BUNDLED);
  Wearing::out_of(&colors)
}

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

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_color::palette::Theme;

  #[test]
  fn the_bundled_palette_accepts_the_same_theme_as_an_installed_palette()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut configured = ThemeSettings::default();
    configured.base = Theme::Forest;
    let expected = Wearing::from_base(BUNDLED, &configured)?;
    let original = bundled()?;

    assert_ne!(expected.panel, original.panel);
    assert_ne!(expected.pink, original.pink);
    Ok(())
  }
}
