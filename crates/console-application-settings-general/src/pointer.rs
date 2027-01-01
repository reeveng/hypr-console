//! Apply a saved input preference to the current session.
use console_compositor::{DispatchResult, LocalCompositor, input_preferences};
use console_core_never::Never;
use console_device_preferences::input::Value;

pub(crate) fn apply(value: Value) -> Result<(), Never> {
  let Ok(result) = LocalCompositor::run(input_preferences::apply(value));

  match result {
    DispatchResult::Success => Ok(()),
    DispatchResult::Failure(fault) => {
      console_core_logging::warn!("settings-panel: applying input setting: {fault}");
      crate::preferences::notify(
        "Input setting saved",
        Some("It will apply when Console reloads."),
      )
    }
  }
}

#[cfg(test)]
mod tests {
  use console_device_preferences::input::{InvalidSpeed, Speed};

  #[test]
  fn pointer_speed_accepts_the_full_hyprland_range_in_hundredths() {
    for (entered, expected) in [("-100", -100), ("0", 0), (" +69 ", 69), ("100", 100)] {
      assert_eq!(Speed::parse(entered), Speed::new(expected));
    }

    for entered in ["-101", "101", "NaN", "0.69", ""] {
      assert!(matches!(Speed::parse(entered), Err(InvalidSpeed)));
    }
  }
}
