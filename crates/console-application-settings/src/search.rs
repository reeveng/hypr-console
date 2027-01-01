//! Searchable settings grouped by their destination. New controls can add
//! names to an existing tab without creating duplicate results or actions.

use std::collections::BTreeMap;

use console_core_iteration::Reject;
use console_core_never::Never;
use console_core_search::{Catalogue, Search, Term};
use console_core_state_machine::Service;
use console_device_internal_programs::InternalProgram;
use console_device_launcher_search::{Entry, Matches, Provider, Source};
use console_panel_user_interface::page::Picture;
use console_panel_user_interface::running::words_of;
use console_program_contract::Command;

use crate::sound::preferences::{Band, Leveling};
use crate::{SettingsTab, defaults, power, rows};

pub struct Settings {
  tabs: Catalogue<Tab>,
}

#[derive(Clone)]
pub struct Tab {
  pub tab: SettingsTab,
  pub title: String,
}

impl Search for Settings {
  type Output = Vec<Tab>;
  type Error = Never;

  fn search(&self, word: &str) -> Result<Vec<Tab>, Never> {
    let Ok(needle) = setting_text(word);

    match (
      needle.is_empty(),
      word.trim().eq_ignore_ascii_case("settings"),
    ) {
      (true, false) => return Ok(Vec::new()),
      (true, true) | (false, _) => {}
    }

    self.tabs.search(&needle)
  }
}

impl Provider for Settings {
  const WORKER: &'static str = "launcher settings search";
  const SOURCES: &'static [Source] = &[Source::Settings];
  const SERVICES: &'static [Service] = &[Service::Configuration];

  fn open() -> Result<Self, Never> {
    let mut groups = BTreeMap::<SettingsTab, Vec<&str>>::new();

    for &(tab, words) in ALIASES {
      groups.entry(tab).or_default().extend_from_slice(words);
    }

    let sound = groups.entry(SettingsTab::Sound).or_default();
    sound.extend(
      Band::LABEL_SCHEMA_VARIANTS
        .iter()
        .map(|entry| entry.encoded),
    );
    sound.extend(
      Leveling::LABEL_SCHEMA_VARIANTS
        .iter()
        .map(|entry| entry.encoded),
    );
    let display = groups.entry(SettingsTab::Display).or_default();
    for field in console_night_light_client::Field::VARIANTS {
      let Ok(label) = field.label();
      display.push(label);
    }
    let general = groups.entry(SettingsTab::General).or_default();
    for item in console_device_preferences::setup::Item::VARIANTS {
      let Ok(key) = item.key();
      let Ok(label) = item.label();
      general.extend([key, label]);
    }

    let actions = power::Request::VARIANTS.iter().map(|action| {
      let Ok(label) = action.label();
      label
    });
    groups
      .entry(SettingsTab::Battery)
      .or_default()
      .extend(actions);
    let kinds = defaults::KINDS.iter().map(|kind| kind.says);
    groups
      .entry(SettingsTab::General)
      .or_default()
      .extend(kinds);
    let Ok(preferences) = console_application_settings_general::preferences::search_terms();
    groups
      .entry(SettingsTab::General)
      .or_default()
      .extend(preferences);

    for action in console_device_default_applications::keyboard::AutomaticAction::EVERY {
      let Ok(schema) = action.schema();
      groups
        .entry(SettingsTab::Language)
        .or_default()
        .extend([schema.key, schema.label]);
    }

    let mut tabs = Catalogue::default();

    for tab in SettingsTab::EVERY {
      let Ok(title) = tab.title();
      let Ok(english) = tab.english_title();
      let names = groups.get(&tab).into_iter().flatten().copied();
      let terms = [title.as_str(), english]
        .into_iter()
        .chain(names)
        .map(|name| {
          let Ok(text) = setting_text(name);
          let Ok(term) = Term::new(&text);
          term
        })
        .collect::<Vec<_>>();
      let Ok(()) = tabs.add(Tab { tab, title }, terms);
    }

    Ok(Self { tabs })
  }

  fn present(found: Vec<Tab>) -> Result<Matches, Never> {
    let entries = found
      .into_iter()
      .map(|setting| {
        let Ok(command) = Command::internal(InternalProgram::SettingsPanel, &[&setting.title]);
        let Ok(words) = words_of(&command);
        let Ok(icon) = setting.tab.icon();
        Entry {
          title: setting.title,
          aside: String::new(),
          picture: Picture::Named(icon),
          words,
        }
      })
      .collect();
    Ok(Matches {
      revision: 0,
      sections: BTreeMap::from([(Source::Settings, entries)]),
    })
  }
}

fn setting_text(text: &str) -> Result<String, Never> {
  Ok(
    text
      .split_whitespace()
      .reject(|word| word.eq_ignore_ascii_case("settings"))
      .flat_map(str::chars)
      .reject(|letter| *letter == '-')
      .collect(),
  )
}

const ALIASES: &[(SettingsTab, &[&str])] = &[
  (
    SettingsTab::Sound,
    &[
      "audio output",
      "volume",
      "speakers",
      "microphone volume",
      "mute microphone",
      "sound effects",
      "equalizer",
      "reset app volumes",
    ],
  ),
  (
    SettingsTab::Bluetooth,
    &[
      "pair a device",
      "headphones",
      "controller",
      rows::LOOK,
      "forget this device",
    ],
  ),
  (
    SettingsTab::Wifi,
    &["wireless", "network", "internet", rows::SHOW_CODE],
  ),
  (
    SettingsTab::Battery,
    &[
      "battery",
      "reboot",
      "power off",
      "sign out",
      "charge limit",
      "maximum charge",
      "power mode",
      "low power",
      "high power",
      "low battery",
      "lock before suspend",
      "lock after inactivity",
      "dim displays after inactivity",
      "turn displays off after inactivity",
      "suspend after inactivity",
      "adaptive sleep",
      "hibernate on battery after",
    ],
  ),
  (
    SettingsTab::Notifications,
    &["do not disturb", "alerts", "notification center"],
  ),
  (
    SettingsTab::Display,
    &[
      "screen",
      "auto-brightness",
      "minimum brightness",
      "maximum brightness",
      "brightness step",
      "hdr",
      "adaptive sync",
      "touchscreen",
      "scale",
      "rotation",
      "night light",
      "resolution",
      "refresh rate",
      "display zoom",
      "mirror",
      "extend desktop",
      "home screen",
      "columns",
      "rows",
    ],
  ),
  (
    SettingsTab::StatusBar,
    &[
      "indicators",
      "panel icons",
      "applets",
      "position",
      "thickness",
      "item layout",
      "live resource usage",
      "battery display",
    ],
  ),
  (
    SettingsTab::Theme,
    &[
      "appearance",
      "colors",
      "dark mode",
      "light mode",
      "base theme",
      "custom base color",
      "reset colors",
    ],
  ),
  (
    SettingsTab::Wallpaper,
    &[
      "background",
      "wallpaper sets",
      "follow time and weather",
      "automatic rotation",
    ],
  ),
  (
    SettingsTab::Language,
    &[
      "locale",
      "preferred language",
      "region",
      "keyboard layout",
      "on-screen keyboard",
      "dictation language",
    ],
  ),
  (
    SettingsTab::General,
    &[
      "time zone",
      "time format",
      "clock",
      "default apps",
      "default browser",
      "device name",
      "device setup",
      "search engine",
      "launcher search",
      "search sources",
      "quick workspaces",
      "window placement",
      "buttons",
      "game mode",
      "about console",
      "operating system",
      "hardware model",
    ],
  ),
  (
    SettingsTab::Books,
    &["reading", "typeface", "font", "text", "background"],
  ),
  (
    SettingsTab::Security,
    &[
      "lock screen",
      "login pattern",
      "change account password",
      "add fingerprint",
      "default unlock method",
      "application permissions",
      "folder permissions",
      "network permissions",
      "disposable apps",
      "restricted commands",
      "measurements",
    ],
  ),
];

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn settings_lists_each_tab_once_in_panel_order() {
    let Ok(index) = Settings::open();
    let Ok(found) = index.search("Settings");
    assert!(
      found
        .iter()
        .map(|setting| setting.tab)
        .eq(SettingsTab::EVERY)
    );

    for word in ["-", "no such control"] {
      let Ok(unmatched) = index.search(word);
      assert!(unmatched.is_empty());
    }
  }

  #[test]
  fn searches_find_the_tab_for_each_control() {
    let Ok(index) = Settings::open();

    for (word, tab) in [
      ("ReStAr", SettingsTab::Battery),
      ("reboot", SettingsTab::Battery),
      ("power settings", SettingsTab::Battery),
      ("shutdown", SettingsTab::Battery),
      ("log out", SettingsTab::Battery),
      ("mute microphone", SettingsTab::Sound),
      ("output leveling", SettingsTab::Sound),
      ("night temperature", SettingsTab::Display),
      ("brightness step", SettingsTab::Display),
      ("device setup", SettingsTab::General),
      ("zram", SettingsTab::General),
      ("forget this device", SettingsTab::Bluetooth),
      ("qr code", SettingsTab::Wifi),
      ("do not disturb", SettingsTab::Notifications),
      ("refresh rate", SettingsTab::Display),
      ("applets", SettingsTab::StatusBar),
      ("base color", SettingsTab::Theme),
      ("weather", SettingsTab::Wallpaper),
      ("keyboard layout", SettingsTab::Language),
      (
        "close the on-screen keyboard automatically",
        SettingsTab::Language,
      ),
      ("caps lock key", SettingsTab::General),
      ("new-window-workspace", SettingsTab::General),
      ("email links", SettingsTab::General),
      ("input delay", SettingsTab::General),
      ("pointer speed", SettingsTab::General),
      ("wayland viewer", SettingsTab::General),
      ("font", SettingsTab::Books),
      ("fingerprint", SettingsTab::Security),
    ] {
      let Ok(found) = index.search(word);
      assert_eq!(
        found.first().map(|setting| setting.tab),
        Some(tab),
        "{word}"
      );
    }
  }
}
