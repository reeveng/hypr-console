use console_core_never::Never;
use console_panel_user_interface::page::Page;

use crate::rows::security_rows;

pub fn page(title: &str) -> Result<Page, Never> {
  let Ok(rows) = console_application_settings_controls::rows::computed(security_rows);
  Page::new(title, rows)
}
