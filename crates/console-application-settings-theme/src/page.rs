use console_core_never::Never;
use console_panel_user_interface::page::Page;

pub fn page(title: &str) -> Result<Page, Never> {
  let Ok(rows) = console_application_settings_controls::rows::computed(crate::theme::rows);
  Page::new(title, rows)
}
