//! Someone else's picture, brought into this palette.
//!
//! The wallpapers are drawn by an artist who never heard of this machine, so
//! they arrive in their own colors: a river in bright greens, a campfire in
//! olive and brown. The bar sits over them in pink on plum, and a picture that
//! shares no color with the thing standing on it reads as two pictures.
//!
//! What is done about it is not a filter chosen by eye. The palette already
//! holds a ramp from its darkest ground to its lightest ink, and that ramp has
//! a hue: this whole theme is plum. So a pixel is asked how light it is, the
//! ramp is asked what color the theme is at that lightness, and the answer is
//! mixed with the color the pixel already had. How much of each is the one
//! decision, and it is declared per picture in `theme/sky.toml` rather than
//! written here.
//!
//! Mixing happens in Oklab's a and b, not in hue and chroma. Hue is an angle,
//! and the average of two angles is a question with two answers; the average of
//! two points on a plane is one point. A green pulled halfway to plum through
//! the plane passes through gray, which is what fading a color out looks like,
//! and pulled through the angle it would pass through orange, which is what a
//! different picture looks like.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_color::{Oklch, fit, oklch_to_rgb, to_oklch};
use console_core_never::Never;
use console_core_number_conversion::whole_u8;

use crate::Unpainted;
use crate::units::Fraction;

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "these are the three dimensionless Cartesian coordinates of an Oklab color"
  )
)]
pub struct Lab {
  pub lightness: f64,
  pub a: f64,
  pub b: f64,
}

impl Lab {
  pub fn of(code: &str) -> Result<Self, Never> {
    let Ok(color) = to_oklch(code);

    Lab::polar(color)
  }

  pub fn polar(color: Oklch) -> Result<Self, Never> {
    let radians = color.hue.0.to_radians();

    Ok(Lab {
      lightness: color.lightness,
      a: color.chroma * radians.cos(),
      b: color.chroma * radians.sin(),
    })
  }

  pub fn chroma(&self) -> Result<f64, Never> {
    Ok(self.a.hypot(self.b))
  }

  pub fn hue(&self) -> Result<f64, Never> {
    Ok(self.b.atan2(self.a).to_degrees())
  }

  pub fn toward(&self, other: &Lab, Fraction(how_far): Fraction) -> Result<Lab, Never> {
    let mix = |from: f64, to: f64| from + (to - from) * how_far;

    Ok(Lab {
      lightness: mix(self.lightness, other.lightness),
      a: mix(self.a, other.a),
      b: mix(self.b, other.b),
    })
  }

  pub fn rgb(&self) -> Result<[f64; 3], Never> {
    let chroma = self.chroma()?;

    let hue = self.hue()?;

    let asked = Oklch {
      lightness: self.lightness,
      chroma,
      hue: console_core_color::Hue(hue),
    };

    let Ok(held) = fit(asked);
    let Ok(narrowed) = asked.with(held);
    let Ok(rgb) = oklch_to_rgb(narrowed);

    Ok(rgb.map(|channel| channel.clamp(0.0, 1.0)))
  }
}

pub const RAMP: [&str; 6] = ["night", "ground", "panel", "ash", "soft", "text"];

pub struct Ramp {
  stops: [Lab; RAMP.len()],
}

impl Ramp {
  pub fn read(colors: &dyn Fn(&str) -> Option<String>) -> Result<Self, Unpainted> {
    let mut read: Vec<Lab> = Vec::new();

    for name in RAMP {
      let code = match colors(name) {
        Some(code) => code,
        None => return Err(Unpainted::NoColor(name.to_string())),
      };

      let Ok(lab) = Lab::of(&code);

      read.push(lab);
    }

    let mut stops: [Lab; RAMP.len()] = read.try_into().map_err(|_| Unpainted::NotTheRamp)?;

    stops.sort_by(|one, other| one.lightness.total_cmp(&other.lightness));

    Ok(Ramp { stops })
  }

  pub fn ends(&self) -> Result<(f64, f64), Never> {
    Ok(match (self.stops.first(), self.stops.last()) {
      (Some(darkest), Some(lightest)) => (darkest.lightness, lightest.lightness),
      (Some(_), None) | (None, _) => (0.0, 0.0),
    })
  }

  pub fn at(&self, Fraction(lightness): Fraction) -> Result<Lab, Never> {
    let first_above = self
      .stops
      .first()
      .reject(|stop| !(stop.lightness >= lightness))
      .copied();
    let crossing = self.stops.windows(2).find(|pair| match pair {
      [_, over] => over.lightness >= lightness,
      _ => false,
    });

    sampled(self, Fraction(lightness), first_above, crossing)
  }
}

fn blended(pair: &[Lab], Fraction(lightness): Fraction) -> Result<Option<Lab>, Never> {
  match pair {
    [under, over] => {
      let span = over.lightness - under.lightness;
      let how_far = match span.partial_cmp(&0.0) {
        Some(std::cmp::Ordering::Greater) => (lightness - under.lightness) / span,
        Some(std::cmp::Ordering::Equal | std::cmp::Ordering::Less) | None => 0.0,
      };
      let toward = under.toward(over, Fraction(how_far))?;

      Ok(Some(toward))
    }
    _ => Ok(None),
  }
}

fn chosen(found: Option<Lab>, Fraction(lightness): Fraction) -> Result<Lab, Never> {
  match found {
    Some(found_2) => Ok(found_2),
    None => Lab::polar(Oklch {
      lightness,
      ..Oklch::BLACK
    }),
  }
}

fn sampled(
  ramp: &Ramp,
  lightness: Fraction,
  first_above: Option<Lab>,
  crossing: Option<&[Lab]>,
) -> Result<Lab, Never> {
  let found = match (first_above, crossing) {
    (Some(first), _) => Some(first),
    (None, None) => ramp.stops.last().copied(),
    (None, Some(pair)) => blended(pair, lightness)?,
  };

  chosen(found, lightness)
}

#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grade {
  pub keep: Fraction,
  pub pull: Fraction,
  pub floor: Fraction,
  pub ceiling: Fraction,
}

impl Default for Grade {
  fn default() -> Self {
    Grade {
      keep: Fraction(0.55),
      pull: Fraction(0.45),
      floor: Fraction(0.0),
      ceiling: Fraction(0.72),
    }
  }
}

pub fn grade(ramp: &Ramp, how: &Grade, [red, green, blue]: [f64; 3]) -> Result<[f64; 3], Never> {
  let Ok(red_byte) = whole_u8(red * 255.0);
  let Ok(green_byte) = whole_u8(green * 255.0);
  let Ok(blue_byte) = whole_u8(blue * 255.0);

  let Ok(code) = console_core_bytes::hex::encode(
    &[red_byte, green_byte, blue_byte],
    console_core_bytes::hex::Case::Lower,
  );
  let was = Lab::of(&code)?;

  let theme = ramp.at(Fraction(was.lightness))?;

  let (_, light) = ramp.ends()?;

  let (low, high) = (light * how.floor.0, light * how.ceiling.0);

  Lab {
    lightness: (low + (high - low) * was.lightness).clamp(0.0, 1.0),
    a: was.a * how.keep.0 + theme.a * how.pull.0,
    b: was.b * how.keep.0 + theme.b * how.pull.0,
  }
  .rgb()
}

pub fn cube(ramp: &Ramp, how: &Grade, side: u32) -> Result<String, Never> {
  let mut out = String::from("# The Blossom palette, as a grade.\n");
  out.push_str(&format!("LUT_3D_SIZE {side}\n"));
  let step = |at: u32| f64::from(at) / f64::from(side.within_limits_subtract(1));

  for blue in 0..side {
    for green in 0..side {
      for red in 0..side {
        let [was_red, was_green, was_blue] =
          grade(ramp, how, [step(red), step(green), step(blue)])?;

        out.push_str(&format!("{was_red:.6} {was_green:.6} {was_blue:.6}\n"));
      }
    }
  }

  Ok(out)
}

#[cfg(test)]
mod tests {
  use console_core_iteration::reject::*;
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_number_conversion::whole_u8;

  const BLOSSOM: [(&str, &str); 6] = [
    ("night", "110b12"),
    ("ground", "231b26"),
    ("panel", "372c3a"),
    ("ash", "916f8d"),
    ("soft", "cdb6c9"),
    ("text", "ebdce7"),
  ];

  fn ramp() -> Result<Ramp, Unpainted> {
    Ramp::read(&|name| {
      BLOSSOM
        .iter()
        .find(|(held, _)| *held == name)
        .map(|(_, code)| (*code).to_string())
    })
  }

  fn hex(rgb: [f64; 3]) -> Result<String, Never> {
    let [red, green, blue] = rgb.map(|channel| {
      let Ok(byte) = whole_u8(channel * 255.0);

      byte
    });

    console_core_bytes::hex::encode(&[red, green, blue], console_core_bytes::hex::Case::Lower)
  }

  fn lab(code: &str) -> Result<Lab, Never> {
    Lab::of(code)
  }

  fn graded(how: &Grade, rgb: [f64; 3]) -> Result<Lab, Unpainted> {
    let ramp = ramp()?;
    let Ok(done) = grade(&ramp, how, rgb);
    let Ok(hex) = hex(done);
    let Ok(lab) = lab(&hex);

    Ok(lab)
  }

  #[test]
  fn the_ramp_runs_from_the_darkest_ground_to_the_lightest_ink() -> Result<(), Unpainted> {
    let ramp = ramp()?;
    let Ok((dark, light)) = ramp.ends();
    let Ok(night) = lab("110b12");
    let Ok(text) = lab("ebdce7");

    assert!((dark - night.lightness).abs() < 1e-9);
    assert!((light - text.lightness).abs() < 1e-9);

    Ok(())
  }

  #[test]
  fn a_lightness_the_ramp_holds_reads_as_the_color_it_holds_there() -> Result<(), Unpainted> {
    let ramp = ramp()?;
    let Ok(panel) = lab("372c3a");
    let Ok(found) = ramp.at(Fraction(panel.lightness));

    assert!((found.a - panel.a).abs() < 1e-9);
    assert!((found.b - panel.b).abs() < 1e-9);

    Ok(())
  }

  #[test]
  fn keeping_all_of_a_color_and_pulling_none_leaves_its_color_alone() -> Result<(), Unpainted> {
    let how = Grade {
      keep: Fraction(1.0),
      pull: Fraction(0.0),
      floor: Fraction(0.0),
      ceiling: Fraction(1.0),
    };
    let green = [0.227, 0.525, 0.329];
    let Ok(was) = lab("3a8654");
    let is = graded(&how, green)?;
    let Ok(was_hue) = was.hue();
    let Ok(is_hue) = is.hue();

    assert!((was_hue - is_hue).abs() < 2.0, "{green:?} became {is:?}");

    Ok(())
  }

  #[test]
  fn a_graded_picture_lands_inside_the_range_it_was_given() -> Result<(), Unpainted> {
    let ramp = ramp()?;
    let Ok((_, light)) = ramp.ends();
    let how = Grade::default();
    let (low, high) = (light * how.floor.0, light * how.ceiling.0);

    for rgb in [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.227, 0.525, 0.329]] {
      let graded = graded(&how, rgb)?;
      let lightness = graded.lightness;

      assert!(
        lightness >= low - 0.01 && lightness <= high + 0.01,
        "{rgb:?} graded to a lightness of {lightness}, outside {low}..{high}"
      );
    }

    Ok(())
  }

  #[test]
  fn dropping_a_color_and_pulling_it_over_lands_it_on_the_theme() -> Result<(), Unpainted> {
    let how = Grade {
      keep: Fraction(0.0),
      pull: Fraction(1.0),
      floor: Fraction(0.0),
      ceiling: Fraction(1.0),
    };
    let landed = graded(&how, [0.227, 0.525, 0.329])?;

    assert!(
      landed.a > 0.0,
      "a green pulled to plum stayed green: {landed:?}"
    );
    assert!(
      landed.b < 0.0,
      "a green pulled to plum stayed green: {landed:?}"
    );

    Ok(())
  }

  #[test]
  fn a_lowered_ceiling_takes_the_top_off_the_picture() -> Result<(), Unpainted> {
    let how = Grade {
      keep: Fraction(1.0),
      pull: Fraction(0.0),
      floor: Fraction(0.0),
      ceiling: Fraction(0.6),
    };
    let ramp = ramp()?;
    let Ok(white) = grade(&ramp, &how, [1.0, 1.0, 1.0]);

    assert!(
      white.iter().all(|channel| *channel < 0.75),
      "{white:?} is still white"
    );

    Ok(())
  }

  #[test]
  fn a_cube_holds_a_line_for_every_color_in_the_lattice() -> Result<(), Unpainted> {
    let ramp = ramp()?;
    let Ok(written) = cube(&ramp, &Grade::default(), 5);
    let Ok(colors) = console_core_number_conversion::fitted::<_, u32>(
      written
        .lines()
        .reject(|line| line.starts_with('#'))
        .count(),
    );

    assert_eq!(colors, 5_u32.pow(3).within_limits_add(1));

    Ok(())
  }
}
