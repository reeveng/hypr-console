fn main() {
  let steps = |step: f64, count: u32| {
    (0..count).scan(0.0_f64, move |at, _| {
      let value = *at;
      *at += step;

      Some(value)
    })
  };

  for hue in steps(7.0, 52) {
    for lightness in steps(0.05, 21) {
      for chroma in steps(0.025, 9) {
        let asked = console_core_color::Oklch {
          lightness,
          chroma,
          hue: console_core_color::Hue(hue),
        };

        let Ok(code) = console_core_color::hexcode(asked);
        let Ok(back) = console_core_color::to_oklch(&code);
        let Ok(fitted) = console_core_color::fit(asked);
        let Ok(lifted) = console_core_color::lift(&code, 0.07);

        let (back_lightness, back_chroma, back_hue) = (back.lightness, back.chroma, back.hue);

        println!(
          "hex {hue} {lightness} {chroma} {code} {fitted:.12} {back_lightness:.12} {back_chroma:.12} {back_hue:.12} {lifted}"
        );
      }
    }
  }

  let grounds = ["2a1a24".to_string(), "3d2833".to_string()];

  let said = |found: Result<f64, console_core_color::Short>| match found {
    Ok(value) => format!("{value:.15}"),
    Err(why) => why.0,
  };

  for hue in (0..360).step_by(11) {
    for ratio in [3.0, 4.5, 7.0, 10.0] {
      let floor = console_core_color::Floor {
        ratio,
        lightness_contrast: 0.0,
      };
      let from = console_core_color::Oklch {
        lightness: 0.0,
        chroma: 0.09,
        hue: console_core_color::Hue(f64::from(hue)),
      };
      let Ok(top) = from.at(1.0);

      let light = console_core_color::lightest_clearing(from, &grounds, floor);
      let dark = console_core_color::darkest_clearing(top, &grounds, floor);
      println!("clear {hue} {ratio} {} {}", said(light), said(dark));
    }
  }

  let codes = [
    "000000", "ffffff", "7f7f7f", "808080", "ff8040", "123456", "fedcba",
  ];

  for one in codes {
    for other in codes {
      let Ok(contrast) = console_core_color::contrast(
        console_core_color::Ansi(one),
        console_core_color::Ground(other),
      );

      println!("contrast {one} {other} {contrast:.12}");

      for alpha in [0.0, 0.075, 0.26, 0.5, 0.52, 0.88, 1.0] {
        let Ok(over) = console_core_color::over(
          console_core_color::Ansi(one),
          console_core_color::Ground(other),
          alpha,
        );

        println!("over {one} {other} {alpha} {over}");
      }
    }

    let Ok(luminance) = console_core_color::luminance(one);

    println!("lum {one} {luminance:.15}");
  }
}
