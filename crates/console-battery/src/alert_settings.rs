//! Read and update the user's battery alert thresholds.

use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;

use crate::{Levels, Step};

pub trait AlertSettings {
  fn levels(&mut self) -> Result<Levels, Never>;

  fn save_level(&mut self, step: Step, level: i32) -> Result<(), Never>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn levels<Provider: AlertSettings>() -> impl Effect<Levels, Never, Provider> {
  Provider::levels
}

#[must_use = "this effect does nothing until it is run"]
pub fn set_level<Provider: AlertSettings>(
  levels: Levels,
  step: Step,
  level: i32,
) -> impl Effect<Levels, Never, Provider> {
  move |settings: &mut Provider| {
    let Ok(updated) = levels.with(step, level);
    let Ok(saved_level) = updated.at(step);
    let Ok(()) = settings.save_level(step, saved_level);

    Ok(updated)
  }
}
