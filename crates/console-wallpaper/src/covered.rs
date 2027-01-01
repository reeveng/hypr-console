//! A live scene can run while at least one desktop is exposed. The compositor
//! supplies the unlocked displays without windows. Console owns which layers
//! count as desktop furniture. Unavailable observations keep the picture still.
//! File animations have a settling delay because replacing one loses its place.
//! Live scenes retain their frame and pause immediately.

use console_compositor::desktop_visibility;
use console_compositor::events::CompositorEvent;
use console_compositor::socket::Connection;
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_device_visibility::{Over, over_the_desktop};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Notified {
  #[default]
  NotYet,
  Already,
}

pub use console_device_visibility::SYSTEM_SURFACES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Covered {
  Yes,
  No,
}

pub fn something_over_it(layers: &[console_compositor::Layer]) -> Result<Covered, Never> {
  let over = over_the_desktop(layers)?;

  Ok(match over {
    Over::Covered => Covered::Yes,
    Over::Clear => Covered::No,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn now<Dependency: Connection>(
  told: &mut Notified,
) -> impl Effect<Covered, Never, Dependency> {
  move |compositor: &mut Dependency| observe(told, compositor)
}

fn observe(told: &mut Notified, compositor: &mut impl Connection) -> Result<Covered, Never> {
  let desktops = match desktop_visibility::desktops().run(compositor) {
    Ok(desktops) => desktops,
    Err(why) => return stayed(told, &why),
  };
  *told = Notified::NotYet;
  for layers in desktops {
    match something_over_it(&layers) {
      Ok(Covered::No) => return Ok(Covered::No),
      Ok(Covered::Yes) => {}
    }
  }
  Ok(Covered::Yes)
}

fn stayed(told: &mut Notified, why: &impl std::fmt::Display) -> Result<Covered, Never> {
  match *told {
    Notified::NotYet => {
      *told = Notified::Already;

      console_core_logging::warn!("{why} -- the picture stays still until it does");
    }
    Notified::Already => {}
  }

  Ok(Covered::Yes)
}

pub fn worth_waking_for(line: &str) -> Result<Worth, Never> {
  use console_compositor::events::{OutputChange, outputs_changed};
  match outputs_changed(line)? {
    OutputChange::Modified => return Ok(Worth::Waking),
    OutputChange::Unchanged => {}
  }
  let stirred = console_compositor::events::read(line)?;

  Ok(match stirred {
    CompositorEvent::WindowOpened(_)
    | CompositorEvent::WindowClosed(_)
    | CompositorEvent::WindowMoved
    | CompositorEvent::WindowFilled
    | CompositorEvent::LayerOpened
    | CompositorEvent::LayerClosed
    | CompositorEvent::WorkspaceChanged
    | CompositorEvent::ScreenFocused
    | CompositorEvent::WindowFocused
    | CompositorEvent::ConfigurationReloaded => Worth::Waking,
    CompositorEvent::WindowRenamed(_)
    | CompositorEvent::WindowFloated
    | CompositorEvent::WindowPinned
    | CompositorEvent::Ignored => Worth::Ignoring,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worth {
  Waking,
  Ignoring,
}

impl From<bool> for Worth {
  fn from(wakes: bool) -> Self {
    match wakes {
      true => Self::Waking,
      false => Self::Ignoring,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  const NOTHING_UP: &str = r#"{"eDP-1":{"levels":{
        "0":[{"address":"0x1","namespace":"awww-daemon"}],
        "2":[{"address":"0x2","namespace":"console-bar"}]}}}"#;

  fn layers_from(text: &str) -> Result<Vec<console_compositor::Layer>, Box<dyn Error>> {
    let layers = console_compositor::read(console_compositor::Layers, text)?;

    Ok(layers)
  }

  #[test]
  fn the_wallpaper_and_the_bar_are_not_in_front_of_the_wallpaper() -> Result<(), Box<dyn Error>> {
    let layers = layers_from(NOTHING_UP)?;

    assert_eq!(something_over_it(&layers), Ok(Covered::No));

    Ok(())
  }

  #[test]
  fn the_home_screen_is_the_desktop_and_not_something_in_front_of_it()
  -> Result<(), Box<dyn Error>> {
    let home = layers_from(
      r#"{"eDP-1":{"levels":{
            "0":[{"namespace":"awww-daemon","h":800}],
            "1":[{"namespace":"console-home","h":760}],
            "2":[{"namespace":"console-bar","h":40}]}}}"#,
    )?;

    assert_eq!(something_over_it(&home), Ok(Covered::No));

    Ok(())
  }

  #[test]
  fn a_card_opened_from_the_home_screen_is() -> Result<(), Box<dyn Error>> {
    let card = layers_from(
      r#"{"eDP-1":{"levels":{
            "0":[{"namespace":"awww-daemon","h":800}],
            "1":[{"namespace":"console-home","h":760}],
            "3":[{"namespace":"home-square","h":760}]}}}"#,
    )?;

    assert_eq!(something_over_it(&card), Ok(Covered::Yes));

    Ok(())
  }

  #[test]
  fn a_card_that_has_gone_away_is_not_in_front_of_anything() -> Result<(), Box<dyn Error>> {
    let gone = layers_from(
      r#"{"eDP-1":{"levels":{
            "0":[{"namespace":"awww-daemon","h":800}],
            "1":[{"namespace":"console-home","h":760}],
            "3":[{"namespace":"home-square","h":0}]}}}"#,
    )?;

    assert_eq!(something_over_it(&gone), Ok(Covered::No));

    Ok(())
  }

  #[test]
  fn a_menu_is_in_front_of_it() -> Result<(), Box<dyn Error>> {
    let menu = layers_from(
      r#"{"eDP-1":{"levels":{
            "0":[{"namespace":"awww-daemon"}],
            "2":[{"namespace":"console-bar"}],
            "3":[{"namespace":"wofi"}]}}}"#,
    )?;

    assert_eq!(something_over_it(&menu), Ok(Covered::Yes));

    Ok(())
  }

  #[test]
  fn anything_this_has_never_heard_of_is_in_front_of_it() -> Result<(), Box<dyn Error>> {
    let new_thing = layers_from(
      r#"{"eDP-1":{"levels":{
            "0":[{"namespace":"awww-daemon"}],
            "3":[{"namespace":"something-written-next-year"}]}}}"#,
    )?;

    assert_eq!(something_over_it(&new_thing), Ok(Covered::Yes));

    Ok(())
  }

  #[test]
  fn a_window_or_a_layer_opening_is_worth_waking_up_for() {
    assert_eq!(
      worth_waking_for("openwindow>>a4f,3,alacritty,Alacritty"),
      Ok(Worth::Waking)
    );
    assert_eq!(worth_waking_for("closewindow>>a4f"), Ok(Worth::Waking));
    assert_eq!(worth_waking_for("openlayer>>wofi"), Ok(Worth::Waking));
    assert_eq!(worth_waking_for("closelayer>>wofi"), Ok(Worth::Waking));
    assert_eq!(worth_waking_for("workspacev2>>3,3"), Ok(Worth::Waking));
  }

  #[test]
  fn a_mouse_moving_is_not() {
    assert_eq!(
      worth_waking_for("activelayout>>keyboard,English"),
      Ok(Worth::Ignoring)
    );
    assert_eq!(worth_waking_for("mousemove>>640,400"), Ok(Worth::Ignoring));
    assert_eq!(worth_waking_for(""), Ok(Worth::Ignoring));
  }
}
