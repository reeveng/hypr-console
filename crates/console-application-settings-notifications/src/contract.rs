use console_core_never::Never;
use console_notifications_client::reading::DoNotDisturb;
use console_panel_user_interface::page::Handler;

pub trait Notifications: 'static {
  fn quiet() -> Result<DoNotDisturb, Never>;

  fn toggle() -> Result<Handler, Never>;
}
