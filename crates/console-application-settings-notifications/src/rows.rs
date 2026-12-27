use console_application_settings_controls::rows::turned;
use console_core_controls::Switch;
use console_core_never::Never;
use console_notifications_client::reading::DoNotDisturb;
use console_panel_user_interface::page::{Aside, Row};

const NOTIFICATIONS: &str = "Notifications";

const BELL: &str = "Notification Center";

pub fn notifications_rows(do_not_disturb: DoNotDisturb) -> Result<Vec<Row>, Never> {
  notifications_rows_with::<console_application_settings_controls::Linux>(do_not_disturb)
}

pub(crate) fn notifications_rows_with<P: crate::Notifications>(
  do_not_disturb: DoNotDisturb,
) -> Result<Vec<Row>, Never> {
  let says = NOTIFICATIONS;
  let showing = match do_not_disturb {
    DoNotDisturb::On => Switch::Off,
    DoNotDisturb::Off => Switch::On,
  };
  let Ok(quietening) = P::toggle();

  let Ok(row) = turned(says, showing, quietening);

  let Ok(bell) = Row::text(BELL, Aside("All, even silenced"));

  Ok(vec![row, bell])
}
