//! The settings, asked for.
//!
//!     settings-panel
//!     settings-panel Sound
//!
//! What is on each tab and why they are apart is `console_application_settings::card`'s own
//! head. This is the program the bar's icons click and the Legion right button
//! opens: it takes the screen, asks the host to draw the settings on it, and
//! holds the screen until they are gone.

use std::process::ExitCode;

use console_application_settings::power::{FLAG, Request};
use console_compositor::LocalCompositor;
use console_core_atomic_writes::{Effect, LocalFiles};
use console_core_places::LocalPlaces;
use console_panel_user_interface::card::{Panel, opened};

fn main() -> ExitCode {
  let asked: Vec<String> = std::env::args().skip(1).collect();

  match asked.as_slice() {
    [flag, action] => match flag.as_str() {
      FLAG => {
        let Ok(parsed) = Request::from_word(action);
        return match parsed {
          Some(request) => {
            let Ok(status) = request.run();
            status
          }
          None => ExitCode::FAILURE,
        };
      }
      _ => {}
    },
    [action] => match action.as_str() {
      console_application_settings::TOGGLE_WINDOW_PLACEMENT => {
        let Ok(status) = console_application_settings::toggle_window_placement().run(&mut (
          LocalPlaces,
          LocalFiles,
          LocalCompositor::default(),
        ));
        return status;
      }
      _ => {}
    },
    _ => {}
  }

  let Ok(code) = opened(
    &asked,
    Panel {
      who: console_application_settings::WHO,
      command: console_application_settings::COMMAND,
      door: console_application_settings::door,
      card: console_application_settings::card,
    },
  );

  code
}
