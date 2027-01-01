//! The default workspace for new windows, shared with the Console session.

use std::process::ExitCode;

use console_compositor::DispatchResult;
use console_compositor::socket::Connection;
use console_operating_system_atomic_writes::Effect;
use console_core_controls::Switch;
use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_device_locations::{Base, Locations};
use console_device_preferences::LocalDefaults;
use console_device_preferences::input::DESKTOP;
use console_panel_user_interface::page::{Aside, Handler, Row};
use console_panel_user_interface::tasks::Task;
use console_program_contract::{Command, ExitStatus, Notification};

pub const TOGGLE_WINDOW_PLACEMENT: &str = "--toggle-window-placement";

pub(crate) fn row(label: &str, state: Switch) -> Result<Row, Never> {
  let Ok(task) = toggle_task();
  let applying = task.command.clone();
  let Ok(change) = Handler::and_stay(move |showing| showing.run(task.clone()));
  let Ok(row) = Row::new(label, Aside(""), change);
  let Ok(switch) = row.switched(state);
  switch.while_running(&applying, "Applying window placement")
}

#[must_use = "run this effect to save the preference and reload the compositor"]
pub fn toggle_window_placement<Places: Locations, Compositor: Connection>()
-> impl Effect<ExitCode, Never, (Places, Compositor)> {
  |(places, compositor): &mut (Places, Compositor)| toggle(places, compositor)
}

fn toggle(
  places: &mut impl Locations,
  compositor: &mut impl Connection,
) -> Result<ExitCode, Never> {
  let Ok(preference) = Base::Configuration.ours().run(places);
  let at = match preference {
    Some(at) => at,
    None => {
      console_core_logging::warn!(
        "settings-panel: no configuration directory for window placement"
      );
      return Ok(ExitCode::FAILURE);
    }
  };

  match LocalDefaults::run(DESKTOP.toggle_placement(&at)) {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("settings-panel: could not save window placement: {fault}");
      return Ok(ExitCode::FAILURE);
    }
  }

  apply_placement(compositor)
}

fn apply_placement(compositor: &mut impl Connection) -> Result<ExitCode, Never> {
  let Ok(outcome) = console_compositor::reload_configuration().run(compositor);

  Ok(match outcome {
    DispatchResult::Success => ExitCode::SUCCESS,
    DispatchResult::Failure(fault) => {
      console_core_logging::warn!("Window placement saved. Reload Console to apply it. {fault}");
      ExitCode::FAILURE
    }
  })
}

fn toggle_task() -> Result<Task, Never> {
  let Ok(command) = Command::internal(InternalProgram::SettingsPanel, &[TOGGLE_WINDOW_PLACEMENT]);
  let Ok(task) = Task::of(command);

  let Ok(attributed) =
    task.from_application(console_notifications_client::Application("Settings"));
  attributed.then(|answer| {
    Ok(match answer.status {
      ExitStatus::Success | ExitStatus::Interrupt => None,
      ExitStatus::Failure(_) => Some(Notification {
        summary: "Could not apply window placement".to_owned(),
        body: Some(answer.error_output.clone()),
      }),
    })
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::{LocalFiles, filesystem, read_text, whole};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, fresh};
  use console_device_preferences::input::WINDOW_PLACEMENT;

  #[test]
  fn toggle_reads_legacy_and_writes_only_the_central_choice()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = LocalTemporaryDirectories::run(fresh("window-placement"))?;
    let result = check_toggles(&folder);
    LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
    result
  }

  fn check_toggles(folder: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let old = folder.join(WINDOW_PLACEMENT);
    LocalFiles::run(whole(&old, b"new"))?;
    let at = folder.join(console_device_preferences::NAMED);

    for expected in ["current", "new"] {
      LocalDefaults::run(DESKTOP.toggle_placement(folder))?;
      let written = LocalFiles::run(read_text(&at))?;
      assert_eq!(written, format!("{WINDOW_PLACEMENT}={expected}\n"));
    }

    let original = LocalFiles::run(read_text(&old))?;
    assert_eq!(original, "new");
    Ok(())
  }
}
