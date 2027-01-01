//! The menu, asked for.
//!
//! What it is and why it is ours is `console_application_device_launcher`'s own head. This is the
//! program someone types, the bar clicks, the paddle opens and the compositor
//! binds a key to: it takes the screen, asks the host to draw the menu on it,
//! and holds the screen until the menu is gone.

use std::process::ExitCode;

use console_panel_user_interface::card::{Panel, opened};

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  let Ok(code) = opened(
    &asked,
    Panel {
      who: console_application_device_launcher::WHO,
      command: console_application_device_launcher::COMMAND,
      door: console_application_device_launcher::door,
      card: console_application_device_launcher::card,
    },
  );

  code
}
