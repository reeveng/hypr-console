//! Entry point and tab order for the settings panel.

use console_application_settings_navigation::Navigation;
use console_application_settings_navigation::choosing::Settings;
use console_compositor::HyprctlError;
use console_compositor::setup::Output;
use console_core_arguments::{Command, Operands};
use console_core_never::Never;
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
  card_with_outputs(arguments, || {
    let Ok(observations) = console_panel_user_interface::before::LocalObservations::new();
    console_compositor::Effect::run(
      console_application_settings_display::read_outputs(),
      &mut (console_compositor::LocalCompositor::default(), observations),
    )
  })
}

fn card_with_outputs(
  arguments: &[String],
  read: impl Fn() -> Result<Vec<Output>, HyprctlError> + Send + Sync + 'static,
) -> Result<Card, Never> {
  let Ok(card) = Card::supervised::<Settings, _>((), move |looking| {
    pages(
      &Navigation {
        address: looking.clone(),
        save_workspace: |assignment| {
          let mut services = (
            console_compositor::quick_workspace::LocalWorkspace::default(),
            console_notifications::LocalNotifications::default(),
          );
          console_compositor::Effect::run(
            console_application_settings_general::quick_workspace::save(assignment),
            &mut services,
          )
        },
        set_home_screen: |shape| {
          let mut services = (
            console_compositor::LocalCompositor::default(),
            console_core_atomic_writes::LocalFiles,
            console_panel_user_interface::door::send_to_home,
          );

          match console_compositor::Effect::run(
            console_application_settings_display::home_set(shape),
            &mut services,
          ) {
            Ok(()) => {}
            Err(fault) => console_core_logging::warn!("settings-panel: {fault}"),
          }

          Ok(())
        },
      },
      read,
    )
  });

  let Ok(tab) = requested_tab(arguments);
  card.opening_at(tab.as_deref())
}

fn requested_tab(arguments: &[String]) -> Result<Option<std::borrow::Cow<'_, str>>, Never> {
  use std::borrow::Cow;
  Ok(match arguments.first().map(String::as_str) {
    Some("Battery") => {
      let Ok(title) = console_status_bar::settings::SettingsTab::Battery.title();
      Some(Cow::Owned(title))
    }
    Some(tab) => Some(Cow::Borrowed(tab)),
    None => None,
  })
}

fn pages(
  looking: &Navigation,
  read_outputs: impl Fn() -> Result<Vec<Output>, HyprctlError> + Send + Sync + 'static,
) -> Result<Vec<Page>, Never> {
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

  let Ok(sound_2) = console_application_settings_sound::page(&sound);
  let Ok(bluetooth_2) = console_application_settings_network::bluetooth_page(&bluetooth, looking);
  let Ok(wifi_2) = console_application_settings_network::wifi_page(&wifi, looking);
  let Ok(battery_2) = console_application_settings_battery::page(&battery);

  let Ok(notifications_2) = console_application_settings_notifications::page(&notifications);

  let Ok(size_2) = console_application_settings_display::page(&size, looking, read_outputs);
  let Ok(status_bar_page) = console_application_settings_status_bar::page(&status_bar);
  let Ok(theme_page) = console_application_settings_theme::page(&theme);
  let Ok(wallpaper_2) = console_application_settings_wallpaper::page(&wallpaper, looking);
  let Ok(language_2) = console_application_settings_language::page(&language, looking);
  let Ok(configuration_2) = console_application_settings_general::page(&configuration, looking);

  let Ok(books_2) = console_application_settings_books::page(&books);
  let Ok(security_2) = console_application_settings_security::page(&security);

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
