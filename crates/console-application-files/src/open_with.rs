//! Starting a desktop application with a file. Its Exec field codes specify
//! where the file argument goes. The panel launcher lets the app keep running
//! after Files closes.

use console_core_iteration::reject::*;
use std::path::Path;

use console_device_applications::launch;
use console_device_content_types::MimeType;
use console_core_never::Never;
use console_device_default_applications::editors::{self, Application, Support};

use crate::paths;

pub fn programs(kind: &MimeType) -> Result<Vec<Application>, Never> {
  let installed =
    console_device_default_applications::LocalDesktopPreferences::run(editors::installed())?;
  let mut found: Vec<Application> = installed
    .into_iter()
    .reject(|app| {
      let Ok(support) = app.opens(kind);

      support != Support::Yes
    })
    .collect();

  found.sort_by(|one, two| one.says.cmp(&two.says));
  found.dedup_by(|one, two| one.says == two.says);

  Ok(found)
}

pub fn started(at: &Path, path: &Path) -> Result<(), Never> {
  let file = match paths::text(path) {
    Ok(file) => file,
    Err(fault) => {
      console_core_logging::warn!("{fault}");

      return Ok(());
    }
  };
  let arguments = match console_operating_system_atomic_writes::LocalFiles::run(launch::for_file(at, file)) {
    Ok(arguments) => arguments,
    Err(fault) => {
      console_core_logging::warn!("{}: {fault}", at.display());

      return Ok(());
    }
  };

  console_panel_user_interface::running::pressed(
    console_panel_user_interface::running::left_running(&arguments),
  )
}
