//! Use the same Console theme as the application chrome and controls.

use console_core_color::Oklch;
use console_core_color::palette::{PaletteError, Wearing};
use console_core_computer_concepts::Equality;
use console_panel_user_interface_theme::theme::{self, Ink, Surface};

use super::Refresh;

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
  pub chrome: Wearing,
  pub ground: Oklch,
  pub surface: Oklch,
  pub lifted: Oklch,
  pub rule: Oklch,
  pub ink: Oklch,
  pub quiet: Oklch,
  pub accent: Oklch,
  pub bars: Oklch,
  pub lanes: [Oklch; 5],
}

impl Theme {
  pub fn current() -> Result<Self, PaletteError> {
    let chrome = theme::LocalPalette::run(theme::current())?;
    let Ok(ground) = Surface::Window.color(&chrome);
    let Ok(surface) = Surface::Content.color(&chrome);
    let Ok(lifted) = Surface::Recessed.color(&chrome);
    let Ok(bars) = Surface::Tinted.color(&chrome);
    let Ok(ink) = Ink::Text.color(&chrome);
    let Ok(quiet) = Ink::Secondary.color(&chrome);
    let Ok(accent) = Ink::Accent.color(&chrome);

    Ok(Self {
      chrome,
      ground,
      surface,
      lifted,
      rule: chrome.edge,
      ink,
      quiet,
      accent,
      bars,
      lanes: [
        chrome.pink,
        chrome.soft,
        chrome.coral,
        chrome.edge,
        chrome.text,
      ],
    })
  }

  pub fn refresh(&mut self) -> Result<Refresh, PaletteError> {
    let next = Self::current()?;

    Ok(match Equality::from(*self == next) {
      Equality::Unequal => {
        *self = next;
        Refresh::Modified
      }
      Equality::Equal => Refresh::Unchanged,
    })
  }
}
