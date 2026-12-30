//! Entry point and tab order for the settings panel.

use crate::platform::{DisplaySettings, General, Linux, Platform};
use console_application_settings_navigation::Navigation;
use console_application_settings_navigation::choosing::Settings;
use console_core_arguments::{Command, Operands};
use console_core_never::Never;
use console_core_state_machine::Queued;
use console_panel_user_interface::card::{Card, Door};
use console_panel_user_interface::page::Page;

use crate::rows::tabs;

pub const WHO: &str = "settings-panel";

pub const COMMAND: Command = Command {
  name: "settings-panel",
  about: "the settings, each kind in its own place",
  flags: &[],
  operands: Operands::Optional("TAB"),
};

pub fn door(arguments: &[String]) -> Result<Door, Never> {
  let Ok(tab) = requested_tab(arguments);
  Door::closing_at("settings", tab.as_deref())
}

pub fn card(arguments: &[String]) -> Result<Card, Never> {
  card_with::<Linux>(arguments)
}

pub fn card_with<P: Platform>(arguments: &[String]) -> Result<Card, Never> {
  let Ok(card) = Card::supervised::<Queued<Settings>, _>((), move |looking| {
    pages::<P>(&Navigation {
      address: looking.clone(),
      save_workspace: P::General::save_workspace,
      set_home_screen: P::Display::set_grid,
    })
  });

  let Ok(tab) = requested_tab(arguments);
  card.opening_at(tab.as_deref())
}

fn requested_tab(arguments: &[String]) -> Result<Option<std::borrow::Cow<'_, str>>, Never> {
  use std::borrow::Cow;
  Ok(match arguments.first().map(String::as_str) {
    Some("Battery") => {
      let Ok(title) = console_panel_user_interface::settings::SettingsTab::Battery.title();
      Some(Cow::Owned(title))
    }
    Some(tab) => Some(Cow::Borrowed(tab)),
    None => None,
  })
}

fn pages<P: Platform>(looking: &Navigation) -> Result<Vec<Page>, Never> {
  let Ok(
    [
      sound,
      bluetooth,
      wifi,
      battery,
      notifications,
      size,
      status_bar,
      theme,
      wallpaper,
      language,
      configuration,
      books,
      security,
    ],
  ) = tabs();

  let Ok(sound_2) =
    console_application_settings_sound::page_with::<P::Sound, P::Microphone>(&sound);
  let Ok(bluetooth_2) = console_application_settings_network::bluetooth_page_with::<P::Bluetooth>(
    &bluetooth, looking,
  );
  let Ok(wifi_2) =
    console_application_settings_network::wifi_page_with::<P::Wifi>(&wifi, looking);
  let Ok(battery_2) = console_application_settings_battery::page_with::<P::Battery>(&battery);

  let Ok(notifications_2) =
    console_application_settings_notifications::page_with::<P::Notifications>(&notifications);

  let Ok(size_2) = console_application_settings_display::page_with::<P::Display>(&size, looking);
  let Ok(status_bar_page) =
    console_application_settings_status_bar::page_with::<P::StatusBar>(&status_bar);
  let Ok(theme_page) = console_application_settings_theme::page_with::<P::Theme>(&theme);
  let Ok(wallpaper_2) =
    console_application_settings_wallpaper::page_with::<P::Wallpaper>(&wallpaper, looking);
  let Ok(language_2) =
    console_application_settings_language::page_with::<P::Language>(&language, looking);
  let Ok(configuration_2) =
    console_application_settings_general::page_with::<P::General>(&configuration, looking);

  let Ok(books_2) = console_application_settings_books::page_with::<P::Books>(&books);
  let Ok(security_2) = console_application_settings_security::page_with::<P::Security>(&security);

  Ok(vec![
    sound_2,
    bluetooth_2,
    wifi_2,
    battery_2,
    notifications_2,
    size_2,
    status_bar_page,
    theme_page,
    wallpaper_2,
    language_2,
    configuration_2,
    books_2,
    security_2,
  ])
}
