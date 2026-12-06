use console_core_never::Never;
use console_panel_user_interface::page::{Page, Row};

use crate::rows::notifications_rows;

fn notifications_tab() -> Result<Vec<Row>, Never> {
  let Ok(held) =
    console_notifications::LocalNotifications::run(console_notifications::serving::load_inbox());

  notifications_rows(held.do_not_disturb)
}

pub fn page(title: &str) -> Result<Page, Never> {
  let Ok(rows) = console_application_settings_controls::rows::computed(notifications_tab);
  Page::new(title, rows)
}
