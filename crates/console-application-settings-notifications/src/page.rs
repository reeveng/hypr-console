use console_core_never::Never;
use console_panel_user_interface::page::Page;

pub fn page(title: &str) -> Result<Page, Never> {
  page_with::<console_application_settings_controls::Linux>(title)
}

pub fn page_with<P: crate::Notifications>(title: &str) -> Result<Page, Never> {
  let Ok(rows) = console_application_settings_controls::rows::computed(|| {
    let Ok(quiet) = P::quiet();
    crate::rows::notifications_rows_with::<P>(quiet)
  });
  Page::new(title, rows)
}
