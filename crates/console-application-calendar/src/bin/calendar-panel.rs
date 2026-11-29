//! The month, asked for. What it holds and why it is drawn this way is
//! `console_application_calendar::card`'s own head. This is the program the clock on the
//! bar runs: it takes the screen, asks the host to draw the card on it, and
//! holds the screen until the card is gone.

use std::process::ExitCode;

use console_panel_user_interface::card::{Panel, opened};

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  let Ok(code) = opened(
    &asked,
    Panel {
      who: console_application_calendar::WHO,
      command: console_application_calendar::COMMAND,
      door: console_application_calendar::door,
      card: console_application_calendar::card,
    },
  );

  code
}
