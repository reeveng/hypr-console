//! Show or hide the on-screen keyboard. Bound to X on the controller.
//!
//! Everything it decides is in `console_input_keyboard_client::remote`, where it can be
//! asked the same question twice. What is here is a real process to send the word from.

use std::process::ExitCode;

use console_core_state_machine::Queued;
use console_input_keyboard_client::remote::{Sending, Toggle};

fn main() -> ExitCode {
  let Ok(code) = console_operating_system::Effect::run(
    console_operating_system::program_runtime::run::<Queued<Toggle>, Sending>(
      "keyboard-toggle",
      &(),
    ),
    &mut Sending,
  );

  code
}
