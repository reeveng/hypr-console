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
use console_core_never::Never;
use console_core_places::LocalPlaces;
use console_panel_user_interface::card::{Panel, opened};

fn main() -> ExitCode {
  let Ok(asked) = console_application_settings::command::arguments(std::env::args());
  let Ok(code) = run(&asked);

  code
}

fn run(asked: &[String]) -> Result<ExitCode, Never> {
  let Ok(power) = power_action(asked);

  match power {
    Some(code) => Ok(code),
    None => placement_or_panel(asked),
  }
}

fn power_action(words: &[String]) -> Result<Option<ExitCode>, Never> {
  Ok(match words {
    [flag, action] => match flag.as_str() {
      FLAG => {
        let Ok(code) = run_power(action);

        Some(code)
      }
      _other => None,
    },
    [] | [_] | [_, _, _, ..] => None,
  })
}

fn run_power(action: &str) -> Result<ExitCode, Never> {
  let Ok(parsed) = Request::from_word(action);

  Ok(match parsed {
    Some(request) => {
      let Ok(status) = request.run();

      status
    }
    None => ExitCode::FAILURE,
  })
}

fn placement_or_panel(asked: &[String]) -> Result<ExitCode, Never> {
  let Ok(placement) = window_placement(asked);

  match placement {
    Some(code) => Ok(code),
    None => open_settings(asked),
  }
}

fn window_placement(words: &[String]) -> Result<Option<ExitCode>, Never> {
  Ok(match words {
    [action] => match action.as_str() {
      console_application_settings::TOGGLE_WINDOW_PLACEMENT => {
        let Ok(status) = console_application_settings::toggle_window_placement().run(&mut (
          LocalPlaces,
          LocalFiles,
          LocalCompositor::default(),
        ));

        Some(status)
      }
      _other => None,
    },
    [] | [_, _, ..] => None,
  })
}

fn open_settings(asked: &[String]) -> Result<ExitCode, Never> {
  let Ok(code) = opened(
    asked,
    Panel {
      who: console_application_settings::WHO,
      command: console_application_settings::COMMAND,
      door: console_application_settings::door,
      card: console_application_settings::card,
    },
  );

  Ok(code)
}
