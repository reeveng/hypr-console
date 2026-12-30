//! Turning what the palette declares into six hex digits a file can hold.
//!
//! Nothing here is mutated after it is made. A color is solved from the
//! colors already solved and returns a new palette holding it, and a pass
//! over what is left returns the next pass's work. That is not ceremony: the
//! whole difficulty in this file is that some colors are defined in terms of
//! others, and a value that never changes after it is written cannot be read
//! at the wrong moment.

use console_core_color::{Floor, Short};
use console_core_iteration::Step;
use console_core_iteration::reject::*;
use console_core_never::Never;
use indexmap::IndexMap;

use crate::configuration::{Color, Least, LightnessContrast, Ratio};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Palette(IndexMap<String, String>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spent<'a> {
  pub name: &'a str,
  pub color: &'a str,
}

impl Palette {
  pub fn get(&self, name: &str) -> Result<Option<&str>, Never> {
    Ok(self.0.get(name).map(String::as_str))
  }

  pub fn held(&self) -> Result<Vec<(String, String)>, Never> {
    Ok(
      self
        .0
        .iter()
        .map(|(name, color)| (name.clone(), color.clone()))
        .collect(),
    )
  }

  pub fn must(&self, name: &str) -> Result<&str, Short> {
    let Ok(held) = self.get(name);

    held.ok_or_else(|| Short(format!("no color called {name} is declared")))
  }

  pub fn lines(
    &self,
    names: &[&str],
    line: impl Fn(Spent) -> String,
  ) -> Result<Vec<String>, Short> {
    names
      .iter()
      .map(|name| {
        let color = self.must(name)?;

        Ok(line(Spent { name, color }))
      })
      .collect()
  }

  fn with(mut self, name: &str, code: String) -> Result<Self, Never> {
    self.0.insert(name.to_owned(), code);

    Ok(self)
  }
}

impl FromIterator<(String, String)> for Palette {
  fn from_iter<I: IntoIterator<Item = (String, String)>>(pairs: I) -> Self {
    Palette(pairs.into_iter().collect())
  }
}

pub fn resolve(declared: &IndexMap<String, Color>) -> Result<Palette, Short> {
  settle(declared, Palette::default(), declared.keys().collect())
}

fn settle<'a>(
  declared: &'a IndexMap<String, Color>,
  first: Palette,
  all: Vec<&'a String>,
) -> Result<Palette, Short> {
  let settled = console_core_iteration::iterate((first, all), |(done, pending)| {
    settled_step(declared, done, pending)
  });

  match settled {
    Ok(settled_2) => settled_2,
    Err(endless) => Err(Short(endless.to_string())),
  }
}

fn settled_step<'a>(
  declared: &'a IndexMap<String, Color>,
  done: Palette,
  pending: Vec<&'a String>,
) -> Result<Step<(Palette, Vec<&'a String>), Result<Palette, Short>>, Never> {
  Ok(match pending.len() {
    0 => Step::Halt(Ok(done)),
    1.. => match settled_round(declared, done, pending) {
      Ok(next) => Step::Again(next),
      Err(fault) => Step::Halt(Err(fault)),
    },
  })
}

fn settled_round<'a>(
  declared: &'a IndexMap<String, Color>,
  done: Palette,
  pending: Vec<&'a String>,
) -> Result<(Palette, Vec<&'a String>), Short> {
  let (ready, waiting): (Vec<&String>, Vec<&String>) =
    pending
      .into_iter()
      .partition(|name| match declared.get(*name) {
        Some(color) => {
          let Ok(mut waits) = waits_on(color);

          waits.all(|other| {
            let Ok(held) = done.get(other);

            held.is_some()
          })
        }
        None => true,
      });

  match ready.len() {
    0 => {
      let mut names: Vec<&str> = waiting.iter().map(|name| name.as_str()).collect();
      names.sort_unstable();

      Err(Short(format!("these colors wait on each other: {names:?}")))
    }
    1.. => {
      let settled = ready
        .into_iter()
        .try_fold(done, |done_2, name| solve_named(declared, done_2, name))?;

      Ok((settled, waiting))
    }
  }
}

fn solve_named(
  declared: &IndexMap<String, Color>,
  done: Palette,
  name: &str,
) -> Result<Palette, Short> {
  let color = match declared.get(name) {
    Some(color) => color,
    None => return Err(Short(format!("no color called {name} is declared"))),
  };
  let code = solve(color, &done)?;
  let Ok(done_2) = done.with(name, code);

  Ok(done_2)
}

fn waits_on(color: &Color) -> Result<impl Iterator<Item = &str>, Never> {
  Ok(
    color
      .least
      .iter()
      .flat_map(|least| least.on.iter().chain(least.carries.iter()))
      .map(String::as_str),
  )
}

fn solve(color: &Color, known: &Palette) -> Result<String, Short> {
  let asked = console_core_color::Oklch {
    lightness: color.lightness,
    chroma: color.chroma,
    hue: color.hue.0,
  };

  let least = match &color.least {
    Some(least) => least,
    None => return plain(asked),
  };
  let read_against = read_against(color, known, least, asked)?;
  let Ok(start) = asked.at(read_against);
  let shade = carry_all(least, known, start)?;
  let Ok(code) = console_core_color::hexcode(shade);

  Ok(code)
}

fn plain(asked: console_core_color::Oklch) -> Result<String, Short> {
  let Ok(code) = console_core_color::hexcode(asked);

  Ok(code)
}

fn grounds_of(least: &Least, known: &Palette) -> Result<Vec<String>, Short> {
  least
    .on
    .iter()
    .map(|name| known.must(name).map(str::to_owned))
    .collect()
}

fn read_against(
  color: &Color,
  known: &Palette,
  least: &Least,
  asked: console_core_color::Oklch,
) -> Result<f64, Short> {
  let grounds = grounds_of(least, known)?;

  match grounds.len() {
    0 => Ok(color.lightness),
    1.. => lifted(color, least, asked, &grounds),
  }
}

fn lifted(
  color: &Color,
  least: &Least,
  asked: console_core_color::Oklch,
  grounds: &[String],
) -> Result<f64, Short> {
  let floor = both(least.ratio, least.lightness_contrast, "it is read on")?;
  let Ok(from) = asked.at(0.0);
  let clearing = console_core_color::lightest_clearing(from, grounds, floor)?;

  Ok(color.lightness.max(clearing))
}

fn carry_all(
  least: &Least,
  known: &Palette,
  start: console_core_color::Oklch,
) -> Result<console_core_color::Oklch, Short> {
  least.carries.iter().try_fold(start, |shade, name| {
    let lightness = carry_one(least, known, shade, name)?;
    let Ok(next) = shade.at(lightness);

    Ok(next)
  })
}

fn carry_one(
  least: &Least,
  known: &Palette,
  shade: console_core_color::Oklch,
  name: &str,
) -> Result<f64, Short> {
  let floor = both(
    least.carries_ratio,
    least.carries_lightness_contrast,
    "it carries",
  )?;
  let over = known.must(name)?;

  settle_until_it_carries(shade, over, floor)
}

fn both(
  ratio: Option<Ratio>,
  lightness_contrast: Option<LightnessContrast>,
  saying: &str,
) -> Result<Floor, Short> {
  match (ratio, lightness_contrast) {
    (Some(Ratio(ratio_2)), Some(LightnessContrast(lightness_contrast_2))) => Ok(Floor {
      ratio: ratio_2,
      lightness_contrast: lightness_contrast_2,
    }),
    _ => Err(Short(format!(
      "a color says what {saying} and not what that must clear \
             in both measures: it needs a ratio and a lightness contrast"
    ))),
  }
}

fn settle_until_it_carries(
  asked: console_core_color::Oklch,
  ink: &str,
  floor: Floor,
) -> Result<f64, Short> {
  const INTERVALS: u32 = 500;
  let increment = 1.0 / f64::from(INTERVALS);
  let from = asked.lightness;
  let hue = asked.hue;

  match from {
    0.0..=1.0 => {}
    _ => {
      return Err(Short(format!(
        "lightness {from} for hue {hue} is outside 0 to 1"
      )));
    }
  }

  let clears = |lightness: f64| {
    let Ok(at) = asked.at(lightness);
    let Ok(code) = console_core_color::hexcode(at);
    let Ok(cleared) = floor.cleared_by(
      console_core_color::Ansi(ink),
      console_core_color::Ground(&code),
    );

    cleared
  };

  match clears(from) {
    console_core_color::Clears::Yes => return Ok(from),
    console_core_color::Clears::No => {}
  }

  (0..=INTERVALS)
    .scan(increment, |next, _| {
      let offset = *next;
      *next += increment;

      Some(offset)
    })
    .take_while(|step| !matches!((from + step <= 1.0, from - step >= 0.0), (false, false)))
    .flat_map(|step| [from + step, from - step])
    .reject(|lightness| !(0.0..=1.0).contains(lightness))
    .find(|lightness| clears(*lightness) == console_core_color::Clears::Yes)
    .ok_or_else(|| Short(format!("no shade at hue {hue} carries #{ink} at {floor}")))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  fn declared(body: &str) -> Result<IndexMap<String, Color>, toml::de::Error> {
    toml::from_str(body)
  }

  const NIGHT: &str = "[night]\nhue = 318\nchroma = 0.018\nlightness = 0.16\n";
  const NIGHT_CODE: &str = "110b12";

  fn contrasted_pinks() -> Result<(Palette, Palette), Box<dyn Error>> {
    let ratio_only = declared(&format!(
      "{NIGHT}[pink]\nhue = 342\nchroma = 0.105\nlightness = 0.72\n\
             least = {{ on = [\"night\"], ratio = 7.0, lightness_contrast = 0.0 }}\n"
    ))?;
    let lifted = declared(&format!(
      "{NIGHT}[pink]\nhue = 342\nchroma = 0.105\nlightness = 0.72\n\
             least = {{ on = [\"night\"], ratio = 7.0, lightness_contrast = 75.0 }}\n"
    ))?;
    let loose = resolve(&ratio_only)?;
    let tight = resolve(&lifted)?;

    Ok((loose, tight))
  }

  #[test]
  fn a_color_with_no_floor_sits_where_it_asked_to() -> Result<(), Box<dyn Error>> {
    let declared = declared(NIGHT)?;
    let got = resolve(&declared)?;
    let night = got.must("night")?;
    let Ok(hexcode) = console_core_color::hexcode(console_core_color::Oklch {
      lightness: 0.16,
      chroma: 0.018,
      hue: console_core_color::Hue(318.0),
    });

    assert_eq!(night, hexcode.as_str());

    Ok(())
  }

  #[test]
  fn a_floor_lifts_a_color_to_where_it_can_be_read() -> Result<(), Box<dyn Error>> {
    let two = declared(&format!(
      "{NIGHT}[text]\nhue = 335\nchroma = 0.022\nlightness = 0.0\n\
             least = {{ on = [\"night\"], ratio = 10.0, lightness_contrast = 75.0 }}\n"
    ))?;
    let got = resolve(&two)?;
    let text = got.must("text")?;
    let night = got.must("night")?;
    let Ok(ratio) = console_core_color::contrast(
      console_core_color::Ansi(text),
      console_core_color::Ground(night),
    );
    let Ok(lightness_contrast) = console_core_color::lightness_contrast(
      console_core_color::Ansi(text),
      console_core_color::Ground(night),
    );

    assert!(ratio >= 10.0);
    assert!(lightness_contrast.abs() >= 75.0);

    Ok(())
  }

  #[test]
  fn a_floor_never_lowers_a_color_that_already_clears_it() -> Result<(), Box<dyn Error>> {
    let two = declared(&format!(
      "{NIGHT}[text]\nhue = 335\nchroma = 0.022\nlightness = 0.98\n\
             least = {{ on = [\"night\"], ratio = 4.5, lightness_contrast = 45.0 }}\n"
    ))?;
    let got = resolve(&two)?;
    let text = got.must("text")?;
    let Ok(hexcode) = console_core_color::hexcode(console_core_color::Oklch {
      lightness: 0.98,
      chroma: 0.022,
      hue: console_core_color::Hue(335.0),
    });

    assert_eq!(text, hexcode.as_str());

    Ok(())
  }

  #[test]
  fn a_color_that_carries_ink_is_lifted_until_the_ink_clears() -> Result<(), Box<dyn Error>> {
    let two = declared(&format!(
      "{NIGHT}[pink]\nhue = 342\nchroma = 0.105\nlightness = 0.5\n\
             least = {{ on = [\"night\"], ratio = 7.0, lightness_contrast = 75.0, \
             carries = [\"night\"], carries_ratio = 7.0, carries_lightness_contrast = 75.0 }}\n"
    ))?;
    let got = resolve(&two)?;
    let pink = got.must("pink")?;
    let night = got.must("night")?;
    let Ok(ratio) = console_core_color::contrast(
      console_core_color::Ansi(pink),
      console_core_color::Ground(night),
    );
    let Ok(lightness_contrast) = console_core_color::lightness_contrast(
      console_core_color::Ansi(night),
      console_core_color::Ground(pink),
    );

    assert!(ratio >= 7.0);
    assert!(lightness_contrast >= 75.0);

    Ok(())
  }

  #[test]
  fn colors_are_solved_in_whatever_order_their_floors_need() -> Result<(), Box<dyn Error>> {
    let two = declared(&format!(
      "[text]\nhue = 335\nchroma = 0.022\n\
             least = {{ on = [\"night\"], ratio = 7.0, lightness_contrast = 75.0 }}\n{NIGHT}"
    ))?;
    let got = resolve(&two)?;
    let text = got.must("text")?;
    let night = got.must("night")?;
    let Ok(ratio) = console_core_color::contrast(
      console_core_color::Ansi(text),
      console_core_color::Ground(night),
    );

    assert!(ratio >= 7.0);

    Ok(())
  }

  #[test]
  fn a_cycle_is_named_rather_than_looped_over() -> Result<(), Box<dyn Error>> {
    let two = declared(
      "[one]\nhue = 0\nchroma = 0.05\nleast = { on = [\"two\"], ratio = 7.0, lightness_contrast = 75.0 }\n\
             [two]\nhue = 0\nchroma = 0.05\nleast = { on = [\"one\"], ratio = 7.0, lightness_contrast = 75.0 }\n",
    )?;

    let fault = resolve(&two).expect_err("neither can go first");
    assert!(
      ["one", "two"]
        .into_iter()
        .all(|needle| fault.0.contains(needle)),
      "{}",
      fault.0
    );

    Ok(())
  }

  #[test]
  fn a_shade_that_could_never_carry_the_ink_says_so() {
    let floor = Floor {
      ratio: 21.0,
      lightness_contrast: 100.0,
    };
    let fault = settle_until_it_carries(
      console_core_color::Oklch {
        lightness: 0.5,
        chroma: 0.105,
        hue: console_core_color::Hue(342.0),
      },
      "000000",
      floor,
    )
    .expect_err("no pink is white");
    assert!(fault.0.contains("carries"), "{}", fault.0);
  }

  #[test]
  fn a_floor_given_in_only_one_measure_is_refused_rather_than_guessed()
  -> Result<(), Box<dyn Error>> {
    let two = declared(&format!(
      "{NIGHT}[text]\nhue = 335\nchroma = 0.022\nlightness = 0.0\n\
             least = {{ on = [\"night\"], ratio = 10.0 }}\n"
    ))?;
    let fault = resolve(&two).expect_err("half a floor is not a floor");

    assert!(fault.0.contains("both measures"), "{}", fault.0);

    Ok(())
  }

  #[test]
  fn the_lightness_contrast_lifts_a_color_the_ratio_alone_would_have_left_where_it_was()
  -> Result<(), Box<dyn Error>> {
    let (loose, tight) = contrasted_pinks()?;
    let loose_2 = loose.must("pink")?;
    let tight_2 = tight.must("pink")?;
    let Ok(loose_ratio) = console_core_color::contrast(
      console_core_color::Ansi(loose_2),
      console_core_color::Ground(NIGHT_CODE),
    );
    let Ok(loose_lightness_contrast) = console_core_color::lightness_contrast(
      console_core_color::Ansi(loose_2),
      console_core_color::Ground(NIGHT_CODE),
    );
    let Ok(tight_lightness_contrast) = console_core_color::lightness_contrast(
      console_core_color::Ansi(tight_2),
      console_core_color::Ground(NIGHT_CODE),
    );

    assert!(loose_ratio >= 7.0, "the ratio alone is already clear");
    assert!(
      loose_lightness_contrast.abs() < 75.0,
      "and the Contrast alone is not"
    );
    assert_ne!(loose_2, tight_2, "so asking for both has to move it");
    assert!(tight_lightness_contrast.abs() >= 75.0);

    Ok(())
  }

  #[test]
  fn asking_for_a_color_no_one_declared_says_which_one() -> Result<(), Box<dyn Error>> {
    let palette: Palette = [("pink".to_string(), "ffb0c8".to_string())]
      .into_iter()
      .collect();
    let pink = palette.must("pink")?;

    assert_eq!(palette.get("mauve"), Ok(None));
    assert_eq!(pink, "ffb0c8");

    Ok(())
  }
}
