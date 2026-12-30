//! The screen this desktop is standing on, asked of the machine and read out of
//! the compositor's file when there is no machine to ask.
//!
//! Three numbers -- the mode, the density and the quarter turn -- were written
//! down in four places: the tool that nests the desktop, the one that draws the
//! wallpaper, a test, and a comment. This is the one place they are spelled.
//!
//! They were read out of `hyprland.lua` alone, which is a file in this
//! repository, which made the panel a fact about the tree rather than about the
//! machine. That is right for exactly one machine. So [`shown`] is the screen
//! the compositor says it is actually driving -- the same reading
//! `console-test-stages` had written for itself against the device over ssh --
//! and [`declared`] is the tree's own answer, which is what a laptop building a
//! picture for a screen it cannot see still has to stand on.
//!
//! How dense the desktop is drawn is not one of the three either, and it is the
//! other half of installing this anywhere. A density is meaningless on its own:
//! what a person is choosing is how much of the desktop a window sees, and
//! [`Canvas`] is that -- the points across that the panel is cut into, with the
//! scale falling out of the panel's own width. [`DRAWN_AT`] is the canvas every
//! surface here was drawn and measured at, so it is the one number in this that
//! is about the desktop rather than about a screen.
//!
//! What a panel is mounted like is not one of the three. It is derived:
//! [`Mounted`] says a panel whose native mode is taller than it is wide is one
//! someone screwed in sideways, which is what the Legion Go's 1600x2560 eDP is
//! and what no laptop's is. A desktop that has to be told that in a file per
//! machine is a desktop no one can install on a machine no one here owns. The
//! arithmetic of a turn is `console-core-screen-orientation`'s, and this crate
//! only says which screen it is asked about.
//!
//! A test environment that is not the shape, the size or the density of the
//! thing it stands in for is a test environment that agrees with you. The
//! wallpaper was drawn portrait into a landscape screen for its whole life and
//! nothing said so.

pub mod kernel;

use console_compositor::{HyprctlError, Monitor, socket::Connection};
use console_core_atomic_writes::Effect;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, whole_u32};

pub use console_compositor::LocalCompositor;
pub use console_compositor::lua::Undeclared;
pub use console_core_screen_orientation::{Mounted, ParseError, Shape, Transform};

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the compositor reports scale as a dimensionless ratio of physical pixels to logical pixels"
  )
)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
  pub mode: Size<u32>,
  pub refresh: u32,
  pub scale: f64,
  pub transform: Transform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OffScreen {
  pub at: Point<u32>,
  pub room: Size<u32>,
}

#[doc = "Absolute input includes both endpoints. The far corner maps to the device maximum."]
pub fn logical_position(at: Point<u32>, room: Size<u32>) -> Result<Point<u32>, OffScreen> {
  use console_core_arithmetic::checked_in;
  let outside = OffScreen { at, room };
  let x = checked_in(at.x, ..=room.width).map_err(|_| outside)?;
  let y = checked_in(at.y, ..=room.height).map_err(|_| outside)?;
  Ok(Point { x, y })
}

pub const CONFIGURATION: &str = "files/home/@user@/.config/console/hypr/hyprland.lua";

pub fn from_hyprland_config() -> Result<Screen, Undeclared> {
  Screen::read(DECLARED)
}

const DECLARED: &str =
  include_str!("../../../files/home/@user@/.config/console/hypr/hyprland.lua");

impl Screen {
  pub fn read(lua: &str) -> Result<Self, Undeclared> {
    let screen = console_compositor::lua::ScreenDeclaration::read(lua)?;

    Ok(Self {
      mode: screen.mode,
      refresh: screen.refresh,
      scale: screen.scale.0,
      transform: screen.transform,
    })
  }

  pub fn pixels(&self) -> Result<Size<u32>, Never> {
    self.transform.picture_size(self.mode)
  }

  pub fn on_the_panel(&self, at: Point<u32>) -> Result<Point<u32>, Never> {
    let Ok(room) = self.logical();
    let share = Point {
      x: f64::from(at.x) / f64::from(room.width.max(1)),
      y: f64::from(at.y) / f64::from(room.height.max(1)),
    };
    let Ok(on_the_panel) = self.transform.onto_panel(share);

    let Ok(across) = whole_u32(on_the_panel.x * f64::from(self.mode.width));
    let Ok(down) = whole_u32(on_the_panel.y * f64::from(self.mode.height));

    Ok(Point { x: across, y: down })
  }

  pub fn logical(&self) -> Result<Size<u32>, Never> {
    self.logical_at(self.scale)
  }

  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "scale is a dimensionless ratio of physical pixels to logical pixels, including caller-selected scale previews"
    )
  )]
  pub fn logical_at(&self, scale: f64) -> Result<Size<u32>, Never> {
    let Ok(pixels) = self.pixels();

    let Ok(wide) = whole_u32(f64::from(pixels.width) / scale);
    let Ok(tall) = whole_u32(f64::from(pixels.height) / scale);

    Ok(Size {
      width: wide,
      height: tall,
    })
  }

  pub fn cut_to(&self, room: Size<u32>) -> Result<f64, Never> {
    let Ok(pixels) = self.pixels();

    let fits = (f64::from(room.width) / f64::from(pixels.width))
      .min(f64::from(room.height) / f64::from(pixels.height))
      .min(1.0);

    Ok(self.scale * fits)
  }
}

impl Screen {
  pub fn shape(&self) -> Result<Shape, Never> {
    let Ok(pixels) = self.pixels();

    Shape::of(pixels)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Canvas(pub u32);

pub const DRAWN_AT: Canvas = Canvas(1024);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fits {
  OnThePanel,
  WiderThanThePanel,
}

impl Canvas {
  pub fn scale_on(self, screen: &Screen) -> Result<f64, Never> {
    let Ok(pixels) = screen.pixels();

    Ok(f64::from(pixels.width) / f64::from(self.0.max(1)))
  }

  pub fn fits(self, screen: &Screen) -> Result<Fits, Never> {
    let Ok(pixels) = screen.pixels();

    Ok(match self.0.cmp(&pixels.width) {
      core::cmp::Ordering::Greater => Fits::WiderThanThePanel,
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => Fits::OnThePanel,
    })
  }
}

pub const INTERNAL: &str = "eDP";

pub fn panel(monitors: &[Monitor]) -> Result<Option<&Monitor>, Never> {
  preferred(monitors, |monitor| &monitor.named)
}

fn preferred<T>(panels: &[T], name: impl Fn(&T) -> &str) -> Result<Option<&T>, Never> {
  let internal = panels
    .iter()
    .find_map(|panel| name(panel).strip_prefix(INTERNAL).map(|_| panel));
  Ok(internal.or_else(|| panels.first()))
}

pub fn from_monitor(monitor: &Monitor) -> Result<Option<Screen>, Never> {
  Ok(monitor.size.and_then(|(wide, tall)| {
    let refresh = monitor.refresh?;

    let scale = monitor.scale?;

    let turn = monitor.transform?;

    let transform = match Transform::of(turn) {
      Ok(transform) => transform,
      Err(_flipped_or_no_transform_at_all) => return None,
    };

    let Ok(across) = fitted::<i64, u32>(wide);
    let Ok(down) = fitted::<i64, u32>(tall);
    let Ok(refresh_2) = whole_u32(refresh);

    Some(Screen {
      mode: Size {
        width: across,
        height: down,
      },
      refresh: refresh_2,
      scale,
      transform,
    })
  }))
}

pub fn shown(monitors: &[console_compositor::Monitor]) -> Result<Option<Screen>, Never> {
  let Ok(panel) = panel(monitors);

  match panel {
    Some(panel_2) => from_monitor(panel_2),
    None => Ok(None),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn here<Dependency: Connection>() -> impl Effect<Option<Screen>, HyprctlError, Dependency> {
  |compositor: &mut Dependency| {
    let found = driving_here().run(compositor)?;
    Ok(found.map(|(_name, screen)| screen))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn driving_here<Dependency: Connection>()
-> impl Effect<Option<(String, Screen)>, HyprctlError, Dependency> {
  |compositor: &mut Dependency| {
    let monitors = console_compositor::ask(console_compositor::Monitors).run(compositor)?;
    let Ok(selected) = named_screen(&monitors);
    Ok(selected)
  }
}

fn named_screen(monitors: &[Monitor]) -> Result<Option<(String, Screen)>, Never> {
  let Ok(found) = panel(monitors);

  let found_3 = match found {
    Some(found_2) => found_2,
    None => return Ok(None),
  };

  let Ok(screen) = from_monitor(found_3);

  Ok(screen.map(|screen_2| (found_3.named.clone(), screen_2)))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use std::error::Error;

  const HANDHELD: &str = r#"[{"name":"eDP-1","width":1600,"height":2560,"refreshRate":144.0,
        "scale":2.5,"transform":1}]"#;

  const LAPTOP: &str = r#"[{"name":"eDP-1","width":1920,"height":1200,"refreshRate":60.003,
        "scale":1.0,"transform":0}]"#;

  const A_SCREEN_AND_THE_PANEL: &str = r#"[{"name":"DP-3","width":3840,"height":2160,
        "refreshRate":60.0,"scale":1.5,"transform":0},{"name":"eDP-1","width":1920,"height":1200,
        "refreshRate":60.003,"scale":1.0,"transform":0}]"#;

  fn monitors(said: &str) -> Result<Vec<console_compositor::Monitor>, Box<dyn Error>> {
    let monitors = console_compositor::read(console_compositor::Monitors, said)?;

    Ok(monitors)
  }

  fn screen_from(said: &str) -> Result<Screen, Box<dyn Error>> {
    let monitors = monitors(said)?;
    let Ok(shown) = shown(&monitors);
    let screen = shown.ok_or("the compositor named a monitor and this read nothing off it")?;

    Ok(screen)
  }

  fn size((width, height): (u32, u32)) -> Result<Size<u32>, Never> {
    Ok(Size { width, height })
  }

  fn point((x, y): (u32, u32)) -> Result<Point<u32>, Never> {
    Ok(Point { x, y })
  }

  const HANDHELD_SCREEN: Screen = Screen {
    mode: Size {
      width: 1600,
      height: 2560,
    },
    refresh: 144,
    scale: 2.5,
    transform: Transform::Degrees90,
  };

  const LAPTOP_SCREEN: Screen = Screen {
    mode: Size {
      width: 1920,
      height: 1200,
    },
    refresh: 60,
    scale: 1.0,
    transform: Transform::Normal,
  };

  #[test]
  fn the_screen_this_device_has_is_read() -> Result<(), Box<dyn Error>> {
    let screen = from_hyprland_config()?;
    let Ok(turned) = size((2560, 1600));

    assert_eq!(screen.pixels(), Ok(turned));
    assert_eq!(
      screen.transform,
      Transform::Degrees90,
      "the panel is mounted portrait and turned"
    );

    Ok(())
  }

  #[test]
  fn the_seed_reads_a_finger_through_the_quarter_it_draws_the_seed_screen_at()
  -> Result<(), Box<dyn Error>> {
    let screen = from_hyprland_config()?;
    let Ok(number) = screen.transform.number();
    let said = format!("transform = {number}");
    let (_, from_touch) = DECLARED
      .split_once("touchdevice")
      .ok_or("the seed says how a touch is read")?;

    assert!(
      from_touch.contains(&said),
      "the seed draws at {number} and reads a finger at something else"
    );

    let (before_dofile, _) = DECLARED
      .split_once("pcall(dofile")
      .ok_or("the seed reads the machine's own block")?;

    assert!(
      before_dofile.contains("touchdevice"),
      "the machine's own block is read first, so the seed's quarter outlives it"
    );

    Ok(())
  }

  #[test]
  fn a_finger_lands_where_the_picture_says_it_should() {
    let Ok(finger) = point((204, 151));
    let Ok(landed) = point((378, 2050));
    let Ok(top_left) = point((0, 0));
    let Ok(bottom_left) = point((0, 2560));
    let Ok(bottom_right) = point((1024, 640));
    let Ok(top_right) = point((1600, 0));

    assert_eq!(HANDHELD_SCREEN.on_the_panel(finger), Ok(landed));
    assert_eq!(
      HANDHELD_SCREEN.on_the_panel(top_left),
      Ok(bottom_left),
      "the top left of the picture"
    );
    assert_eq!(
      HANDHELD_SCREEN.on_the_panel(bottom_right),
      Ok(top_right),
      "the bottom right"
    );
  }

  #[test]
  fn a_screen_that_is_not_turned_leaves_a_finger_where_it_was() {
    let upright = Screen {
      transform: Transform::Normal,
      ..HANDHELD_SCREEN
    };
    let Ok(room) = upright.logical();
    let Ok(top_left) = point((0, 0));
    let Ok(far_corner) = point((room.width, room.height));
    let Ok(on_the_panel) = point((1600, 2560));

    assert_eq!(upright.on_the_panel(top_left), Ok(top_left));
    assert_eq!(upright.on_the_panel(far_corner), Ok(on_the_panel));
  }

  #[test]
  fn every_turn_puts_the_corner_somewhere_of_its_own() {
    let Ok(top_left) = point((0, 0));
    let corners: Vec<Point<u32>> = console_core_screen_orientation::EVERY
      .into_iter()
      .map(|transform| {
        let Ok(corner) = Screen {
          transform,
          ..HANDHELD_SCREEN
        }
        .on_the_panel(top_left);

        corner
      })
      .collect();

    for (at, corner) in corners.iter().enumerate() {
      for other in corners.iter().skip(at.within_limits_add(1)) {
        assert_ne!(
          corner, other,
          "two turns put the top left corner in one place"
        );
      }
    }
  }

  #[test]
  fn the_shape_a_screen_stands_in_is_the_picture_and_not_the_mounting() {
    let portrait = HANDHELD_SCREEN;
    let laptop = LAPTOP_SCREEN;

    assert_eq!(
      portrait.shape(),
      Ok(Shape::Wider),
      "a sideways panel at its quarter is wide"
    );
    assert_eq!(
      Screen {
        transform: Transform::Degrees270,
        ..portrait
      }
      .shape(),
      Ok(Shape::Wider),
      "the other quarter"
    );
    assert_eq!(
      Screen {
        transform: Transform::Normal,
        ..portrait
      }
      .shape(),
      Ok(Shape::Taller)
    );
    assert_eq!(
      Screen {
        transform: Transform::Degrees180,
        ..portrait
      }
      .shape(),
      Ok(Shape::Taller),
      "upside down"
    );
    assert_eq!(laptop.shape(), Ok(Shape::Wider));
    assert_eq!(
      Screen {
        transform: Transform::Degrees90,
        ..laptop
      }
      .shape(),
      Ok(Shape::Taller)
    );
  }

  #[test]
  fn input_positions_reach_the_far_edge_without_overflowing() {
    let room = Size {
      width: u32::MAX,
      height: 10,
    };
    let corner = Point {
      x: room.width,
      y: room.height,
    };
    assert_eq!(logical_position(corner, room), Ok(corner));
    let at = Point { x: 0, y: 11 };
    assert_eq!(logical_position(at, room), Err(OffScreen { at, room }));
  }

  #[test]
  fn a_picture_of_a_turned_screen_is_the_mode_the_other_way_round() {
    let Ok(turned) = size((2560, 1600));
    let Ok(upright) = size((1600, 2560));

    assert_eq!(HANDHELD_SCREEN.pixels(), Ok(turned));
    assert_eq!(
      Screen {
        transform: Transform::Normal,
        ..HANDHELD_SCREEN
      }
      .pixels(),
      Ok(upright)
    );
  }

  #[test]
  fn the_desktop_is_laid_out_at_the_density_it_was_told() {
    let Ok(canvas) = size((1024, 640));

    assert_eq!(HANDHELD_SCREEN.logical(), Ok(canvas));
  }

  #[test]
  fn cutting_to_a_screen_it_already_fits_on_gives_up_nothing() {
    let Ok(bigger) = size((3840, 2160));

    assert_eq!(HANDHELD_SCREEN.cut_to(bigger), Ok(2.5));
  }

  #[test]
  fn cutting_to_a_smaller_screen_gives_up_only_the_density() {
    let Ok(smaller) = size((1280, 1600));

    assert_eq!(HANDHELD_SCREEN.cut_to(smaller), Ok(1.25));
  }

  #[test]
  fn a_file_that_declares_no_screen_says_so_rather_than_guessing() {
    assert_eq!(Screen::read("-- nothing here\n"), Err(Undeclared::NoScreen));
  }

  #[test]
  fn a_screen_missing_a_number_names_the_number() {
    assert_eq!(
      Screen::read("hl.monitor({ mode = \"1600x2560@144\", scale = 2.5 })"),
      Err(Undeclared::NoTransform)
    );
  }

  #[test]
  fn the_screen_the_compositor_says_it_is_driving_is_the_one_the_file_declares()
  -> Result<(), Box<dyn Error>> {
    let declared = from_hyprland_config()?;
    let asked = screen_from(HANDHELD)?;

    assert_eq!(
      asked, declared,
      "the device's own panel, asked rather than read"
    );

    Ok(())
  }

  #[test]
  fn a_laptops_panel_is_read_the_same_way_and_is_nothing_like_the_devices()
  -> Result<(), Box<dyn Error>> {
    let screen = screen_from(LAPTOP)?;
    let Ok(mode) = size((1920, 1200));

    assert_eq!(screen.mode, mode);
    assert_eq!(screen.scale, 1.0);
    assert_eq!(screen.transform, Transform::Normal);
    assert_eq!(screen.pixels(), Ok(mode), "nothing is turned");

    Ok(())
  }

  #[test]
  fn the_panel_is_the_built_in_one_and_not_whichever_screen_hyprland_names_first()
  -> Result<(), Box<dyn Error>> {
    let screen = screen_from(A_SCREEN_AND_THE_PANEL)?;
    let Ok(panel) = size((1920, 1200));

    assert_eq!(
      screen.mode, panel,
      "the monitor on the desk is not the panel"
    );

    Ok(())
  }

  #[test]
  fn what_a_sideways_panel_wants_is_the_quarter_turn_the_device_is_set_up_with()
  -> Result<(), Box<dyn Error>> {
    let declared = from_hyprland_config()?;
    let Ok(mounted) = Mounted::of(declared.mode);
    let Ok(transform) = mounted.transform();

    assert_eq!(
      transform, declared.transform,
      "the turn in the compositor's file is the one the panel's own mode asks for, so a \
             machine no one here owns needs no file to say it"
    );

    Ok(())
  }

  #[test]
  fn a_flipped_screen_is_not_read_as_the_turn_under_the_flip() -> Result<(), Box<dyn Error>> {
    let monitors = monitors(
      r#"[{"name":"eDP-1","width":1600,"height":2560,"refreshRate":144.0,"scale":2.5,"transform":5}]"#,
    )?;
    let Ok(shown) = shown(&monitors);

    assert_eq!(shown, None);
    assert_eq!(
      Screen::read(r#"hl.monitor({ mode = "1600x2560@144", scale = 2.5, transform = 5 })"#),
      Err(Undeclared::NotATransform(ParseError::Flipped(5)))
    );

    Ok(())
  }

  #[test]
  fn a_compositor_with_no_monitors_says_so_rather_than_inventing_a_screen()
  -> Result<(), Box<dyn Error>> {
    let monitors = monitors("[]")?;
    let Ok(shown) = shown(&monitors);

    assert_eq!(shown, None);

    Ok(())
  }

  #[test]
  fn a_monitor_missing_half_of_what_a_screen_is_is_not_half_a_screen()
  -> Result<(), Box<dyn Error>> {
    let monitors = monitors(r#"[{"name":"eDP-1","width":1920,"height":1200}]"#)?;
    let Ok(shown) = shown(&monitors);

    assert_eq!(
      shown, None,
      "no refresh, no scale and no transform is not a reading"
    );

    Ok(())
  }

  #[test]
  fn a_canvas_is_the_scale_the_panel_has_to_wear_to_be_that_wide() -> Result<(), Box<dyn Error>> {
    let declared = from_hyprland_config()?;
    let Ok(scale) = DRAWN_AT.scale_on(&declared);

    assert_eq!(
      scale, declared.scale,
      "the device is set up at the canvas it was drawn at"
    );

    Ok(())
  }

  #[test]
  fn the_same_canvas_on_a_laptops_panel_is_a_different_density() {
    let Ok(scale) = DRAWN_AT.scale_on(&LAPTOP_SCREEN);
    let Ok(canvas) = size((1024, 640));

    assert_eq!(scale, 1.875);
    assert_eq!(
      LAPTOP_SCREEN.logical_at(scale),
      Ok(canvas),
      "the canvas, in whole pixels"
    );
  }

  #[test]
  fn a_canvas_wider_than_the_panel_says_so_rather_than_scaling_below_one() {
    let Ok(mode) = size((1280, 800));
    let small = Screen {
      mode,
      ..LAPTOP_SCREEN
    };

    assert_eq!(Canvas(1280).fits(&small), Ok(Fits::OnThePanel));
    assert_eq!(Canvas(1600).fits(&small), Ok(Fits::WiderThanThePanel));
  }
}
