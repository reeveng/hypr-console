//! Labels for settings controls. Shared tab titles come from SettingsTab.

use console_core_localization::Localized;
use console_core_words::Words;

#[derive(Clone, Copy, Words)]
pub enum Word {
  #[words(label = "Brightness")]
  Brightness,
  #[words(label = "Auto-Brightness")]
  AutoBrightness,
  #[words(label = "Night Light")]
  NightShift,
  #[words(label = "Scheduled")]
  Scheduled,
  #[words(label = "Display")]
  ConnectedDisplay,
  #[words(label = "Resolution")]
  Resolution,
  #[words(label = "Refresh Rate")]
  RefreshRate,
  #[words(label = "Position")]
  Arrangement,
  #[words(label = "Mirror")]
  MirrorDisplay,
  #[words(label = "Display Zoom")]
  DisplayZoom,
  #[words(label = "Rotation")]
  Rotation,
  #[words(label = "Rotated Left")]
  RotatedLeft,
  #[words(label = "Standard")]
  Standard,
  #[words(label = "Rotated Right")]
  RotatedRight,
  #[words(label = "Upside Down")]
  UpsideDown,
  #[words(label = "Home Screen")]
  HomeScreen,
  #[words(label = "Columns")]
  Columns,
  #[words(label = "Rows")]
  Rows,
  #[words(label = "Smallest")]
  SizeSmallest,
  #[words(label = "Smaller")]
  SizeSmaller,
  #[words(label = "Default")]
  SizeDefault,
  #[words(label = "Larger")]
  SizeLarger,
  #[words(label = "Largest")]
  SizeLargest,
  #[words(label = "Power Mode")]
  PowerMode,
  #[words(label = "Low Power")]
  LowPower,
  #[words(label = "Automatic")]
  Automatic,
  #[words(label = "High Power")]
  HighPower,
  #[words(label = "Preferred Language")]
  PreferredLanguage,
  #[words(label = "Keyboards")]
  Keyboards,
  #[words(label = "Keyboard Layout")]
  KeyboardLayout,
  #[words(label = "Install Layout…")]
  InstallKeyboardLayout,
  #[words(label = "Remove Layout…")]
  RemoveKeyboardLayout,
  #[words(label = "Dictation Language")]
  DictationLanguage,
  #[words(label = "Region")]
  Region,
  #[words(label = "Time Zone")]
  TimeZone,
  #[words(label = "Time Format")]
  TimeFormat,
  #[words(label = "Name")]
  Name,
  #[words(label = "Preparing the language…")]
  PreparingLanguage,
  #[words(label = "Some settings are English only")]
  EnglishOnly,
  #[words(label = "Low Battery")]
  LowBattery,
  #[words(label = "Alert at")]
  AlertAt,
  #[words(label = "Alert Again at")]
  AlertAgainAt,
  #[words(label = "Shut Down at")]
  ShutDownAt,
  #[words(label = "Emergency Protection at")]
  EmergencyProtectionAt,
  #[words(label = "Never")]
  Never,
}

impl Localized for Word {
  fn english(&self) -> String {
    let Ok(label) = self.label();
    label.to_owned()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_localization::{LocalLocale, text};
  use console_core_search::{Match, Query, Term};
  use console_panel_user_interface::settings::SettingsTab;

  #[test]
  fn every_word_fits_a_row_and_names_no_program() {
    let labels = Word::VARIANTS
      .iter()
      .map(|word| LocalLocale::run(text(word)));
    let titles = SettingsTab::EVERY.into_iter().map(SettingsTab::title);
    let programs = [
      "console-warm",
      "nmcli",
      "powerprofilesctl",
      "polkit",
      "systemd",
    ]
    .map(|name| {
      let Ok(query) = Query::new(name);
      (name, query)
    });

    for Ok(said) in labels.chain(titles) {
      assert!(!said.is_empty(), "something says nothing");
      assert!(
        said.chars().count() <= 32,
        "{said:?} is too long for a row held at arm's length"
      );

      let Ok(label) = Term::new(&said);

      for (name, query) in &programs {
        assert_eq!(
          query.matches(&label),
          Ok(Match::Absent),
          "{said:?} names {name}"
        );
      }
    }
  }

  #[test]
  fn a_switch_names_the_thing_and_leaves_its_state_to_the_switch() {
    let Ok(night) = LocalLocale::run(text(&Word::NightShift));
    let lowercase = night.to_lowercase();

    assert!(
      ![" on", " off"]
        .iter()
        .any(|marker| lowercase.contains(marker)),
      "a row that names its own state cannot say the state beside it too: {night}"
    );
  }
}
