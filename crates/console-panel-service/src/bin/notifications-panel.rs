//! What the desktop has said, asked for.
//!
//! This program holds the picker lease and draws the notification inbox
//! in its own process. The shared panel host never receives the inbox card.

use std::process::ExitCode;

use console_panel_service::notification_panel;
use console_panel_user_interface::card::{Panel, opened};

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  let Ok(code) = opened(
    &asked,
    Panel {
      who: notification_panel::WHO,
      command: notification_panel::COMMAND,
      door: notification_panel::door,
      card: notification_panel::card,
    },
  );

  code
}
