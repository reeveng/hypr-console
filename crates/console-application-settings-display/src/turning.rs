//! Which way up the screen stands.
//!
//! A panel is mounted the way the machine it is screwed into wanted it, and
//! this desktop's is mounted sideways: the transform in the compositor's file
//! is the quarter turn that puts a portrait panel the right way up for
//! someone holding it. So a turn here is a quarter either side of *that*
//! rather than a number of degrees from nothing, which is what lets the same
//! three words mean the same three things on a panel that was mounted upright.
//!
//! Nothing drawn has to be told. Every surface in this repository takes
//! fractions of the screen it is given, and the density is a rung divided into
//! the panel's own width -- so the same eval that turns the screen hands the
//! scale for the width it will have once turned, and the desktop comes back at
//! the size it was asked for in the shape it was asked for.
//!
//! The one thing that is told is the finger. A touch panel reports in its own
//! orientation and the compositor reads it through a quarter of its own, which
//! was written down once for the one way up this device stood -- so the first
//! turn left every press being read at the mounting while the picture stood
//! somewhere else, which is a desktop where a thumb on the bar opens whatever
//! is a quarter turn away from what it is on. [`crate::size::configuration`] says both in
//! one eval, because they are one answer.
//!
//! Which way is left is the one thing here that cannot be settled without the
//! device in someone's hands: [`Turn::Left`] is one quarter on from the
//! mounting and [`Turn::Right`] is three, and if that reads backwards in the
//! hand the two arms swap.
//!
//! [`Turn::Over`] is the half turn, and it is offered because the four a panel
//! can stand at are four and not three. On a handheld it is the way round that
//! puts the sticks where a stand does not foul them; on a panel screwed in
//! upside down it is the only way up that reads at all.

use console_core_never::Never;
use console_core_schema::{Effect, Identity, Schema, Unknown};
use console_core_screen_orientation::{Mounted, Transform};
use console_core_words::Words;
use console_device_screen::Screen;

use crate::screens::{Output, Unnamed};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
#[schema(written)]
pub enum Turn {
  #[words(written = "left")]
  Left,
  #[words(written = "upright")]
  Upright,
  #[words(written = "right")]
  Right,
  #[words(written = "over")]
  Over,
}

pub const EVERY: &[Turn] = Turn::VARIANTS;

impl Turn {
  pub fn from_the_mounting(self) -> Result<Transform, Never> {
    Ok(match self {
      Turn::Left => Transform::Degrees90,
      Turn::Upright => Transform::Normal,
      Turn::Right => Transform::Degrees270,
      Turn::Over => Transform::Degrees180,
    })
  }

  pub fn transform(self, mode: console_core_geometry::Size<u32>) -> Result<Transform, Never> {
    let Ok(mounted) = Mounted::of(mode);
    let Ok(mounting) = mounted.transform();
    let Ok(turned) = self.from_the_mounting();

    mounting.then(turned)
  }

  pub fn of(said: &str) -> Result<Option<Self>, Never> {
    Ok(match Self::SCHEMA.decode_trimmed(said) {
      Ok(turn) => Some(turn),
      Err(Unknown::Encoding | Unknown::Value) => None,
    })
  }
}

pub fn current_turn(screen: &Screen) -> Result<Option<Turn>, Never> {
  let Ok(turn) = Identity::<Transform>::SCHEMA
    .unique_by_key(Turn::VARIANTS, &screen.transform, |turn| {
      let Ok(transform) = turn.transform(screen.mode);
      transform
    })
    .run(&mut ());
  Ok(turn.copied())
}

pub fn rotate(screen: &Screen, turn: Turn) -> Result<Screen, Never> {
  let Ok(transform) = turn.transform(screen.mode);

  Ok(Screen {
    transform,
    ..*screen
  })
}

pub const NAMED: &str = crate::screens::TURN.name;

pub fn at(home: &std::path::Path, panel: Output<'_>) -> Result<std::path::PathBuf, Unnamed> {
  crate::screens::TURN.at(home, panel)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::Size;

  const PANEL: Screen = Screen {
    mode: Size {
      width: 1600,
      height: 2560,
    },
    refresh: 144,
    scale: 2.5,
    transform: Transform::Degrees90,
  };

  const LAPTOP: Screen = Screen {
    mode: Size {
      width: 1920,
      height: 1200,
    },
    refresh: 60,
    scale: 1.0,
    transform: Transform::Normal,
  };

  #[test]
  fn upright_is_the_way_the_panel_is_mounted_and_not_a_transform_of_nothing() {
    let Ok(handheld) = Turn::Upright.transform(PANEL.mode);
    let Ok(desk) = Turn::Upright.transform(LAPTOP.mode);

    assert_eq!(handheld, Transform::Degrees90);
    assert_eq!(desk, Transform::Normal);
  }

  #[test]
  fn a_quarter_either_way_is_a_quarter_either_side_of_the_mounting() {
    let Ok(left) = Turn::Left.transform(PANEL.mode);
    let Ok(right) = Turn::Right.transform(PANEL.mode);

    assert_eq!((left, right), (Transform::Degrees180, Transform::Normal));
  }

  #[test]
  fn the_four_a_panel_can_stand_at_are_four_transforms_and_no_two_the_same() {
    let every: Vec<Transform> = EVERY
      .iter()
      .map(|turn| {
        let Ok(transform) = turn.transform(PANEL.mode);

        transform
      })
      .collect();

    assert_eq!(
      every,
      vec![
        Transform::Degrees180,
        Transform::Degrees90,
        Transform::Normal,
        Transform::Degrees270
      ]
    );

    let Ok(over) = Turn::Over.transform(LAPTOP.mode);

    assert_eq!(
      over,
      Transform::Degrees180,
      "a half turn is a half turn whichever way a panel is mounted"
    );
  }

  #[test]
  fn what_a_screen_is_standing_at_is_the_turn_that_would_put_it_there() {
    for &turn in EVERY {
      let Ok(screen) = rotate(&PANEL, turn);
      let Ok(standing) = current_turn(&screen);

      assert_eq!(standing, Some(turn));
    }
  }

  #[test]
  fn turning_the_panel_a_quarter_makes_the_rung_narrower_than_the_panel_it_was() {
    let Ok(sideways) = rotate(&PANEL, Turn::Upright);
    let Ok(portrait) = rotate(&PANEL, Turn::Left);
    let Ok(was) = crate::size::Size::Normal.scale_on(&sideways);
    let Ok(now) = crate::size::Size::Normal.scale_on(&portrait);

    assert!(
      now < was,
      "a turned panel is narrower, so its rung is a smaller density"
    );
  }
}
