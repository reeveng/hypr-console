//! The settings tabs shared by the settings panel and its status bar applets.

use crate::icons::Icon;
use console_core_localization::{LocalLocale, Localized, text};
use console_core_never::Never;
use console_core_words::Words;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, Words)]
#[serde(rename_all = "kebab-case")]
pub enum SettingsTab {
  #[words(word = "sound")]
  Sound,
  #[words(word = "bluetooth")]
  Bluetooth,
  #[words(word = "wi-fi")]
  Wifi,
  #[words(word = "power")]
  Battery,
  #[words(word = "notifications")]
  Notifications,
  #[words(word = "display")]
  Display,
  #[words(word = "status-bar")]
  StatusBar,
  #[words(word = "theme")]
  Theme,
  #[words(word = "wallpaper")]
  Wallpaper,
  #[words(word = "language")]
  Language,
  #[words(word = "general")]
  General,
  #[words(word = "books")]
  Books,
  #[words(word = "security")]
  Security,
}

impl SettingsTab {
  pub const EVERY: [Self; 13] = [
    Self::Sound,
    Self::Bluetooth,
    Self::Wifi,
    Self::Battery,
    Self::Notifications,
    Self::Display,
    Self::StatusBar,
    Self::Theme,
    Self::Wallpaper,
    Self::Language,
    Self::General,
    Self::Books,
    Self::Security,
  ];

  pub const fn english_title(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Sound => "Sound",
      Self::Bluetooth => "Bluetooth",
      Self::Wifi => "Wi-Fi",
      Self::Battery => "Power & Sleep",
      Self::Notifications => "Notifications",
      Self::Display => "Display",
      Self::StatusBar => "Status Bar",
      Self::Theme => "Theme",
      Self::Wallpaper => "Wallpaper",
      Self::Language => "Language",
      Self::General => "General",
      Self::Books => "Books",
      Self::Security => "Security",
    })
  }

  pub fn title(self) -> Result<String, Never> {
    LocalLocale::run(text(&self))
  }

  pub const fn icon(self) -> Result<Icon, Never> {
    Ok(match self {
      Self::Sound => Icon::Sound,
      Self::Bluetooth => Icon::Bluetooth,
      Self::Wifi => Icon::Wifi,
      Self::Battery => Icon::Battery,
      Self::Notifications => Icon::NotificationSettings,
      Self::Display => Icon::Display,
      Self::StatusBar => Icon::PanelTop,
      Self::Theme => Icon::Theme,
      Self::Wallpaper => Icon::Wallpaper,
      Self::Language => Icon::Language,
      Self::General => Icon::Settings,
      Self::Books => Icon::Books,
      Self::Security => Icon::Security,
    })
  }
}

impl Localized for SettingsTab {
  fn english(&self) -> String {
    let Ok(title) = self.english_title();

    title.to_owned()
  }
}
