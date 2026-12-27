//! Whether anything is in front of the wallpaper.
//!
//! A moving picture behind a window is a picture no one is looking at, and it
//! costs the same as one someone is. So the movement is put away while there
//! is anything over it: the daemon is handed the still instead, which is one
//! frame that lasts for ever, and that is a process asleep in `poll()` rather
//! than one drawing.
//!
//! Put away rather than paused, because the wallpaper daemon has no pause. It
//! plays what it was given, so what it is given is the thing that changes.
//!
//! And put away late rather than at once. A daemon handed a file starts it at the
//! first frame, so swapping in the still and back again is a picture that begins
//! over rather than one that carries on. `console-wallpaper` waits out anything
//! that is about to go away again; this only answers whether the wallpaper is
//! covered now.
//!
//! Two things can be in front, and both count.
//!
//! A window. One window per workspace and nothing floats, so the wallpaper is
//! covered exactly when the workspace being looked at holds one, and that is a
//! number the compositor already keeps.
//!
//! A menu, a panel, the guide or the on-screen keyboard. None of those is a
//! window; they are layer surfaces, and the compositor lists them separately.
//! What is asked about them is not which they are but whether they are there at
//! all, and the list of what is allowed to be behind is `console_onscreen`'s.
//!
//! It was this crate's own, and it was three names long: the wallpaper daemon,
//! the bar and the strip under it. The home screen is a layer surface too, it
//! is transparent, and it is up whenever the workspace holds no window -- which
//! is every moment someone can see the wallpaper at all. So this said covered
//! with nothing over it, the daemon was handed the still, and the moving
//! picture never played. Not a picture that broke: one that was never asked
//! for, by a list that had not been told the home screen exists.
//!
//! Which is the argument for not keeping one here. Said in the crate that
//! already owns what is on the screen, a surface added next year is behind or
//! in front for every program at once, and this one cannot fall behind the
//! daemon's answer again.

use console_compositor::events::CompositorEvent;
use console_compositor::socket::Connection;
use console_compositor::{ActiveWorkspace, Layers};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_onscreen::{Over, over_the_desktop};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Notified {
  #[default]
  NotYet,
  Already,
}

pub use console_onscreen::SYSTEM_SURFACES;

pub fn holds_a_window(front: Option<&console_compositor::Workspace>) -> Result<Covered, Never> {
  Ok(match front {
    Some(front_2) => match front_2.windows {
      Some(0) => Covered::No,
      Some(_held) => Covered::Yes,
      None => Covered::Yes,
    },
    None => Covered::Yes,
  })
}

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
  let reply = console_compositor::ask_together(ActiveWorkspace, Layers).run(compositor);
  let (front, layers) = match reply {
    Ok(workspace_and_layers) => workspace_and_layers,
    Err(why) => return stayed(told, &why),
  };
  *told = Notified::NotYet;
  let Ok(window) = holds_a_window(front.as_ref());
  let Ok(over) = something_over_it(&layers);

  covered(window, over)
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

fn covered(window: Covered, over: Covered) -> Result<Covered, Never> {
  Ok(match (window, over) {
    (Covered::No, Covered::No) => Covered::No,
    (Covered::Yes, _) | (_, Covered::Yes) => Covered::Yes,
  })
}

pub fn worth_waking_for(line: &str) -> Result<Worth, Never> {
  let stirred = console_compositor::events::read(line)?;

  Ok(match stirred {
    CompositorEvent::WindowOpened(_)
    | CompositorEvent::WindowClosed(_)
    | CompositorEvent::WindowMoved
    | CompositorEvent::WindowFilled
    | CompositorEvent::LayerOpened
    | CompositorEvent::LayerClosed
    | CompositorEvent::WorkspaceChanged => Worth::Waking,
    CompositorEvent::WindowRenamed(_)
    | CompositorEvent::WindowFloated
    | CompositorEvent::WindowPinned
    | CompositorEvent::ScreenFocused
    | CompositorEvent::WindowFocused
    | CompositorEvent::ConfigurationReloaded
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

  fn front(text: &str) -> Result<Option<console_compositor::Workspace>, Box<dyn Error>> {
    let front = console_compositor::read(ActiveWorkspace, text)?;

    Ok(front)
  }

  fn layers_from(text: &str) -> Result<Vec<console_compositor::Layer>, Box<dyn Error>> {
    let layers = console_compositor::read(Layers, text)?;

    Ok(layers)
  }

  #[test]
  fn a_workspace_with_a_window_on_it_covers_the_wallpaper() -> Result<(), Box<dyn Error>> {
    let one = front(r#"{"id":3,"name":"3","windows":1}"#)?;
    let two = front(r#"{"id":3,"name":"3","windows":2}"#)?;

    assert_eq!(holds_a_window(one.as_ref()), Ok(Covered::Yes));
    assert_eq!(holds_a_window(two.as_ref()), Ok(Covered::Yes));

    Ok(())
  }

  #[test]
  fn an_empty_workspace_does_not() -> Result<(), Box<dyn Error>> {
    let workspace = front(r#"{"id":1,"name":"1","windows":0}"#)?;

    assert_eq!(holds_a_window(workspace.as_ref()), Ok(Covered::No));

    Ok(())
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
  fn a_workspace_that_counts_nothing_is_taken_as_covered() -> Result<(), Box<dyn Error>> {
    let workspace = front(r#"{"id":1}"#)?;

    assert_eq!(holds_a_window(workspace.as_ref()), Ok(Covered::Yes));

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
