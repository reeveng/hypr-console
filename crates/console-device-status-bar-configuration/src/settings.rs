//! Map settings tabs to the status bar's optional indicators.

use console_core_never::Never;
use console_panel_user_interface::settings::SettingsTab;

use crate::preferences::Item;

pub trait Indicator {
  fn indicator(self) -> Result<Option<Item>, Never>;
}

impl Indicator for SettingsTab {
  fn indicator(self) -> Result<Option<Item>, Never> {
    Ok(match self {
      Self::Sound => Some(Item::Sound),
      Self::Bluetooth => Some(Item::Bluetooth),
      Self::Wifi => Some(Item::Network),
      Self::Battery => Some(Item::Battery),
      Self::Notifications
      | Self::Display
      | Self::StatusBar
      | Self::Theme
      | Self::Wallpaper
      | Self::Language
      | Self::General
      | Self::Books
      | Self::Security => None,
    })
  }
}
