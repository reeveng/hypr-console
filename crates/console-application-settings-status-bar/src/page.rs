use console_core_never::Never;
use console_panel_user_interface::page::Page;

pub fn page(title: &str) -> Result<Page, Never> {
  page_with::<console_application_settings_controls::Linux>(title)
}

pub fn page_with<P: crate::StatusBar>(title: &str) -> Result<Page, Never> {
  let Ok(rows) =
    console_application_settings_controls::rows::computed(crate::status_bar::rows_with::<P>);
  Page::new(title, rows)
}
