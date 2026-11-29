//! Every panel, opened alone, held to what the button contract promises a hand.
//!
//!     cargo test -p console-panel-user-interface --test every_panel_answers_a_finger
//!     cargo test -p console-panel-user-interface --test every_panel_answers_a_finger files
//!
//! One test per panel, so the second line runs one of them: a change to the
//! files panel is tried against the files panel in a few seconds rather than
//! against the whole desktop in a few minutes. That is the point of the tier.
//!
//! The rules are the ones in the `button-contract.md` note in Orbit, and they
//! are asked of the panel that ran rather than of the code that built it. Every
//! one of them was broken by every panel here until the day this was written,
//! and not one check could see it: Y reached six panels from the pad and none
//! from the glass, because no row had ever drawn a mark for Y.
//!
//! A panel that will not come up in the nested desktop fails rather than
//! skipping. A check that quietly passes because the thing it was checking
//! never started is the fault this whole tier exists to stop.

use console_test_stages::Error;
use console_test_stages::panels::{
  Panel, a_way_out_is_drawn, every_mark_reachable, every_offer_answered,
  every_row_draws_what_it_carries,
};

fn held_to_the_contract(program: &str, arguments: &[&str]) -> Result<(), Error> {
  let Ok(mut panel) = Panel::opening(program, arguments);
  let every = panel.descriptions()?;

  for card in &every {
    every_offer_answered(card)?;
    every_mark_reachable(card)?;
    a_way_out_is_drawn(card)?;
    every_row_draws_what_it_carries(card)?;
  }

  Ok(())
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_files() -> Result<(), Error> {
  held_to_the_contract("console-application-files", &[])
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_settings() -> Result<(), Error> {
  held_to_the_contract("settings-panel", &[])
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_menu() -> Result<(), Error> {
  held_to_the_contract("launcher", &[])
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_music() -> Result<(), Error> {
  held_to_the_contract("music-panel", &[])
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_music_library() -> Result<(), Error> {
  held_to_the_contract("console-application-music", &[])
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_notifications() -> Result<(), Error> {
  held_to_the_contract("notifications-panel", &[])
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_downloads() -> Result<(), Error> {
  held_to_the_contract("console-application-downloads", &[])
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_calculator() -> Result<(), Error> {
  held_to_the_contract("console-application-calculator", &[])
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_calendar() -> Result<(), Error> {
  held_to_the_contract("calendar-panel", &[])
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_guide() -> Result<(), Error> {
  held_to_the_contract("mapping-panel", &[])
}
