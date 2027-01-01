//! Viewer timing through the generated settings controls.
use crate::preferences;
use console_operating_system_atomic_writes::{LocalFiles, Stored, read};
use console_core_schema::{Effect, first_by_key};
use console_device_preferences::input::{Value, ViewerDelay};
use std::path::PathBuf;

#[test]
fn selection_persists_the_delay_in_milliseconds() -> Result<(), Box<dyn std::error::Error>> {
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, fresh};
  let folder = LocalTemporaryDirectories::run(fresh("consoleos-viewer-settings"))?;
  let path = folder.join(console_device_preferences::NAMED);
  let Ok(rows) = preferences::rows_in(&folder);
  let Ok(found) = first_by_key(&rows, "Input delay", |row| row.says.as_str()).run(&mut ());
  let row = found.ok_or_else(|| std::io::Error::other("missing generated row"))?;
  let control = row
    .choices
    .as_ref()
    .ok_or_else(|| std::io::Error::other("missing input delay"))?;
  (control.choose)(&console_panel_user_interface::page::Nowhere, 2);
  let Ok(saved) = LocalFiles::run(read(&path));
  LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
    &folder,
  ))?;
  assert!(matches!(saved, Stored::Text(value) if value == "consoleos-input-delay-ms=8\n"));
  Ok(())
}

#[test]
fn every_saved_delay_selects_its_own_label() {
  for (index, value) in (0_u32..).zip(ViewerDelay::OPTIONS) {
    let Ok(ms) = value.milliseconds();
    let Ok(parsed) = ViewerDelay::from_setting(&format!("{ms}\n"));
    assert_eq!(parsed, value);
    let Ok(row) = preferences::control(PathBuf::new(), Value::Delay(parsed));
    assert_eq!(row.choices.map(|control| control.chosen), Some(index));
  }
}
