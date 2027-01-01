//! How big everything on the screen is.
//!
//! A rung is how much of the desktop a window sees, and not a density. That is
//! the whole of what changed here, and it is what lets this desktop be put on a
//! panel no one here owns.
//!
//! ## A rung is a canvas, and the density falls out of the panel
//!
//! The five rungs were five densities -- 1.0, 2.0, 2.5, 3.2, 4.0 -- and every
//! one of them was a number about a screen that is 2560 by 1600. 2560 and 1600
//! share 320, the ladder was 320 over a whole number, and a panel that does not
//! share 320 takes some of those rungs and leaves a fraction the compositor
//! warns about and then rounds off on its own: a size someone chooses and does
//! not get.
//!
//! So a rung says how many points across the panel is cut into, and the scale
//! is that divided into the panel's own width. On this device the five come out
//! at exactly the numbers they always were. On a 1920 by 1200 laptop they come
//! out somewhere else and mean the same thing, which is the only way five words
//! can be offered on a machine this repository has never seen.
//!
//! [`console_device_screen::DRAWN_AT`] is Normal, and it is the one number here that is
//! about this desktop rather than about a screen: every surface was drawn and
//! measured at 1024 across. The rungs either side are a quarter apart or so --
//! far enough that changing rung is a change someone meant to make.
//!
//! The bottom rung is the odd one, and it is here on purpose. [`Across::Pixels`]
//! is the panel at its own pixels, whatever that comes to, which on this device
//! is about a third the size everything in this repository was drawn to be read
//! and hit at. It is below what this device is designed for and it is not below
//! what someone else's eyes, or someone else's use of this desktop, might
//! want. So it is offered rather than left out because the machine it was
//! written on does not want it. What it costs is said here and not in the row: a
//! list whose ends argue with themselves is a list no one reads to the bottom
//! of.
//!
//! Five words and no numbers. "2.0" is a number about a compositor; what a
//! person is choosing is how big things are, and the plainest ladder for that is
//! the one anyone would say out loud.
//!
//! ## A panel that cannot wear a rung says so
//!
//! A canvas wider than the panel is a density below one, which is the
//! compositor drawing less than the screen can show. [`Across::fits`] is what
//! answers that, rather than a rung that is offered and does nothing.
//!
//! ## Said to the compositor, not written into its file
//!
//! The compositor's file is this repository's, byte for byte -- `console check`
//! reports it as drift the moment anything on the machine edits it. So the file
//! goes on declaring the size this device is set up as, and a machine standing
//! somewhere else says so under `~/.config/console/screens`, which is no one's
//! to check. Same shape as [`console_night_light_client`], and for the same reason.
//!
//! It is a rung per screen rather than a rung for the machine, and
//! [`crate::screens`] is the argument: a rung is a canvas divided into the
//! panel's own width, so the same word is a different density on every screen
//! it is said about, and the one thing it cannot be is a number the machine
//! holds once.
//!
//! It is also a rung per shape the screen stands in, for the second half of the
//! same sentence. Which of a panel's two sides is its width is what a turn
//! changes, so **Normal** on this handheld held landscape is 1024 points across
//! 2560 pixels and **Normal** stood on its end is 1024 across 1600: the same
//! word, and everything on the screen a third larger. A person who turns the
//! device and then picks a size is not correcting the size they chose for the
//! other way up, they are saying what this way up should be -- so the two are
//! remembered apart, and turning back finds the rung that was chosen there.
//! Two shapes rather than four quarters, because the half turn is the same
//! width as the quarter it is opposite and a rung is only ever about the
//! width.
//!
//! ## The touchscreen turns with it or a finger lands turned
//!
//! A touch panel reports in its own orientation, so the compositor is told
//! which quarter to read it through, and that quarter is the screen's. It was
//! a number in the compositor's file -- right for the one way up this device
//! was ever set up, and left behind the moment the screen could be turned: a
//! desktop standing at a quarter with its touches still read at the mounting
//! is one where every panel answers a press someone did not make. So the
//! touch device is part of describing the screen and goes in the same `eval`,
//! for the same reason the density does.
//!
//! The live change is `hyprctl eval`, and that is not a preference. A
//! Lua-configured compositor answers `hyprctl keyword` with *"keyword can't
//! work with non-legacy parsers. Use eval."*, which is the same trap the
//! `screen.md` note in Orbit describes for `dispatch`: the obvious command
//! every example on the internet gives comes back with a complaint nothing here
//! would have seen, and the only symptom is a setting that does nothing.

use console_core_never::Never;
use console_core_schema::{Effect, Selection, Unknown, select_first};
use console_core_words::Words;
use console_device_screen::{Canvas, DRAWN_AT, Fits, Screen, Shape};

use crate::screens::{Output, Unnamed};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
#[schema(written)]
pub enum Size {
  #[words(written = "tiny")]
  Tiny,
  #[words(written = "smaller")]
  Smaller,
  #[words(written = "normal")]
  Normal,
  #[words(written = "bigger")]
  Bigger,
  #[words(written = "huge")]
  Huge,
}

pub const EVERY: &[Size] = Size::VARIANTS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Across {
  Pixels,
  Points(Canvas),
}

impl Across {
  pub fn scale_on(self, screen: &Screen) -> Result<f64, Never> {
    Ok(match self {
      Across::Pixels => 1.0,
      Across::Points(canvas) => {
        let Ok(scale) = canvas.scale_on(screen);

        scale
      }
    })
  }

  pub fn fits(self, screen: &Screen) -> Result<Fits, Never> {
    match self {
      Across::Pixels => Ok(Fits::OnThePanel),
      Across::Points(canvas) => canvas.fits(screen),
    }
  }
}

impl Size {
  pub fn width(self) -> Result<Across, Never> {
    Ok(match self {
      Size::Tiny => Across::Pixels,
      Size::Smaller => Across::Points(Canvas(1280)),
      Size::Normal => Across::Points(DRAWN_AT),
      Size::Bigger => Across::Points(Canvas(800)),
      Size::Huge => Across::Points(Canvas(640)),
    })
  }

  pub fn scale_on(self, screen: &Screen) -> Result<f64, Never> {
    let Ok(across) = self.width();

    across.scale_on(screen)
  }

  pub fn of(said: &str) -> Result<Option<Self>, Never> {
    Ok(match Self::SCHEMA.decode_trimmed(said) {
      Ok(size) => Some(size),
      Err(Unknown::Encoding | Unknown::Value) => None,
    })
  }
}

pub fn at(
  home: &std::path::Path,
  panel: Output<'_>,
  shape: Shape,
) -> Result<std::path::PathBuf, Unnamed> {
  let Ok(setting) = crate::screens::scale(shape);
  setting.at(home, panel)
}

pub fn current_size(
  monitors: &[console_core_display_modes::Monitor],
) -> Result<Option<Size>, Never> {
  let Ok(shown) = console_device_screen::shown(monitors);

  let screen = match shown {
    Some(screen) => screen,
    None => return Ok(None),
  };

  for_screen(&screen)
}

pub(crate) fn for_screen(screen: &Screen) -> Result<Option<Size>, Never> {
  let Ok(exact) = matching_size(screen, Alignment::Exact);

  match exact {
    Some(size) => Ok(Some(size)),
    None => matching_size(screen, Alignment::PixelAligned),
  }
}

#[derive(Clone, Copy)]
enum Alignment {
  Exact,
  PixelAligned,
}

fn matching_size(screen: &Screen, alignment: Alignment) -> Result<Option<Size>, Never> {
  use std::cmp::Ordering;

  select_first(Size::VARIANTS, |&size| {
    move |_: &mut ()| {
      let Ok(scale) = size.scale_on(screen);
      let actual = match alignment {
        Alignment::Exact => scale,
        Alignment::PixelAligned => {
          let mode = (i64::from(screen.mode.width), i64::from(screen.mode.height));
          let requested = console_compositor::setup::OutputScale(scale);
          let Ok(adjusted) = crate::display::pixel_aligned_scale(mode, requested);
          adjusted.0
        }
      };

      Ok(match (actual - screen.scale).abs().partial_cmp(&0.0001) {
        Some(Ordering::Less) => Selection::Take(size),
        Some(Ordering::Equal | Ordering::Greater) | None => Selection::Skip,
      })
    }
  })
  .run(&mut ())
}

#[derive(Clone, Copy)]
pub struct DisplayScale(pub f64);

impl From<f64> for DisplayScale {
  fn from(scale: f64) -> Self {
    Self(scale)
  }
}

pub fn configuration(
  panel: Output<'_>,
  screen: &Screen,
  scale: impl Into<DisplayScale>,
) -> Result<console_compositor::Script, Never> {
  let DisplayScale(ratio) = Into::<DisplayScale>::into(scale);
  console_compositor::MonitorRule {
    output: panel.0,
    size: screen.mode,
    refresh: Some(screen.refresh),
    scale: console_compositor::setup::OutputScale(ratio),
    transform: screen.transform,
  }
  .configuration()
}

#[cfg(test)]
mod tests {
  use super::*;

  type Failure = Box<dyn std::error::Error>;

  fn laptop() -> Result<Screen, Never> {
    Ok(Screen {
      mode: console_core_geometry::Size {
        width: 1920,
        height: 1200,
      },
      refresh: 60,
      scale: 1.0,
      transform: console_device_screen::Transform::Normal,
    })
  }

  fn scales(screen: &Screen) -> Result<Vec<f64>, Never> {
    Ok(
      EVERY
        .iter()
        .map(|size| {
          let Ok(scale) = size.scale_on(screen);

          scale
        })
        .collect(),
    )
  }

  fn current_size_of(text: &str) -> Result<Option<Size>, console_compositor::HyprctlError> {
    let monitors = console_compositor::read(console_compositor::Monitors, text)?;

    let Ok(size) = current_size(&monitors);

    Ok(size)
  }

  fn lua_for(screen: &Screen, at: DisplayScale) -> Result<String, Never> {
    configuration(Output("eDP-1"), screen, at).map(|script| script.to_string())
  }

  fn divides_into_whole_pixels(screen: &Screen) -> Result<(), Never> {
    let Ok(held) = screen.pixels();

    for &size in EVERY {
      let Ok(scale) = size.scale_on(screen);
      let Ok(written) = size.written();

      for side in [held.width, held.height] {
        let logical = f64::from(side) / scale;

        assert_eq!(
          logical.fract(),
          0.0,
          "{written} leaves {side} at {logical}, which is not a whole number of pixels"
        );
      }
    }

    Ok(())
  }

  #[test]
  fn the_offered_sizes_divide_the_panel_into_whole_pixels() -> Result<(), Failure> {
    let screen = console_device_screen::from_hyprland_config()?;
    let Ok(()) = divides_into_whole_pixels(&screen);

    Ok(())
  }

  #[test]
  fn every_rung_divides_a_laptops_panel_into_whole_pixels_too() {
    let Ok(laptop) = laptop();
    let Ok(()) = divides_into_whole_pixels(&laptop);
  }

  #[test]
  fn the_rungs_are_the_numbers_they_always_were_on_this_device() -> Result<(), Failure> {
    let screen = console_device_screen::from_hyprland_config()?;

    assert_eq!(
      scales(&screen),
      Ok(vec![1.0, 2.0, 2.5, 3.2, 4.0]),
      "a canvas said as a density"
    );

    Ok(())
  }

  #[test]
  fn the_same_five_words_are_five_other_densities_on_a_laptop() {
    let Ok(laptop) = laptop();

    assert_eq!(scales(&laptop), Ok(vec![1.0, 1.5, 1.875, 2.4, 3.0]));
  }

  #[test]
  fn a_rung_wider_than_the_panel_is_one_the_panel_cannot_wear() {
    let small = Screen {
      mode: console_core_geometry::Size {
        width: 1280,
        height: 800,
      },
      refresh: 60,
      scale: 1.0,
      transform: console_device_screen::Transform::Normal,
    };

    let Ok(smaller) = Size::Smaller.width();
    let Ok(normal) = Size::Normal.width();

    assert_eq!(
      smaller.fits(&small),
      Ok(Fits::OnThePanel),
      "1280 across on a 1280 panel"
    );
    assert_eq!(normal.fits(&small), Ok(Fits::OnThePanel));

    let Ok(tiny) = Size::Tiny.width();

    assert_eq!(
      tiny.fits(&small),
      Ok(Fits::OnThePanel),
      "the panel's own pixels always fit"
    );
  }

  #[test]
  fn normal_is_the_size_this_device_is_set_up_as() -> Result<(), Failure> {
    let screen = console_device_screen::from_hyprland_config()?;

    assert_eq!(Size::Normal.scale_on(&screen), Ok(screen.scale));

    Ok(())
  }

  #[test]
  fn the_ladder_climbs_and_every_step_is_one_anyone_would_see() -> Result<(), Failure> {
    let screen = console_device_screen::from_hyprland_config()?;
    let Ok(scales) = scales(&screen);

    for (below, above) in scales.iter().zip(scales.iter().skip(1)) {
      assert!(below < above, "{below} is not below {above}");
      assert!(
        above / below > 1.2,
        "{below} and {above} are the same size to an eye"
      );
    }

    Ok(())
  }

  #[test]
  fn the_bottom_of_the_ladder_is_the_panel_at_its_own_pixels() -> Result<(), Failure> {
    let screen = console_device_screen::from_hyprland_config()?;
    let Ok(tiny) = Size::Tiny.scale_on(&screen);
    let Ok(logical) = screen.logical_at(tiny);
    let Ok(scales) = scales(&screen);

    assert_eq!(EVERY.first(), Some(&Size::Tiny));
    assert_eq!(Ok(logical), screen.pixels());
    assert!(
      scales.iter().all(|scale| *scale >= 1.0),
      "a rung below the panel"
    );

    Ok(())
  }

  #[test]
  fn the_rung_being_stood_on_is_read_out_of_what_the_compositor_says() -> Result<(), Failure> {
    let said = r#"[{"name": "eDP-1", "width": 1600, "height": 2560, "refreshRate": 144.0,
            "scale": 2.5, "transform": 1}]"#;

    assert!(matches!(current_size_of(said), Ok(Some(Size::Normal))));
    assert!(matches!(
      current_size_of(&said.replace("2.5", "3.2")),
      Ok(Some(Size::Bigger))
    ));

    Ok(())
  }

  #[test]
  fn the_same_density_is_a_different_rung_on_a_different_panel() -> Result<(), Failure> {
    let said = r#"[{"name": "eDP-1", "width": 1920, "height": 1200, "refreshRate": 60.0,
            "scale": 1.5, "transform": 0}]"#;

    assert!(
      matches!(current_size_of(said), Ok(Some(Size::Smaller))),
      "1280 across on a laptop's panel"
    );
    assert!(
      matches!(current_size_of(&said.replace("1.5", "2.5")), Ok(None)),
      "the device's rung, elsewhere"
    );

    Ok(())
  }

  #[test]
  fn a_density_that_is_none_of_the_five_marks_none_of_them() -> Result<(), Failure> {
    let said = r#"[{"name": "eDP-1", "width": 1600, "height": 2560, "refreshRate": 144.0,
            "scale": 1.75, "transform": 1}]"#;

    assert!(matches!(current_size_of(said), Ok(None)));

    Ok(())
  }

  #[test]
  fn a_screen_whose_panel_is_half_said_stands_on_no_rung_at_all() -> Result<(), Failure> {
    assert!(
      matches!(
        current_size_of(r#"[{"name": "eDP-1", "scale": 2.5}]"#),
        Ok(None)
      ),
      "a density is not a rung until the panel it is on is known"
    );

    let layers = current_size_of(r#"{"eDP-1": {"levels": {}}}"#);
    let nameless = current_size_of(r#"[{"width": 1600, "scale": 2.5}]"#);

    assert!(
      matches!(layers, Err(_not_screens)),
      "an answer about layers is not an answer about screens"
    );
    assert!(
      matches!(nameless, Err(_not_a_screen)),
      "a screen that will not name itself is not a screen"
    );

    Ok(())
  }

  #[test]
  fn the_compositor_is_handed_a_whole_screen_and_not_just_a_number() -> Result<(), Failure> {
    let screen = console_device_screen::from_hyprland_config()?;
    let Ok(bigger) = Size::Bigger.scale_on(&screen);
    let Ok(said) = lua_for(&screen, DisplayScale(bigger));

    assert!(said.contains("transform = 1"), "{said}");
    assert!(said.contains("1600x2560@144"), "{said}");
    assert!(said.contains("scale = 3.2"), "{said}");
    assert!(said.contains("eDP-1"), "{said}");

    Ok(())
  }

  #[test]
  fn the_touchscreen_is_read_through_the_quarter_the_picture_is_drawn_at() -> Result<(), Failure>
  {
    let declared = console_device_screen::from_hyprland_config()?;

    for transform in console_core_screen_orientation::EVERY {
      let screen = Screen {
        transform,
        ..declared
      };
      let Ok(said) = lua_for(&screen, DisplayScale(2.5));
      let Ok(number) = transform.number();

      assert!(
        said.contains("touchdevice"),
        "the finger was not told anything: {said}"
      );
      assert_eq!(
        said.matches(&format!("transform = {number}")).count(),
        2,
        "the screen and the finger on it are at two different quarters: {said}"
      );
    }

    Ok(())
  }

  #[test]
  fn the_two_shapes_a_screen_stands_in_are_two_rungs_and_not_one() {
    let home = std::path::Path::new("/home/ada");
    let wider = at(home, Output("eDP-1"), Shape::Wider);
    let taller = at(home, Output("eDP-1"), Shape::Taller);

    assert_eq!(
      wider,
      Ok(std::path::PathBuf::from(
        "/home/ada/.config/console/screens/eDP-1/scale-wider"
      ))
    );
    assert_ne!(
      wider, taller,
      "a turn would have found the other shape's rung"
    );
  }

  #[test]
  fn the_answer_is_written_down_as_the_rung_it_names() {
    for &size in EVERY {
      let Ok(written) = size.written();

      assert_eq!(Size::of(written), Ok(Some(size)));
    }

    assert_eq!(Size::of("tiny\n"), Ok(Some(Size::Tiny)));
    assert_eq!(Size::of("2.0"), Ok(None));
  }
}
