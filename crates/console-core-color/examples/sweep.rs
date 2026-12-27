use console_core_color::{Ansi, Floor, Ground, Hue, Oklch};
use console_core_never::Never;

enum Axis {
  Hue,
  Lightness,
  Chroma,
}

fn steps(axis: Axis) -> Result<impl Iterator<Item = f64>, Never> {
  let (step, count) = match axis {
    Axis::Hue => (7.0, 52_u32),
    Axis::Lightness => (0.05, 21),
    Axis::Chroma => (0.025, 9),
  };

  Ok((0..count).scan(0.0_f64, move |at, _| {
    let value = *at;
    *at += step;

    Some(value)
  }))
}

fn write_chroma(base: Oklch) -> Result<(), Never> {
  let Ok(chromas) = steps(Axis::Chroma);
  let Oklch { hue, lightness, .. } = base;

  for chroma in chromas {
    let Ok(asked) = base.with(chroma);
    let Ok(code) = console_core_color::hexcode(asked);
    let Ok(back) = console_core_color::to_oklch(&code);
    let Ok(fitted) = console_core_color::fit(asked);
    let Ok(lifted) = console_core_color::lift(&code, 0.07);
    let (back_lightness, back_chroma, back_hue) = (back.lightness, back.chroma, back.hue);

    println!(
      "hex {hue} {lightness} {chroma} {code} {fitted:.12} {back_lightness:.12} {back_chroma:.12} {back_hue:.12} {lifted}"
    );
  }

  Ok(())
}

fn sweep_space() -> Result<(), Never> {
  let Ok(hues) = steps(Axis::Hue);

  for hue in hues {
    let Ok(levels) = steps(Axis::Lightness);

    for lightness in levels {
      let Ok(()) = write_chroma(Oklch {
        hue: Hue(hue),
        lightness,
        chroma: 0.0,
      });
    }
  }

  Ok(())
}

fn said(
  found: Result<f64, console_core_color::Short>,
) -> Result<String, console_core_never::Never> {
  Ok(match found {
    Ok(value) => format!("{value:.15}"),
    Err(why) => why.0,
  })
}

fn write_clearing(
  hue: u32,
  floor: Floor,
  grounds: &[String],
) -> ::core::result::Result<(), ::console_core_never::Never> {
  let ratio = floor.ratio;
  let from = console_core_color::Oklch {
    lightness: 0.0,
    chroma: 0.09,
    hue: console_core_color::Hue(f64::from(hue)),
  };
  let Ok(top) = from.at(1.0);
  let light = console_core_color::lightest_clearing(from, grounds, floor);
  let dark = console_core_color::darkest_clearing(top, grounds, floor);

  println!(
    "clear {hue} {ratio} {} {}",
    {
      let Ok(answer) = said(light);
      answer
    },
    {
      let Ok(answer) = said(dark);
      answer
    }
  );
  Ok(())
}

fn sweep_clearing(grounds: &[String]) -> Result<(), Never> {
  for hue in (0..360).step_by(11) {
    for ratio in [3.0, 4.5, 7.0, 10.0] {
      let Ok(()) = write_clearing(
        hue,
        Floor {
          ratio,
          lightness_contrast: 0.0,
        },
        grounds,
      );
    }
  }

  Ok(())
}

fn write_over(Ansi(one): Ansi<'_>, Ground(other): Ground<'_>) -> Result<(), Never> {
  for alpha in [0.0, 0.075, 0.26, 0.5, 0.52, 0.88, 1.0] {
    let Ok(over) = console_core_color::over(
      console_core_color::Ansi(one),
      console_core_color::Ground(other),
      alpha,
    );

    println!("over {one} {other} {alpha} {over}");
  }

  Ok(())
}

fn write_against(
  one: &str,
  codes: &[&str],
) -> ::core::result::Result<(), ::console_core_never::Never> {
  for other in codes {
    let Ok(contrast) = console_core_color::contrast(
      console_core_color::Ansi(one),
      console_core_color::Ground(other),
    );

    println!("contrast {one} {other} {contrast:.12}");
    let Ok(()) = write_over(Ansi(one), Ground(other));
  }

  let Ok(luminance) = console_core_color::luminance(one);

  println!("lum {one} {luminance:.15}");
  Ok(())
}

fn sweep_codes() -> Result<(), Never> {
  let codes = [
    "000000", "ffffff", "7f7f7f", "808080", "ff8040", "123456", "fedcba",
  ];

  for one in codes {
    let Ok(()) = write_against(one, &codes);
  }

  Ok(())
}

fn main() {
  let Ok(()) = sweep_space();

  let grounds = ["2a1a24".to_string(), "3d2833".to_string()];

  let Ok(()) = sweep_clearing(&grounds);
  let Ok(()) = sweep_codes();
}
