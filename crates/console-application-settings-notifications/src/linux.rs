use crate::Notifications;
use console_application_settings_controls::Linux;
use console_core_never::Never;
use console_notifications_client::reading::DoNotDisturb;
use console_panel_user_interface::page::Handler;

impl Notifications for Linux {
  fn quiet() -> Result<DoNotDisturb, Never> {
    let Ok(inbox) = console_notifications_client::LocalNotifications::run(
      console_notifications_client::requests::load_inbox(),
    );
    Ok(inbox.do_not_disturb)
  }

  fn toggle() -> Result<Handler, Never> {
    let Ok(command) = console_notifications_client::requests::quieten();
    let Ok(task) = console_panel_user_interface::tasks::Task::of(command);
    Handler::and_stay(move |showing| showing.run(task.clone()))
  }
}
