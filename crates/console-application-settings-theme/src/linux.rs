use crate::{Borders, FollowUp, Themes};
use console_application_settings_controls::Linux;
use console_compositor::{DispatchResult, theme_borders};
use console_core_color::palette::ThemeSettings;
use console_core_never::Never;
use console_device_external_programs::Program;
use console_device_internal_programs::InternalProgram;
use console_operating_system_palette::wear;
use console_panel_user_interface::tasks::Task;
use console_panel_user_interface::ui::theme::{
  LocalPalette, current_settings, save_settings, spent_with,
};
use console_program_contract::Command;
use std::collections::BTreeMap;

impl Themes for Linux {
  fn theme(&mut self) -> Result<ThemeSettings, Never> {
    LocalPalette::run(current_settings())
  }

  fn save(&mut self, settings: &ThemeSettings) -> std::io::Result<()> {
    LocalPalette::run(save_settings(settings))
  }

  fn unsaved(&mut self, fault: &std::io::Error) -> Result<(), Never> {
    console_notifications_client::LocalNotifications::run(
      console_notifications_client::saying::report(
        crate::apply::SETTINGS,
        "color-theme",
        console_notifications_client::saying::Content {
          summary: "Couldn't change the theme",
          body: &fault.to_string(),
        },
      ),
    )
  }

  fn wear(&mut self) -> Result<(), wear::WearError> {
    wear::here()
  }

  fn borders(&mut self) -> Result<Borders, Never> {
    let borders = match theme_borders::Colors::current() {
      Ok(borders) => borders,
      Err(fault) => {
        console_core_logging::warn!("settings-panel: reading theme borders: {fault}");
        return Ok(Borders::Unavailable);
      }
    };
    let Ok(result) = borders.apply();

    Ok(match result {
      DispatchResult::Success => Borders::Applied,
      DispatchResult::Failure(fault) => {
        console_core_logging::warn!("settings-panel: applying theme borders: {fault}");
        Borders::Deferred
      }
    })
  }

  fn task(&mut self, work: FollowUp) -> Result<Task, Never> {
    let Ok(command) = match work {
      FollowUp::PackWeb => Command::internal(InternalProgram::Web, &[]),
      FollowUp::RestartServices => Command::external(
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
      ),
    };
    Task::of(command)
  }

  fn colors(&mut self, current: &ThemeSettings) -> Result<BTreeMap<String, String>, Never> {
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
