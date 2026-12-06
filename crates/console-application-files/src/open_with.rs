//! Starting a desktop application with a file. Its Exec field codes specify
//! where the file argument goes. The panel launcher lets the app keep running
//! after Files closes.

use std::path::Path;

use console_applications::launch;
use console_core_never::Never;
use console_default_applications::editors::{self, Application, Support};

use crate::paths;

pub fn programs(kind: &str) -> Result<Vec<Application>, Never> {
  match kind.len() {
    0 => {
      return Ok(Vec::new());
    }
    1.. => {}
  }

  let installed =
    console_default_applications::LocalDesktopPreferences::run(editors::installed())?;
  let mut found: Vec<Application> = installed
    .into_iter()
    .filter(|app| {
      let Ok(support) = app.opens(kind);

      support == Support::Yes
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
  let arguments = match console_core_atomic_writes::LocalFiles::run(launch::for_file(at, file)) {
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
