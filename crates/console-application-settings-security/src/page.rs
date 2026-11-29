use console_core_never::Never;
use console_panel_user_interface::page::Page;

use crate::enrollment::Enrollment;
use crate::rows::security_rows;

pub fn page(title: &str) -> Result<Page, Never> {
  let Ok(enrollment) = Enrollment::new();
  let Ok(rows) =
    console_application_settings_controls::rows::computed(move || security_rows(&enrollment));
  Page::new(title, rows)
}
