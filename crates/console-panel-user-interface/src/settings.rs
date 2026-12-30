//! The settings tabs shared by the settings panel and its status bar applets.

use console_core_localization::{LocalLocale, Localized, text};
use console_core_never::Never;

#[doc = "Declare a stable panel item list with one wire name, label and icon per entry."]
#[macro_export]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "One entry per panel item keeps its wire name, title, icon and position together across four exhaustive lists."
  )
)]
macro_rules! panel_items {
  ($item:ident, $column:ident, $($tab:ident => ($word:literal, $title:literal, $icon:ident)),+ $(,)?) => {
    #[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, ::serde::Serialize, ::serde::Deserialize, ::console_core_words::Words)]
    #[serde(rename_all = "kebab-case")]
    pub enum $item {
      $(#[words(word = $word, $column = $title)] $tab,)+
    }

    impl $item {
      pub const EVERY: [Self; Self::VARIANTS.len()] = [$(Self::$tab,)+];

      pub const fn icon(self) -> Result<$crate::icons::Icon, ::console_core_never::Never> {
        Ok(match self {
          $(Self::$tab => $crate::icons::Icon::$icon,)+
        })
      }
    }
  };
}

panel_items! {
  SettingsTab, english_title,
  Sound => ("sound", "Sound", Sound),
  Bluetooth => ("bluetooth", "Bluetooth", Bluetooth),
  Wifi => ("wi-fi", "Wi-Fi", Wifi),
  Battery => ("power", "Power & Sleep", Battery),
  Notifications => ("notifications", "Notifications", NotificationSettings),
  Display => ("display", "Display", Display),
  StatusBar => ("status-bar", "Status Bar", PanelTop),
  Theme => ("theme", "Theme", Theme),
  Wallpaper => ("wallpaper", "Wallpaper", Wallpaper),
  Language => ("language", "Language", Language),
  General => ("general", "General", Settings),
  Books => ("books", "Books", Books),
  Security => ("security", "Security", Security),
}

impl SettingsTab {
  pub fn title(self) -> Result<String, Never> {
    LocalLocale::run(text(&self))
  }
}

impl Localized for SettingsTab {
  fn english(&self) -> String {
    let Ok(title) = self.english_title();

    title.to_owned()
  }
}
