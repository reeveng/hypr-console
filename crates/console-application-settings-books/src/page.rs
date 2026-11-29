use console_application_books::appearance::Appearance;
use console_core_never::Never;
use console_panel_user_interface::page::Page;

use crate::rows::books_rows;

pub fn page(title: &str) -> Result<Page, Never> {
  let Ok(rows) = console_application_settings_controls::rows::computed(|| {
    let Ok(now) = Appearance::current();

    books_rows(now)
  });
  Page::new(title, rows)
}
