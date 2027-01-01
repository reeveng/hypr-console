//! The wallpaper is painted, and it is one of the pictures the table names.
//!
//! Two things put something on this screen and the check is different for each.
//! `console-paper.service` brings the wallpaper daemon up and fills the screen
//! with the deepest ground, which is all a machine with no pressed pictures ever
//! shows. `console-wallpaper` then paints a picture over it, which is what the
//! device shows and what the nested desktop has nothing to show.
//!
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_operating_system_atomic_writes::LocalFiles;
use console_core_geometry::Point;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_test_stages::Error;
use console_test_stages::checking::{Body, Check, CheckResult, Why, cannot, expect_ready, same};
use console_test_stages::desktop::{Desktop, Installed};
use console_test_stages::device::{A_MOMENT, Device, Ready};

use crate::Unchecked;

const NO_DIGITS_THERE: &str = "";

const NOTHING_SAID: &str = "";

const WITHIN: i32 = 4;

const LOOKING: u32 = 6;

pub const WALLPAPER: Check = Check {
  name: "150-the-wallpaper",
  about: "The wallpaper is painted, and it is one of the pictures the table names.",
  feature: "wallpaper",
  since: "2026-08-28",
  bodies: &[Body::Desktop(desktop), Body::Device(device)],
};

pub fn picture_names() -> Result<Vec<String>, Unchecked> {
  let Ok(root) = console_test_stages::root();

  let at = root.join("theme/sky.toml");
  let said =
    LocalFiles::run(console_operating_system_atomic_writes::read_text(&at)).map_err(Unchecked::Machine)?;
  let table: console_wallpaper::choose::Set =
    toml::from_str(&said).map_err(Unchecked::Unparsed)?;
  Ok(
    table
      .pictures
      .into_iter()
      .map(|picture| picture.name)
      .collect(),
  )
}

pub fn ground() -> Result<String, Unchecked> {
  let Ok(colors) = console_test_stages::palette::palette();

  colors.get("night").cloned().ok_or_else(|| {
    Unchecked::NoGround(std::path::PathBuf::from(
      console_test_stages::palette::SPENT,
    ))
  })
}

pub trait Viewport {
  fn background(&mut self) -> Result<String, Error>;

  fn patch(&mut self, at: Point<f64>) -> Result<String, Error>;
}

impl Viewport for Desktop {
  fn background(&mut self) -> Result<String, Error> {
    Desktop::background(self)
  }

  fn patch(&mut self, at: Point<f64>) -> Result<String, Error> {
    Desktop::patch(self, at)
  }
}

impl Viewport for Device<'_> {
  fn background(&mut self) -> Result<String, Error> {
    Device::background(self)
  }

  fn patch(&mut self, at: Point<f64>) -> Result<String, Error> {
    Device::patch(self, at)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shade {
  Same,
  Other,
}

impl From<bool> for Shade {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Same,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shades<'a> {
  pub one: &'a str,
  pub other: &'a str,
}

pub fn near(shades: Shades<'_>) -> Result<Shade, Never> {
  let Shades { one, other } = shades;
  let band = |said: &str, at: u32| {
    let Ok(at_2) = console_core_number_conversion::index(at);
    let two = match said.get(at_2..at_2.within_limits_add(2)) {
      Some(two) => two,
      None => NO_DIGITS_THERE,
    };

    i32::from_str_radix(two, 16)
  };
  let alike = (0..3u32)
    .map(|band_2| band_2.within_limits_multiply(2))
    .all(|at| match (band(one, at), band(other, at)) {
      (Ok(one_2), Ok(other_2)) => one_2.within_limits_subtract(other_2).abs() <= WITHIN,
      _ => false,
    });

  Ok(Shade::from(alike))
}

pub fn grounded(screen: &mut impl Viewport) -> CheckResult {
  let ground = ground()?;
  let behind = screen.background()?;
  let Ok(near) = near(Shades {
    one: &behind,
    other: &ground,
  });

  same(&near, &Shade::Same, || {
    format!("the screen is #{behind} where the unit fills it with #{ground}")
  })
}

pub fn showing_a_picture(said: &str, names: &[String]) -> Result<String, Unchecked> {
  let path = picture_path(said)?;
  let named = path
    .rsplit('/')
    .next()
    .and_then(|file| file.strip_suffix(".webp"));
  let name = match named {
    Some(file) => match file.strip_suffix(".still") {
      Some(still) => still,
      None => file,
    },
    None => NOTHING_SAID,
  };

  names
    .iter()
    .find(|&candidate| candidate == name)
    .map(|_| path.to_string())
    .ok_or_else(|| Unchecked::NotInTheTable(path.to_string(), names.to_vec()))
}

fn picture_path(said: &str) -> Result<&str, Unchecked> {
  said
    .rsplit_once("image: ")
    .map(|(_, path)| path.trim())
    .reject(|path| path.is_empty())
    .ok_or_else(|| {
      let showing = match said.trim() {
        "" => "nothing",
        text => text,
      };

      Unchecked::ShowingInstead(showing.to_string())
    })
}

fn desktop(stage: &mut Desktop) -> CheckResult {
  let Ok(paper) = console_device_internal_programs::InternalProgram::Paper.name();
  let Ok(installed) = stage.installed(paper);

  match installed {
    Installed::No => cannot("console-paper is not installed on this machine"),
    Installed::Yes => grounded(stage),
  }
}

fn device(stage: &mut Device) -> CheckResult {
  let picture = device_picture(stage)?;
  let clear = empty_workspace(stage)?;
  let () = expect_ready(clear, || {
    "could not get to a workspace with nothing on it".to_string()
  })?;
  let ground = ground()?;
  let behind = stage.background()?;
  let Ok(near) = near(Shades {
    one: &behind,
    other: &ground,
  });

  same(&near, &Shade::Other, || {
    format!(
      "the daemon says it is showing {picture}, but the screen is still #{behind}, which \
             is the color the unit fills it with before anything is chosen."
    )
  })
}

fn device_picture(stage: &mut Device) -> core::result::Result<String, Why> {
  let names = picture_names()?;
  let said = stage.wallpaper()?;
  let picture = showing_a_picture(&said, &names)?;
  Ok(picture)
}

fn empty_workspace(stage: &mut Device) -> Result<Ready, Why> {
  let mut clear = Ready::NotYet;

  for _ in 0..LOOKING {
    let Ok(here) = stage.windows_here();

    match here {
      0 => {
        clear = Ready::Yes;
        break;
      }
      _ => {}
    }

    let Ok(was) = stage.workspace();
    let Ok(()) = stage.press("r1");
    let Ok(_) = stage.changed(Device::workspace, &was, A_MOMENT);
  }

  Ok(clear)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_color_the_encoder_moved_is_still_the_color() {
    assert_eq!(
      near(Shades {
        one: "65647f",
        other: "656580"
      }),
      Ok(Shade::Same)
    );
    assert_eq!(
      near(Shades {
        one: "65647f",
        other: "302937"
      }),
      Ok(Shade::Other)
    );
  }

  #[test]
  fn the_still_of_a_picture_the_table_names_is_a_picture_the_table_names() -> Result<(), Unchecked>
  {
    let names = vec!["campfire".to_string(), "lazy-river".to_string()];
    let said =
      "eDP-1: currently displaying: image: /usr/share/backgrounds/console/campfire.still.webp";

    showing_a_picture(said, &names)?;
    Ok(())
  }

  #[test]
  fn a_picture_the_table_does_not_name_is_a_failure() {
    let names = vec!["campfire".to_string()];
    let said = "eDP-1: currently displaying: image: /usr/share/backgrounds/console.webp";
    let fault = showing_a_picture(said, &names).expect_err("not in the table");
    assert!(fault.to_string().contains("console.webp"), "{fault}");
  }

  #[test]
  fn a_daemon_showing_no_picture_is_a_failure_that_says_so() {
    let names = vec!["campfire".to_string()];

    for said in [
      "",
      "no daemon is running",
      "eDP-1: currently displaying: color: #110b12",
    ] {
      let fault = showing_a_picture(said, &names).expect_err("no picture");
      assert!(fault.to_string().contains("showing"), "{fault}");
    }
  }

  #[test]
  fn the_ground_is_the_color_the_unit_fills_the_screen_with() -> Result<(), Unchecked> {
    let ground = ground()?;

    assert_eq!(ground.len(), 6, "{ground:?}");
    assert!(
      ground.chars().all(|digit| digit.is_ascii_hexdigit()),
      "{ground:?}"
    );

    Ok(())
  }

  #[test]
  fn the_table_names_some_pictures() -> Result<(), Unchecked> {
    let names = picture_names()?;

    assert!(!names.is_empty(), "theme/sky.toml names no pictures");

    Ok(())
  }
}
