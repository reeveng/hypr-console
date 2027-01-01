//! How bright the screen is, and what full means on whatever panel this is
//! standing on.
//!
//! The backlight takes a number up to whatever it says its own maximum is, and
//! on this device anything near the top of that range comes back out as
//! nothing: setting it to full turns the light off. So what counts as full is a
//! decision rather than a reading, and it is made once, here. A second opinion
//! about this screen is two numbers that part company the day either of them
//! moves -- which is why the settings panel asked `console-brightness get`
//! rather than reading the file itself, and why it can now ask this instead.
//!
//! The panel is found rather than named. It was
//! `/sys/class/backlight/amdgpu_bl1` written out as a constant, which is this
//! one machine's graphics card and a path that is not there on a machine with
//! Intel graphics or a second GPU. So the directory is walked and the kinds are
//! ranked: `raw` is the driver's own control and is what a compositor and
//! `brightnessctl` reach for, `platform` and `firmware` are the ACPI ones that
//! are there when nothing better is, and a backlight that will not say which it
//! is comes last. `console_core_battery` already reads the
//! batteries this way, for the same reason.
//!
//! The three numbers are proportions of the panel's own maximum rather than
//! counts. They were 64000, 3200 and 6000 against a maximum of 65535, which is
//! about 98 hundredths of it, 5 and 9 -- and a panel whose maximum is 255, as
//! most laptops' are, would have been pinned at full, unable to dim, and
//! stepping by twenty-three times its whole range. On this device they come out
//! within a few units of where they always were, which is nothing anyone can
//! see on a scale of 65535.
//!
//! The ceiling is the one that is a decision rather than arithmetic, and it
//! stays on a panel that does not need it: losing the top two hundredths of a
//! backlight costs no one anything, and one panel here goes dark at full.

use console_core_arithmetic::{
  Percent, Portion, WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply,
  WithinLimitsSubtract,
};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_schema::Integer;
use console_device_locations::Locations;
use console_device_preferences::brightness::{MAXIMUM, MINIMUM, STEP};
use console_device_preferences::{Preference, Profile};
use console_operating_system_atomic_writes::Reader;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
pub use console_operating_system_atomic_writes::{Effect, LocalFiles};

pub const UNDER: &str = "/sys/class/backlight";

pub const PARTS: i64 = 1000;

pub const BRIGHTEST: i64 = 977;

pub const DARKEST: i64 = 49;

pub const ONE_STEP: i64 = 92;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
  minimum: i32,
  maximum: i32,
  step: i32,
}

impl Limits {
  pub fn resolve(profile: &Profile) -> Result<Self, Never> {
    let Ok(minimum) = MINIMUM.resolve(profile);
    let Ok(maximum) = MAXIMUM.resolve(profile);
    let Ok(step) = STEP.resolve(profile);
    Ok(Self {
      minimum,
      maximum,
      step,
    })
  }

  #[must_use = "read the settings from the user's configuration folder"]
  pub fn load<Files: Reader>(folder: &Path) -> impl Effect<Self, Never, Files> {
    move |files: &mut Files| {
      let Ok(profile) = Profile::available(folder).run(files);
      Self::resolve(&profile)
    }
  }
}

impl Default for Limits {
  fn default() -> Self {
    Self {
      minimum: MINIMUM.fallback,
      maximum: MAXIMUM.fallback,
      step: STEP.fallback,
    }
  }
}

#[derive(Clone, Copy)]
pub enum Control {
  Minimum,
  Maximum,
  Step,
}

impl Control {
  pub fn preference(self) -> Result<Preference<Integer>, Never> {
    Ok(match self {
      Self::Minimum => MINIMUM,
      Self::Maximum => MAXIMUM,
      Self::Step => STEP,
    })
  }

  pub fn value(self, limits: Limits) -> Result<i32, Never> {
    Ok(match self {
      Self::Minimum => limits.minimum,
      Self::Maximum => limits.maximum,
      Self::Step => limits.step,
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Kind {
  Raw,
  Platform,
  Firmware,
  Unsaid,
}

impl Kind {
  pub fn parse(said: &str) -> Result<Self, Never> {
    Ok(match said.trim() {
      "raw" => Kind::Raw,
      "platform" => Kind::Platform,
      "firmware" => Kind::Firmware,
      _not_a_kind_a_backlight_says => Kind::Unsaid,
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Top(pub i64);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Panel {
  pub at: PathBuf,
  pub top: i64,
  limits: Limits,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Way {
  Up,
  Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Was(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
  Yes,
  No,
}

pub trait BacklightControl {
  fn write_level(&mut self, at: &Path, level: i64) -> io::Result<()>;
}

impl BacklightControl for LocalFiles {
  fn write_level(&mut self, at: &Path, level: i64) -> io::Result<()> {
    let mut attribute = filesystem::open_kernel_attribute(at).run(self)?;
    attribute.write_all(format!("{level}\n").as_bytes())
  }
}

impl Panel {
  pub fn of(at: PathBuf, top: Top) -> Result<Self, Never> {
    let Top(top_2) = top;

    Ok(Panel {
      at,
      top: top_2.max(1),
      limits: Limits::default(),
    })
  }

  pub fn configured(mut self, limits: Limits) -> Result<Self, Never> {
    self.limits = limits;
    Ok(self)
  }

  pub fn part(&self, thousandths: i64) -> Result<i64, Never> {
    Ok(
      self
        .top
        .within_limits_multiply(thousandths)
        .within_limits_divide(PARTS),
    )
  }

  pub fn ceiling(&self) -> Result<i64, Never> {
    let Ok(maximum) = self.part(i64::from(self.limits.maximum));
    Ok(maximum.max(1))
  }

  pub fn floor(&self) -> Result<i64, Never> {
    let Ok(minimum) = self.part(i64::from(self.limits.minimum));
    Ok(minimum.max(1))
  }

  pub fn step(&self) -> Result<i64, Never> {
    self.part(i64::from(self.limits.step))
  }

  pub fn dimmed(&self) -> Result<i64, Never> {
    self.floor()
  }

  pub fn brightness(&self) -> Result<PathBuf, Never> {
    Ok(self.at.join("brightness"))
  }

  pub fn step_from(&self, now: i64, way: Way) -> Result<i64, Never> {
    let by = match way {
      Way::Up => 1,
      Way::Down => -1,
    };

    self.shifted(now, by)
  }

  pub fn shifted(&self, now: i64, by: i32) -> Result<i64, Never> {
    let Ok(step) = self.stride();
    let Ok(by_2) = console_core_number_conversion::fitted::<i32, i64>(by);
    let Ok(floor) = self.floor();
    let Ok(ceiling) = self.ceiling();

    Ok(
      now
        .within_limits_add(step.within_limits_multiply(by_2))
        .clamp(floor, ceiling),
    )
  }

  pub fn steps(&self) -> Result<std::num::NonZeroU32, Never> {
    let Ok(floor) = self.floor();
    let Ok(ceiling) = self.ceiling();
    let Ok(step) = self.stride();
    let span = ceiling.within_limits_subtract(floor);
    let count = match span
      .within_limits_add(step.within_limits_subtract(1))
      .checked_div(step)
    {
      Some(0) | None => 1,
      Some(count) => count,
    };
    let Ok(wide) = console_core_number_conversion::fitted::<i64, u32>(count);

    Ok(match std::num::NonZeroU32::new(wide.max(1)) {
      Some(many) => many,
      None => std::num::NonZeroU32::MIN,
    })
  }

  pub fn standing(&self, now: i64) -> Result<u32, Never> {
    let Ok(floor) = self.floor();
    let Ok(ceiling) = self.ceiling();
    let Ok(step) = self.stride();
    let Ok(many) = self.steps();
    let risen = now.clamp(floor, ceiling).within_limits_subtract(floor);
    let at = match ceiling.within_limits_subtract(now) {
      ..=0 => return Ok(many.get()),
      1.. => match risen.checked_div(step) {
        Some(at) => at,
        None => 0,
      },
    };
    let Ok(wide) = console_core_number_conversion::fitted::<i64, u32>(at);

    Ok(wide.min(many.get()))
  }

  fn stride(&self) -> Result<i64, Never> {
    let Ok(step) = self.step();

    Ok(step.max(1))
  }

  pub fn as_parts(&self, now: i64) -> Result<i64, Never> {
    Ok(
      now
        .within_limits_multiply(PARTS)
        .within_limits_divide(self.top.max(1)),
    )
  }

  pub fn as_points(&self, now: i64) -> Result<Percent, Never> {
    let Ok(ceiling) = self.ceiling();
    let Ok(floor) = self.floor();
    let Ok(used) = fitted::<i64, u64>(now.within_limits_subtract(floor));
    let Ok(total) = fitted::<i64, u64>(ceiling.within_limits_subtract(floor).max(1));
    let Ok(points) = Percent::ratio(Portion { used, total });
    Ok(match points {
      Some(points) => points,
      None => Percent::ZERO,
    })
  }

  pub fn from_points(&self, points: Percent) -> Result<i64, Never> {
    let Ok(ceiling) = self.ceiling();
    let Ok(floor) = self.floor();
    let span = ceiling.within_limits_subtract(floor).max(1);
    let Ok(offset) = points.scale_nearest(span.unsigned_abs());
    let Ok(level) = fitted::<u64, i64>(offset);
    Ok(floor.within_limits_add(level).min(ceiling))
  }

  pub fn undimming(&self, now: i64, was: Was) -> Result<Option<i64>, Never> {
    let Ok(dimmed) = self.dimmed();

    Ok((now == dimmed).then_some(was.0))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn now<Dependency: FileSystem>(&self) -> impl Effect<Option<i64>, Never, Dependency> {
    move |files: &mut Dependency| {
      let Ok(at) = self.brightness();

      match filesystem::read_text(at).run(files) {
        Ok(said) => whole(&said),
        Err(_the_panel_is_not_readable) => Ok(None),
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn set<Dependency: BacklightControl>(
    &self,
    to: i64,
  ) -> impl Effect<Moved, Never, Dependency> {
    move |control: &mut Dependency| {
      let Ok(at) = self.brightness();
      let Ok(floor) = self.floor();
      let Ok(ceiling) = self.ceiling();

      match control.write_level(&at, to.clamp(floor, ceiling)) {
        Ok(()) => Ok(Moved::Yes),
        Err(_the_panel_would_not_take_it) => Ok(Moved::No),
      }
    }
  }
}

pub fn whole(said: &str) -> Result<Option<i64>, Never> {
  Ok(match said.trim().parse::<i64>() {
    Ok(whole) => Some(whole),
    Err(_a_backlight_that_said_something_else) => None,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn read<Dependency: FileSystem>(at: &Path) -> impl Effect<Option<Panel>, Never, Dependency> {
  move |files: &mut Dependency| read_panel(at, files)
}

fn read_panel(at: &Path, files: &mut impl FileSystem) -> Result<Option<Panel>, Never> {
  let said = match filesystem::read_text(at.join("max_brightness")).run(files) {
    Ok(said) => said,
    Err(_not_a_backlight) => return Ok(None),
  };

  let Ok(top) = whole(&said);

  let top_3 = match top {
    Some(top_2 @ 2..) => top_2,
    Some(..=1) | None => return Ok(None),
  };

  let Ok(panel) = Panel::of(at.to_path_buf(), Top(top_3));

  Ok(Some(panel))
}

#[must_use = "this effect does nothing until it is run"]
pub fn kind_of<Dependency: FileSystem>(at: &Path) -> impl Effect<Kind, Never, Dependency> {
  move |files: &mut Dependency| match filesystem::read_text(at.join("type")).run(files) {
    Ok(said) => Kind::parse(&said),
    Err(_it_will_not_say) => Ok(Kind::Unsaid),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn find_panel<Dependency: FileSystem>(
  under: &Path,
) -> impl Effect<Option<Panel>, Never, Dependency> {
  move |files: &mut Dependency| choose_panel(under, files)
}

fn choose_panel(under: &Path, files: &mut impl FileSystem) -> Result<Option<Panel>, Never> {
  let held = match filesystem::read_directory(under).run(files) {
    Ok(held) => held,
    Err(_no_backlight_on_this_machine) => return Ok(None),
  };

  let mut every: Vec<(Kind, OsString, Panel)> = Vec::new();

  for one in held.flatten() {
    let at = one.path();
    let Ok(read) = read(&at).run(files);

    match read {
      Some(panel) => {
        let Ok(kind) = kind_of(&at).run(files);

        every.push((kind, one.file_name(), panel));
      }
      None => {}
    }
  }

  every.sort_by(|(kind, name, _), (other, named, _)| kind.cmp(other).then(name.cmp(named)));

  Ok(every.into_iter().next().map(|(_kind, _name, panel)| panel))
}

#[must_use = "this effect does nothing until it is run"]
pub fn here<Dependency: FileSystem>() -> impl Effect<Option<Panel>, Never, Dependency> {
  find_panel(Path::new(UNDER))
}

pub fn brightness_label(points: Percent) -> Result<String, Never> {
  Ok(format!("Brightness {points}%"))
}

#[must_use = "this effect does nothing until it is run"]
pub fn remembered<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let Ok(runtime) = console_device_locations::application_runtime().run(places);
    Ok(runtime.map(|directory| directory.join("dim")))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{
    WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
  };

  fn panel(top: i64) -> Result<Panel, Never> {
    Panel::of(PathBuf::from("/sys/class/backlight/someones"), Top(top))
  }

  fn this_device() -> Result<Panel, Never> {
    panel(65535)
  }

  #[test]
  fn dimming_a_low_resolution_panel_never_switches_it_off() {
    let Ok(backlight) = panel(10);
    assert_eq!(backlight.dimmed(), Ok(1));
    assert_eq!(backlight.from_points(Percent::ZERO), Ok(1));
    assert_eq!(backlight.step_from(1, Way::Down), Ok(1));
  }

  #[test]
  fn configured_bounds_apply_to_the_slider_rocker_and_percent_commands() {
    let Ok(profile) =
      Profile::from_text("brightness-minimum=100\nbrightness-maximum=845\nbrightness-step=50\n");
    let Ok(limits) = Limits::resolve(&profile);
    let Ok(backlight) = panel(1000);
    let Ok(configured) = backlight.configured(limits);
    assert_eq!(configured.dimmed(), Ok(100));
    assert_eq!(configured.from_points(Percent::ZERO), Ok(100));
    assert_eq!(configured.from_points(Percent::FULL), Ok(845));
    assert_eq!(configured.step_from(200, Way::Down), Ok(150));
    assert_eq!(configured.shifted(200, 2), Ok(300));
    assert_eq!(configured.shifted(800, 1), Ok(845));
    let Ok(many) = configured.steps();
    assert_eq!(many.get(), 15);
    assert_eq!(configured.standing(845), Ok(many.get()));
  }

  #[test]
  fn unsafe_assignments_cannot_override_the_physical_limits() {
    let Ok(profile) =
      Profile::from_text("brightness-minimum=0\nbrightness-maximum=1000\nbrightness-step=-1\n");
    let Ok(limits) = Limits::resolve(&profile);
    let Ok(backlight) = panel(1000);
    let Ok(configured) = backlight.configured(limits);
    assert_eq!(configured.floor(), Ok(DARKEST));
    assert_eq!(configured.ceiling(), Ok(BRIGHTEST));
    assert_eq!(configured.step(), Ok(ONE_STEP));
  }

  #[test]
  fn the_numbers_on_this_device_are_where_they_always_were() {
    let Ok(panel) = this_device();

    assert_eq!(
      panel.ceiling(),
      Ok(64027),
      "64000 was the number written out by hand"
    );
    assert_eq!(panel.floor(), Ok(3211), "3200");
    assert_eq!(panel.step(), Ok(6029), "6000");
  }

  #[test]
  fn a_panel_that_counts_to_255_is_a_panel_this_can_dim() {
    let Ok(panel) = panel(255);

    assert_eq!(panel.ceiling(), Ok(249));
    assert_eq!(panel.floor(), Ok(12));
    assert_eq!(panel.step(), Ok(23));
    assert_eq!(
      panel.step_from(249, Way::Down),
      Ok(226),
      "a step off full is a step"
    );
    assert_eq!(
      panel.as_points(130),
      Percent::clamped(50),
      "half way up, in points of a hundred"
    );
  }

  #[test]
  fn brightness_notifications_round_trip_each_whole_percentage() {
    for top in [255, 65535] {
      let Ok(panel) = panel(top);
      for level in 0..=100 {
        let Ok(requested) = Percent::clamped(level);
        let Ok(raw) = panel.from_points(requested);
        assert_eq!(panel.as_points(raw), Ok(requested));
      }
      let Ok(floor) = panel.floor();
      let Ok(first) = panel.step_from(floor, Way::Up);
      assert_eq!(panel.as_points(first), Percent::clamped(10));
    }
  }

  #[test]
  fn a_press_moves_it_one_step() {
    let Ok(panel) = this_device();

    assert_eq!(panel.step_from(20000, Way::Up), Ok(26029));
    assert_eq!(panel.step_from(20000, Way::Down), Ok(13971));
  }

  #[test]
  fn it_never_goes_past_the_brightest_that_still_lights() {
    let Ok(panel) = this_device();
    let Ok(top) = panel.ceiling();

    assert_eq!(panel.step_from(top, Way::Up), Ok(top));
    assert_eq!(
      panel.step_from(top.within_limits_subtract(1), Way::Up),
      Ok(top)
    );
    assert!(
      top < panel.top,
      "full is what turns the light off on this panel"
    );
  }

  #[test]
  fn it_never_goes_down_to_a_screen_no_one_can_read() {
    let Ok(panel) = this_device();
    let Ok(bottom) = panel.floor();

    assert_eq!(panel.step_from(bottom, Way::Down), Ok(bottom));
    assert_eq!(
      panel.step_from(bottom.within_limits_add(1), Way::Down),
      Ok(bottom)
    );
  }

  #[test]
  fn the_bar_is_full_at_the_brightest_this_screen_goes() {
    let Ok(panel) = this_device();
    let Ok(top) = panel.ceiling();
    let Ok(bottom) = panel.floor();

    let Ok(half) = Percent::clamped(50);
    assert_eq!(panel.as_points(top), Ok(Percent::FULL));
    assert_eq!(panel.as_points(bottom), Ok(Percent::ZERO));
    assert_eq!(
      panel.as_points(top.within_limits_add(bottom).within_limits_divide(2)),
      Ok(half)
    );
    assert_eq!(panel.from_points(Percent::ZERO), Ok(bottom));
    assert_eq!(panel.from_points(Percent::FULL), Ok(top));
    assert_eq!(
      panel.as_points({
        let Ok(level) = panel.from_points(half);
        level
      }),
      Ok(half)
    );
  }

  #[test]
  fn a_reading_from_outside_the_range_is_still_a_bar_that_can_be_drawn() {
    let Ok(panel) = this_device();

    assert_eq!(panel.as_points(65535), Ok(Percent::FULL));
    assert_eq!(panel.as_points(0), Ok(Percent::ZERO));
  }

  #[test]
  fn a_screen_that_was_dimmed_comes_back_where_it_was() {
    let Ok(panel) = this_device();
    let Ok(dimmed) = panel.dimmed();

    assert_eq!(panel.undimming(dimmed, Was(40000)), Ok(Some(40000)));
  }

  #[test]
  fn a_screen_someone_moved_while_it_was_dim_is_left_where_they_put_it() {
    let Ok(panel) = this_device();
    let Ok(dimmed) = panel.dimmed();

    assert_eq!(panel.undimming(40000, Was(20000)), Ok(None));
    assert_eq!(
      panel.undimming(dimmed.within_limits_add(1), Was(20000)),
      Ok(None)
    );
  }

  #[test]
  fn dimmed_is_still_a_screen_that_can_be_read() {
    let Ok(panel) = this_device();

    assert_eq!(panel.dimmed(), panel.floor());
    assert!(
      panel.floor().is_ok_and(|floor| floor > 0),
      "dimmed is off, and off is the step after"
    );
  }

  #[test]
  fn the_notification_says_the_level_it_has_reached() {
    let Ok(panel) = this_device();
    let Ok(top) = panel.ceiling();
    let Ok(bottom) = panel.floor();
    let Ok(full) = panel.as_points(top);
    let Ok(none) = panel.as_points(bottom);

    assert_eq!(brightness_label(full), Ok("Brightness 100%".to_string()));
    assert_eq!(brightness_label(none), Ok("Brightness 0%".to_string()));
  }

  #[test]
  fn the_slider_and_the_rocker_share_one_step() {
    let Ok(panel) = this_device();
    let Ok(floor) = panel.floor();
    let Ok(step) = panel.step();
    let Ok(one) = panel.shifted(floor, 1);
    let Ok(two) = panel.shifted(floor, 2);
    let Ok(down) = panel.shifted(two, -1);
    let Ok(top) = panel.ceiling();
    let Ok(many) = panel.steps();

    assert_eq!(one, floor.within_limits_add(step));
    assert_eq!(two, floor.within_limits_add(step.within_limits_multiply(2)));
    assert_eq!(down, one);
    assert_eq!(panel.shifted(floor, -1), Ok(floor));
    assert_eq!(panel.standing(floor), Ok(0));
    assert_eq!(panel.standing(top), Ok(many.get()));
    assert_eq!(panel.step_from(floor, Way::Up), Ok(one));
  }

  #[test]
  fn the_drivers_own_control_is_the_one_taken_when_there_are_several() {
    assert_eq!(Kind::parse("raw"), Ok(Kind::Raw));
    assert_eq!(Kind::parse("platform\n"), Ok(Kind::Platform));
    assert_eq!(Kind::parse("firmware"), Ok(Kind::Firmware));
    assert_eq!(Kind::parse("something else"), Ok(Kind::Unsaid));
    assert!(
      Kind::Raw < Kind::Platform,
      "raw is what a compositor reaches for"
    );
    assert!(Kind::Platform < Kind::Firmware);
    assert!(
      Kind::Firmware < Kind::Unsaid,
      "a backlight that will not say comes last"
    );
  }

  #[test]
  fn a_machine_with_no_backlight_says_so_rather_than_naming_a_path_nothing_is_at() {
    assert_eq!(
      LocalFiles::run(find_panel(Path::new(
        "/sys/class/backlight/nothing-is-here"
      ))),
      Ok(None)
    );
  }
}
