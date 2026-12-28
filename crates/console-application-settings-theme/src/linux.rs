use crate::Themes;
use console_application_settings_controls::Linux;
use console_compositor::{DispatchResult, theme_borders};
use console_core_color::palette::ThemeSettings;
use console_core_external_programs::Program;
use console_core_never::Never;
use console_panel_user_interface::tasks::Task;
use console_panel_user_interface::ui::theme::{
  LocalPalette, current_settings, save_settings, spent_with,
};
use console_program_contract::Command;
use std::collections::BTreeMap;

impl Themes for Linux {
  fn theme() -> Result<ThemeSettings, Never> {
    LocalPalette::run(current_settings())
  }

  fn save(settings: &ThemeSettings) -> std::io::Result<()> {
    LocalPalette::run(save_settings(settings))
  }

  fn apply_borders(note: &str) -> Result<(), Never> {
    apply_window_borders(note)
  }

  fn reload() -> Result<Task, Never> {
    let Ok(restart) = Command::external(
      Program::Systemctl,
      &[
        "--user",
        "--no-block",
        "try-restart",
        "console-home.service",
        "console-input-keyboard.service",
        "console-notify.service",
        "console-paper.service",
        "console-bar.service",
        "console-wallpaper.service",
      ],
    );
    Task::of(restart)
  }

  fn colors(current: &ThemeSettings) -> Result<BTreeMap<String, String>, Never> {
    let colors = match LocalPalette::run(spent_with(current)) {
      Ok(colors) => colors,
      Err(fault) => {
        console_core_logging::warn!("settings-panel: loading theme colors: {fault}");
        Default::default()
      }
    };

    Ok(colors)
  }
}

fn apply_window_borders(note: &str) -> Result<(), Never> {
  let borders = match theme_borders::Colors::current() {
    Ok(borders) => borders,
    Err(fault) => {
      console_core_logging::warn!("settings-panel: reading theme borders: {fault}");
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Settings"),
          "Theme saved",
          Some("Could not load the window border colors."),
        ),
      );
      return Ok(());
    }
  };
  let Ok(result) = borders.apply();

  match result {
    DispatchResult::Success => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Settings"),
          note,
          None,
        ),
      );
    }
    DispatchResult::Failure(fault) => {
      console_core_logging::warn!("settings-panel: applying theme borders: {fault}");
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Settings"),
          "Theme saved",
          Some("Window borders will update when Console reloads."),
        ),
      );
    }
  }

  Ok(())
}
