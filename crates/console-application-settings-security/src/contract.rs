use console_core_never::Never;
use console_device_lock_configuration::{LockScreen, LockSettings, Method};
use console_login_window::stored_pattern::{PatternStoreError, StoredPattern};
use console_panel_user_interface::page::{Handler, Row, Showing};
use console_program_contract::Command;
use console_program_response_times::measuring::Measuring;

pub trait LockTiming: 'static {
  fn lock_screen() -> Result<LockScreen, Never>;

  fn apply_timing(showing: &dyn Showing) -> Result<(), Never>;
}

pub trait Security: LockTiming {
  fn pattern() -> Result<Result<StoredPattern, PatternStoreError>, Never>;

  fn lock_settings(
    pattern: &Result<StoredPattern, PatternStoreError>,
  ) -> Result<LockSettings, Never>;

  fn choose_lock(lock: LockScreen) -> Result<(), Never>;

  fn prefer(method: Option<Method>) -> Result<(), Never>;

  fn measurements() -> Result<Measuring, Never>;

  fn measure(next: Measuring) -> Result<(), Never>;

  fn pattern_actions() -> Result<(Handler, Handler), Never>;

  fn permissions() -> Result<Vec<Row>, Never>;

  fn password() -> Result<Row, Never>;

  fn enroll() -> Result<Option<Command>, Never>;
}
