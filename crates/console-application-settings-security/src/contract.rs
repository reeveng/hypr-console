use console_core_never::Never;
use console_lock_screen::{LockScreen, Method};
use console_login_window::stored_pattern::{PatternStoreError, StoredPattern};
use console_panel_user_interface::page::{Handler, Row, Showing};
use console_program_contract::Command;
use console_response_times::measuring::Measuring;

pub trait LockTiming: 'static {
  fn apply_timing(showing: &dyn Showing) -> Result<(), Never>;
}

pub trait Security: LockTiming {
  fn pattern() -> Result<Result<StoredPattern, PatternStoreError>, Never>;

  fn preferred() -> Result<Option<Method>, Never>;

  fn lock(
    pattern: &Result<StoredPattern, PatternStoreError>,
    preferred: Option<Method>,
  ) -> Result<LockScreen, Never>;

  fn choose_lock(lock: LockScreen) -> Result<(), Never>;

  fn prefer(method: Option<Method>) -> Result<(), Never>;

  fn measurements() -> Result<Measuring, Never>;

  fn measure(next: Measuring) -> Result<(), Never>;

  fn pattern_actions() -> Result<(Handler, Handler), Never>;

  fn permissions() -> Result<Vec<Row>, Never>;

  fn password() -> Result<Row, Never>;

  fn enroll() -> Result<Option<Command>, Never>;
}
