use console_core_never::Never;
use console_panel_user_interface::page::Page;

use crate::rows::books_rows_with;

pub fn page(title: &str) -> Result<Page, Never> {
  page_with::<console_application_settings_controls::Linux>(title)
}

pub fn page_with<P: crate::Books>(title: &str) -> Result<Page, Never> {
  let Ok(rows) = console_application_settings_controls::rows::computed(|| {
    let Ok(now) = P::appearance();

    books_rows_with::<P>(now)
  });
  Page::new(title, rows)
}
