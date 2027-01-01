#![cfg(unix)]

//! The palette says what this desktop looks like. These are the ways it can lie.
//!
//! Three things are checked, and the middle one is the reason the other two
//! are here. Colors can be wrong by being unreadable, which is what the
//! ratios are for. They can be wrong by having been changed in one file and
//! not in another, which is what the drift check is for. And the engine that
//! computes both can itself be wrong, which is what the vectors at the bottom
//! are for: they were produced by a different implementation in a different
//! language, and if this one ever stops agreeing with them then every number
//! in the report is a number no one should trust.

use console_core_iteration::reject::*;
use std::collections::BTreeSet;
use std::error::Error;
use std::path::{Path, PathBuf};

use console_core_color::{Ansi, Ground};
use console_operating_system_directory_listing::Descend;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;

fn root() -> Result<PathBuf, std::io::Error> {
  let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
  let Ok(repository) = console_repository::LocalFiles::run(console_repository::above(manifest));

  repository.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
}

const IS_WORD: fn(char) -> bool = |character| match character {
  '_' => true,
  _ => character.is_alphanumeric(),
};

const IS_NAME: fn(char) -> bool =
  |character| matches!(character, 'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '-');

fn run_of(said: &str, taken: impl Fn(char) -> bool) -> Result<(&str, &str), Never> {
  let prefix = said
    .find(|character: char| !taken(character))
    .and_then(|end| said.split_at_checked(end));

  Ok(match prefix {
    Some(split) => split,
    None => (said, ""),
  })
}

fn hex_six(said: &str) -> Result<Option<(&str, &str)>, Never> {
  let (code, after) = match said.split_at_checked(6) {
    Some(split) => split,
    None => return Ok(None),
  };

  Ok(
    code
      .chars()
      .all(|character| character.is_ascii_hexdigit())
      .then_some((code, after)),
  )
}

fn hex_word(said: &str) -> Result<Option<(&str, &str)>, Never> {
  let Ok(six) = hex_six(said);

  let (code, after) = match six {
    Some(six_2) => six_2,
    None => return Ok(None),
  };

  Ok((!after.chars().next().is_some_and(IS_WORD)).then_some((code, after)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Triple {
  Decimal,
  Other,
}

fn decimal_triple(said: &str) -> Result<Triple, Never> {
  let mut left = said;

  for band in 0..3u8 {
    let Ok(next) = decimal_band(left, band);

    left = match next {
      Some(rest) => rest,
      None => return Ok(Triple::Other),
    };
  }

  Ok(match left.len() {
    0 => Triple::Decimal,
    1.. => Triple::Other,
  })
}

fn decimal_band(left: &str, band: u8) -> Result<Option<&str>, Never> {
  let Ok((digits, after)) = run_of(left, |character| character.is_ascii_digit());

  match digits.len() {
    1..=3 => after_digits(after, band),
    0 | 4.. => Ok(None),
  }
}

fn after_digits(after: &str, band: u8) -> Result<Option<&str>, Never> {
  match band {
    2 => Ok(Some(after)),
    _ => separated(after),
  }
}

fn separated(after: &str) -> Result<Option<&str>, Never> {
  let past = match after.strip_prefix(',') {
    Some(past) => past,
    None => return Ok(None),
  };

  Ok(Some(match past.strip_prefix(char::is_whitespace) {
    Some(spaced) => spaced,
    None => past,
  }))
}

fn color_at<'a>(
  rest: &'a str,
  line: Option<&'a str>,
) -> Result<Option<(String, &'a str)>, Never> {
  let Ok(marked) = marked_color(rest);

  match marked {
    Some(found) => Ok(Some(found)),
    None => named_color(rest, line),
  }
}

fn marked_color(rest: &str) -> Result<Option<(String, &str)>, Never> {
  let Ok(hashed) = prefixed_hex(rest);

  match hashed {
    Some(found) => Ok(Some(found)),
    None => rgba_color(rest),
  }
}

fn prefixed_hex(rest: &str) -> Result<Option<(String, &str)>, Never> {
  for prefix in ["#", "0x"] {
    let Ok(word) = match rest.strip_prefix(prefix) {
      Some(after) => hex_word(after),
      None => Ok(None),
    };

    match word {
      Some((code, after)) => return Ok(Some((code.to_string(), after))),
      None => {}
    }
  }

  Ok(None)
}

fn rgba_color(rest: &str) -> Result<Option<(String, &str)>, Never> {
  let Ok(six) = match rest.strip_prefix("rgba(") {
    Some(after) => hex_six(after),
    None => Ok(None),
  };

  Ok(
    match six.and_then(|(code, after)| after.strip_prefix("ff)").map(|after_2| (code, after_2))) {
      Some((code, after)) => Some((code.to_string(), after)),
      None => None,
    },
  )
}

fn named_color<'a>(
  rest: &'a str,
  candidate: Option<&'a str>,
) -> Result<Option<(String, &'a str)>, Never> {
  let line = match candidate {
    Some(line) => line,
    None => return Ok(None),
  };
  let Ok((named, after)) = run_of(line, IS_WORD);
  let value = match (named.is_empty(), after.strip_prefix('=')) {
    (false, Some(value)) => value,
    (true, Some(_)) | (true, None) | (false, None) => return Ok(None),
  };
  let past_line = rest.strip_prefix(line);

  let Ok(color) = assigned_color(value);

  Ok(color.zip(past_line))
}

fn assigned_color(value: &str) -> Result<Option<String>, Never> {
  let Ok(six) = hex_six(value);

  match six {
    Some((code, "")) => Ok(Some(code.to_string())),
    Some(_) | None => {
      let Ok(decimal) = decimal_triple(value);

      Ok(match decimal {
        Triple::Decimal => Some(value.to_string()),
        Triple::Other => None,
      })
    }
  }
}

fn colors_in(text: &str) -> Result<Vec<String>, Never> {
  let found = iterate((Vec::new(), text, Opens::Line), color_step);

  Ok(match found {
    Ok(found_2) => found_2,
    Err(_endless) => Vec::new(),
  })
}

fn color_step(
  state: (Vec<String>, &str, Opens),
) -> Result<Step<(Vec<String>, &str, Opens), Vec<String>>, Never> {
  let (mut found, rest, opens) = state;

  match rest.len() {
    0 => return Ok(Step::Halt(found)),
    1.. => {}
  }

  let line = match opens {
    Opens::Line => rest.split('\n').next(),
    Opens::Within => None,
  };
  let Ok(color) = color_at(rest, line);
  let Ok((rest_2, opens_3)) = stepped(color, rest, &mut found);

  Ok(Step::Again((found, rest_2, opens_3)))
}

fn stepped<'a>(
  color: Option<(String, &'a str)>,
  rest: &'a str,
  found: &mut Vec<String>,
) -> Result<(&'a str, Opens), Never> {
  match color {
    Some((code, after)) => {
      found.push(code);

      Ok((after, Opens::Within))
    }
    None => advanced(rest),
  }
}

fn advanced(rest: &str) -> Result<(&str, Opens), Never> {
  let mut chars = rest.chars();
  let opens = match chars.next() {
    Some('\n') => Opens::Line,
    Some(_) | None => Opens::Within,
  };

  Ok((chars.as_str(), opens))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opens {
  Line,
  Within,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holding {
  Color,
  Colorless,
}

fn holds_a_color(text: &str) -> Result<Holding, Never> {
  let Ok(colors) = colors_in(text);

  Ok(match colors.len() {
    0 => Holding::Colorless,
    1.. => Holding::Color,
  })
}

fn names_asked(code: &str) -> Result<Vec<String>, Never> {
  let found = iterate((Vec::new(), code), name_step);

  Ok(match found {
    Ok(found_2) => found_2,
    Err(_endless) => Vec::new(),
  })
}

fn name_step(
  state: (Vec<String>, &str),
) -> Result<Step<(Vec<String>, &str), Vec<String>>, Never> {
  let (mut found, left) = state;
  let after = match left.split_once('@') {
    Some((_, after)) => after,
    None => return Ok(Step::Halt(found)),
  };
  let left_2 = take_name(after, &mut found)?;

  Ok(Step::Again((found, left_2)))
}

fn take_name<'a>(after: &'a str, found: &mut Vec<String>) -> Result<&'a str, Never> {
  let variable = after
    .chars()
    .next()
    .reject(|character| !matches!(*character, 'a'..='z' | 'A'..='Z' | '_'))
    .map(|_| {
      let Ok(parsed) = run_of(after, IS_NAME);

      parsed
    });

  Ok(match variable {
    Some((name, rest)) => {
      found.push(name.to_string());

      rest
    }
    None => after,
  })
}

fn property_held(line: &str) -> Result<Option<String>, Never> {
  let after = match line.trim_start().strip_prefix("--") {
    Some(after) => after,
    None => return Ok(None),
  };
  let Ok((run, rest)) = run_of(after, IS_NAME);

  Ok(match run.len() {
    0 => None,
    1.. => rest
      .trim_start()
      .strip_prefix(':')
      .map(|_| format!("--{run}")),
  })
}

fn properties_asked(code: &str) -> Result<Vec<(String, char)>, Never> {
  let found = iterate((Vec::new(), code), property_step);

  Ok(match found {
    Ok(found_2) => found_2,
    Err(_endless) => Vec::new(),
  })
}

fn property_step(
  state: (Vec<(String, char)>, &str),
) -> Result<Step<(Vec<(String, char)>, &str), Vec<(String, char)>>, Never> {
  let (mut found, left) = state;
  let after = match left.split_once("var(") {
    Some((_, after)) => after,
    None => return Ok(Step::Halt(found)),
  };
  let Ok(asked) = asked_at(after);
  let left_2 = match asked {
    Some((name, closed, rest)) => {
      found.push((name, closed));

      rest
    }
    None => after,
  };

  Ok(Step::Again((found, left_2)))
}

fn asked_at(after: &str) -> Result<Option<(String, char, &str)>, Never> {
  let named = match after.trim_start().strip_prefix("--") {
    Some(named) => named,
    None => return Ok(None),
  };

  closed_name(named)
}

fn closed_name(named: &str) -> Result<Option<(String, char, &str)>, Never> {
  let Ok((run, tail)) = run_of(named, IS_NAME);

  match run.len() {
    0 => return Ok(None),
    1.. => {}
  }

  let mut chars = tail.trim_start().chars();

  Ok(match chars.next() {
    Some(closed @ (',' | ')')) => Some((format!("--{run}"), closed, chars.as_str())),
    Some(_) | None => None,
  })
}

fn every_file(files: &Path) -> Result<Vec<(PathBuf, String)>, Never> {
  let Ok(mut paths) = listed(files);

  paths.sort();
  read_paths(paths)
}

fn listed(files: &Path) -> Result<Vec<PathBuf>, Never> {
  let Ok(listing) = console_operating_system_directory_listing::LocalDirectories::run(
    console_operating_system_directory_listing::recursive(files, |at| {
      match at.file_name().and_then(std::ffi::OsStr::to_str) {
        Some("__pycache__") => Descend::Past,
        Some(_) | None => Descend::Into,
      }
    }),
  );

  Ok(
    listing
      .flat_map(|entry| match entry {
        Ok(path) => (!path.ends_with("__pycache__")).then_some(path),
        Err(_unlisted) => None,
      })
      .collect(),
  )
}

fn read_paths(paths: Vec<PathBuf>) -> Result<Vec<(PathBuf, String)>, Never> {
  let mut carried = Vec::new();

  for path in paths {
    let contents = read_carried(&path)?;

    match contents {
      Some(text) => carried.push((path, text)),
      None => {}
    }
  }

  Ok(carried)
}

fn read_carried(path: &Path) -> Result<Option<String>, Never> {
  let read = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(path),
  );

  Ok(match read.map(String::from_utf8) {
    Ok(Ok(text)) => Some(text),
    Ok(Err(_not_text)) => None,
    Err(_unreadable) => None,
  })
}

fn forms<'a>(codes: impl Iterator<Item = &'a str>) -> Result<BTreeSet<String>, Never> {
  let mut found = BTreeSet::new();

  for code in codes {
    let decimal: Vec<String> = [code.get(0..2), code.get(2..4), code.get(4..6)]
      .into_iter()
      .map(
        |pair| match pair.map(|pair_2| u8::from_str_radix(pair_2, 16)) {
          Some(Ok(band)) => band.to_string(),
          Some(Err(_not_hex)) => "0".to_string(),
          None => "0".to_string(),
        },
      )
      .collect();

    found.insert(code.to_lowercase());
    found.insert(decimal.join(","));
  }

  Ok(found)
}

const AT_RULES: [&str; 16] = [
  "import",
  "define-color",
  "media",
  "keyframes",
  "supports",
  "namespace",
  "charset",
  "font-face",
  "layer",
  "property",
  "container",
  "page",
  "document",
  "scope",
  "starting-style",
  "else",
];

fn sheets(root: &Path) -> Result<Vec<(PathBuf, String)>, Never> {
  let mut sheets = Vec::new();

  for tree in [root.join("files"), root.join("crates")] {
    let Ok(carried) = every_file(&tree);

    sheets.extend(
      carried
        .into_iter()
        .reject(|(path, _)| !path.extension().is_some_and(|end| end == "css")),
    );
  }

  Ok(sheets)
}

fn uncommented(line: &str) -> Result<&str, Never> {
  Ok(match line.split_once("/*") {
    Some((code, _comment)) => code,
    None => line,
  })
}

fn shown<'a>(path: &'a Path, under: &Path) -> Result<std::path::Display<'a>, Never> {
  Ok(match path.strip_prefix(under) {
    Ok(inside) => inside.display(),
    Err(_outside) => path.display(),
  })
}

mod the_names {
  use super::*;

  #[test]
  fn every_name_the_desktop_asks_for_is_defined() -> Result<(), Box<dyn Error>> {
    let root = root()?;
    let files = root.join("files");
    let Ok(sheets) = sheets(&root);
    let rules: BTreeSet<&str> = AT_RULES.into_iter().collect();

    assert!(
      !sheets.is_empty(),
      "no stylesheets under {}",
      files.display()
    );

    let defined: BTreeSet<String> = sheets
      .iter()
      .flat_map(|(_, said)| {
        said
          .lines()
          .flat_map(|line| line.trim().strip_prefix("@define-color "))
          .flat_map(|rest| rest.split_whitespace().next())
          .map(str::to_string)
      })
      .collect();

    assert!(
      defined.contains("fill"),
      "the palette defines no `fill`, and the strip asks for it"
    );

    let mut missing: Vec<String> = Vec::new();

    for (path, said) in &sheets {
      for line in said.lines() {
        let Ok(code) = uncommented(line);
        let Ok(names) = names_asked(code);

        for name in names
          .into_iter()
          .reject(|name| rules.contains(name.as_str()))
          .reject(|name| defined.contains(name))
        {
          let Ok(shown) = shown(path, &files);

          missing.push(format!("{shown} asks for @{name}, which nothing defines"));
        }
      }
    }

    missing.dedup();

    assert!(
      missing.is_empty(),
      "a color no one defined is a rule GTK drops:\n  {}",
      missing.join("\n  ")
    );

    Ok(())
  }

  #[test]
  fn every_property_the_browser_asks_for_is_defined() -> Result<(), Box<dyn Error>> {
    let root = root()?;
    let files = root.join("files");
    let Ok(sheets) = sheets(&root);

    let defined: BTreeSet<String> = sheets
      .iter()
      .flat_map(|(_, said)| {
        said.lines().flat_map(|line| {
          let Ok(held) = property_held(line);

          held
        })
      })
      .collect();

    assert!(
      defined.contains("--text"),
      "the browser's palette defines nothing"
    );

    let mut missing: Vec<String> = Vec::new();

    for (path, said) in &sheets {
      for line in said.lines() {
        let Ok(code) = uncommented(line);
        let Ok(asked) = properties_asked(code);

        for (name, _) in asked
          .into_iter()
          .reject(|(_, closed)| *closed == ',')
          .reject(|(name, _)| defined.contains(name))
        {
          let Ok(shown) = shown(path, &files);

          missing.push(format!(
            "{shown} asks for var({name}), which nothing defines"
          ));
        }
      }
    }

    missing.dedup();

    assert!(
      missing.is_empty(),
      "a property no one defined is a declaration the browser throws away:\n  {}",
      missing.join("\n  ")
    );

    Ok(())
  }
}

mod the_engine {
  use super::*;

  const VECTORS: [(f64, f64, f64, &str, f64); 11] = [
    (0.125, 0.014, 318.0, "08050a", 1.3119),
    (0.215, 0.020, 318.0, "1d1720", 1.1372),
    (0.290, 0.026, 318.0, "312734", 1.0814),
    (0.480, 0.030, 318.0, "655969", 2.3433),
    (0.560, 0.038, 318.0, "7e6e83", 3.2692),
    (0.860, 0.022, 335.0, "dbccd7", 10.0245),
    (0.760, 0.038, 332.0, "c0a9bc", 7.0917),
    (0.855, 0.105, 342.0, "ffb5e2", 9.5312),
    (0.855, 0.080, 178.0, "95e1cf", 10.2588),
    (0.855, 0.095, 20.0, "ffbbba", 9.6117),
    (0.930, 0.085, 238.0, "d1ecff", 12.6153),
  ];

  #[test]
  fn it_agrees_with_the_other_implementation() {
    for (lightness, chroma, hue, expected, ratio) in VECTORS {
      let Ok(got) = console_core_color::hexcode(console_core_color::Oklch {
        lightness,
        chroma,
        hue: console_core_color::Hue(hue),
      });

      assert_eq!(got, expected, "at oklch({lightness} {chroma} {hue})");

      let Ok(reached) = console_core_color::contrast(Ansi(&got), Ground("2b212e"));

      assert!(
        (reached - ratio).abs() < 1e-4,
        "#{got} on #2b212e is {reached:.4}:1, recorded as {ratio}:1"
      );
    }
  }

  const APCA: [(&str, &str, f64); 3] = [
    ("000000", "ffffff", 106.04),
    ("ffffff", "000000", -107.88),
    ("888888", "ffffff", 63.06),
  ];

  #[test]
  fn the_apca_numbers_are_the_published_ones() {
    for (ink, ground, expected) in APCA {
      let Ok(got) = console_core_color::lightness_contrast(Ansi(ink), Ground(ground));

      assert!(
        (got - expected).abs() < 0.01,
        "#{ink} on #{ground} is Contrast {got:.3}, published as Contrast {expected}"
      );
    }
  }

  #[test]
  fn the_polarity_is_the_whole_point_and_is_not_symmetric() {
    let Ok(one) = console_core_color::contrast(Ansi("000000"), Ground("ffffff"));
    let Ok(other) = console_core_color::contrast(Ansi("ffffff"), Ground("000000"));
    let Ok(white_on_black) =
      console_core_color::lightness_contrast(Ansi("ffffff"), Ground("000000"));
    let Ok(black_on_white) =
      console_core_color::lightness_contrast(Ansi("000000"), Ground("ffffff"));

    assert_eq!(one, other);
    assert_ne!(
      white_on_black.abs().partial_cmp(&black_on_white.abs()),
      Some(core::cmp::Ordering::Equal)
    );
  }

  #[test]
  fn a_color_on_itself_is_no_contrast_in_either_measure() {
    let Ok(ratio) = console_core_color::contrast(Ansi("372c3a"), Ground("372c3a"));
    let Ok(lightness_contrast) =
      console_core_color::lightness_contrast(Ansi("372c3a"), Ground("372c3a"));

    assert!((ratio - 1.0).abs() < 1e-12);
    assert_eq!(lightness_contrast, 0.0);
  }

  #[test]
  fn wcag_flatters_a_dark_pair_and_apca_does_not() {
    let Ok(on_black) = console_core_color::contrast(Ansi("767676"), Ground("000000"));
    let Ok(on_white) = console_core_color::contrast(Ansi("767676"), Ground("ffffff"));

    assert!(on_black > on_white, "{on_black} should beat {on_white}");

    let Ok(black) = console_core_color::lightness_contrast(Ansi("767676"), Ground("000000"));
    let Ok(white) = console_core_color::lightness_contrast(Ansi("767676"), Ground("ffffff"));

    let (lightness_contrast_black, lightness_contrast_white) = (black.abs(), white.abs());
    assert!(
      lightness_contrast_black < lightness_contrast_white,
      "Contrast {lightness_contrast_black} should be under Contrast {lightness_contrast_white}"
    );
  }
}

mod the_palette {
  use super::*;

  #[test]
  fn every_pairing_clears_what_it_declares() -> Result<(), Box<dyn Error>> {
    let done = check()?;

    assert!(done.status.success(), "{}{}", done.stdout, done.stderr);
    assert!(
      done.stdout.contains("all clearing both measures"),
      "{}",
      done.stdout
    );

    Ok(())
  }

  #[test]
  fn the_files_say_what_the_palette_says() -> Result<(), Box<dyn Error>> {
    let done = check()?;

    assert!(
      done.status.success(),
      "a themed file no longer matches theme/palette.toml. Run `just theme`.\n{}{}",
      done.stdout,
      done.stderr
    );

    Ok(())
  }

  #[test]
  fn every_color_says_what_it_is_for() -> Result<(), Box<dyn Error>> {
    let root = root()?;
    let palette_text = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(root.join("theme/palette.toml")),
    )?;
    let configuration: toml::Table = palette_text.parse()?;
    let colors = configuration
      .get("color")
      .and_then(toml::Value::as_table)
      .ok_or("no colors")?;

    for (name, declaration) in colors {
      let spent = declaration.get("spent").and_then(toml::Value::as_str);

      assert!(
        spent.is_some_and(|description| !description.is_empty()),
        "{name} does not say what it is spent on"
      );
    }

    Ok(())
  }
}

mod the_tree {
  use super::*;

  fn known_colors(spent: &[(String, String)]) -> Result<BTreeSet<String>, Box<dyn Error>> {
    let lift = bright_lift()?;
    let mut lifted = Vec::new();

    for (_, code) in spent {
      let Ok(code_2) = console_core_color::lift(code, lift);

      lifted.push(code_2);
    }

    let Ok(declared) = forms(spent.iter().map(|(_, code)| code.as_str()));
    let Ok(brightened) = forms(lifted.iter().map(String::as_str));

    Ok(declared.into_iter().chain(brightened).collect())
  }

  #[test]
  fn no_file_anywhere_carries_a_color_from_outside_the_palette() -> Result<(), Box<dyn Error>> {
    let root = root()?;
    let spent = spent()?;
    let known = known_colors(&spent)?;
    let Ok(carried) = every_file(&root.join("files"));

    for (path, text) in carried {
      let Ok(colors) = colors_in(&text);

      for found in colors {
        let written = found.to_lowercase().replace(' ', "");
        let Ok(shown) = shown(&path, &root);

        assert!(
          known.contains(&written),
          "{shown} carries #{written}, which is not a color theme/palette.toml declares"
        );
      }
    }

    Ok(())
  }

  #[test]
  fn only_the_palette_holds_a_color() -> Result<(), Box<dyn Error>> {
    let allowed: BTreeSet<String> = [
      "home/@user@/.config/console/hypr/hyprland.lua",
      "home/@user@/.config/console/kdeglobals",
      "home/@user@/.config/kdeglobals",
      "home/@user@/.config/console/palette.css",
      "home/@user@/.config/console/palette.toml",
      "home/@user@/.librewolf/console/chrome/palette.css",
      "home/@user@/.librewolf/console/user.ts",
      "usr/local/lib/console/palette.sh",
      "usr/share/icons/console-placeholder.svg",
    ]
    .iter()
    .map(|name| name.to_string())
    .collect();
    let root = root()?;
    let files = root.join("files");
    let Ok(carried) = every_file(&files);
    let mut holding: BTreeSet<String> = BTreeSet::new();

    for (path, text) in carried {
      let Ok(holds) = holds_a_color(&text);
      let Ok(shown) = shown(&path, &files);

      match holds {
        Holding::Color => holding.insert(shown.to_string()),
        Holding::Colorless => continue,
      };
    }

    assert_eq!(
      holding, allowed,
      "a file outside the palette has grown a color, or one inside it has lost \
             the only color it had"
    );

    Ok(())
  }

  #[test]
  fn every_color_is_spent() -> Result<(), Box<dyn Error>> {
    let root = root()?;
    let Ok(carried) = every_file(&root.join("files"));
    let written: String = carried
      .into_iter()
      .map(|(_, text)| text.to_lowercase())
      .collect();

    let spent = spent()?;

    for (name, code) in spent {
      assert!(
        written.contains(&code.to_lowercase()),
        "{name} (#{code}) is declared and never used"
      );
    }

    Ok(())
  }
}

struct Output {
  status: std::process::ExitStatus,
  stdout: String,
  stderr: String,
}

fn check() -> Result<Output, Box<dyn Error>> {
  let root = root()?;
  let done = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) =
        console_device_external_programs::command_for(env!("CARGO_BIN_EXE_console-palette"));
      prepared_command
    }
    .arg("--check")
    .current_dir(root),
  )?;

  Ok(Output {
    status: done.status,
    stdout: { String::from_utf8(done.stdout)? },
    stderr: { String::from_utf8(done.stderr)? },
  })
}

fn spent() -> Result<Vec<(String, String)>, Box<dyn Error>> {
  let root = root()?;
  let report = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(root.join("theme/report.md")),
  )?;

  colors_from_report(&report)
}

fn colors_from_report(report: &str) -> Result<Vec<(String, String)>, Box<dyn Error>> {
  let mut spent = Vec::new();

  for line in report.lines() {
    let Ok(color) = color_from_line(line);

    spent.extend(color);
  }

  Ok(spent)
}

fn color_from_line(line: &str) -> Result<Option<(String, String)>, Never> {
  let mut cells = line.split('|').map(str::trim);
  let (name, code) = match (cells.next(), cells.next(), cells.next()) {
    (Some(""), Some(name), Some(code)) => (name, code),
    (Some(_), Some(_), Some(_))
    | (Some(_), Some(_), None)
    | (Some(_), None, _)
    | (None, _, _) => return Ok(None),
  };

  match (name.starts_with('`'), code.starts_with("`#")) {
    (true, true) => {}
    (true, false) | (false, true) | (false, false) => return Ok(None),
  }

  let code_2 = code.trim_matches('`').trim_start_matches('#');
  let color = code_2
    .as_bytes()
    .as_array::<6>()
    .is_some_and(|sequence| sequence.iter().all(u8::is_ascii_hexdigit))
    .then(|| (name.trim_matches('`').to_string(), code_2.to_string()));

  Ok(color)
}

fn bright_lift() -> Result<f64, Box<dyn Error>> {
  let root = root()?;
  let declared = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(root.join("theme/palette.toml")),
  )?;
  let configuration: toml::Table = declared.parse()?;

  let lift = configuration
    .get("terminal")
    .and_then(|terminal| terminal.get("bright_lift"))
    .and_then(toml::Value::as_float)
    .ok_or("a number")?;

  Ok(lift)
}

mod the_scanner {
  use super::*;

  fn strings(said: &[&str]) -> Result<Vec<String>, Never> {
    Ok(said.iter().map(|said_2| said_2.to_string()).collect())
  }

  #[test]
  fn six_hex_digits_are_a_color_and_seven_are_something_else() {
    assert_eq!(colors_in("#123456"), strings(&["123456"]));
    assert_eq!(colors_in("#1234567"), strings(&[]));
    assert_eq!(colors_in("#12345"), strings(&[]));
    assert_eq!(colors_in("0xAABBCC."), strings(&["AABBCC"]));
    assert_eq!(colors_in("0xAABBCCD"), strings(&[]));
    assert_eq!(colors_in("#aabbcc\u{00e9}"), strings(&[]));
  }

  #[test]
  fn a_color_with_an_alpha_is_only_the_opaque_one() {
    assert_eq!(colors_in("rgba(112233ff)"), strings(&["112233"]));
    assert_eq!(colors_in("rgba(112233fe)"), strings(&[]));
  }

  #[test]
  fn a_name_and_a_value_are_a_color_only_as_the_whole_line() {
    assert_eq!(colors_in("fg=aabbcc"), strings(&["aabbcc"]));
    assert_eq!(colors_in(" fg=aabbcc"), strings(&[]));
    assert_eq!(colors_in("fg=aabbccd"), strings(&[]));
    assert_eq!(colors_in("a=b=aabbcc"), strings(&[]));
    assert_eq!(
      colors_in("#aabbcc\nfg=1,2,3\n0xddeeff\n"),
      strings(&["aabbcc", "1,2,3", "ddeeff"])
    );
  }

  #[test]
  fn three_numbers_are_a_color_and_a_fourth_digit_is_not() {
    assert_eq!(colors_in("fg=1,2,3"), strings(&["1,2,3"]));
    assert_eq!(colors_in("fg=1, 2, 3"), strings(&["1, 2, 3"]));
    assert_eq!(colors_in("fg=1,  2,3"), strings(&[]));
    assert_eq!(colors_in("fg=1234,2,3"), strings(&[]));
    assert_eq!(colors_in("fg=1,2"), strings(&[]));
  }

  #[test]
  fn a_name_starts_with_a_letter_and_carries_on_with_more_than_letters() {
    assert_eq!(
      names_asked("@name @-bad @_x-9 a@b @@c"),
      strings(&["name", "_x-9", "b", "c"])
    );
  }

  #[test]
  fn a_property_is_declared_only_where_a_declaration_can_start() {
    assert_eq!(property_held("  --x : red;"), Ok(Some("--x".to_string())));
    assert_eq!(property_held("--x:red"), Ok(Some("--x".to_string())));
    assert_eq!(property_held("x --y: red"), Ok(None));
    assert_eq!(property_held("-- : red"), Ok(None));
  }

  #[test]
  fn what_closed_a_var_is_the_difference_between_asking_and_preferring() {
    assert_eq!(
      properties_asked("var(--a) var(--b, x) var(--c)"),
      Ok(vec![
        ("--a".to_string(), ')'),
        ("--b".to_string(), ','),
        ("--c".to_string(), ')')
      ])
    );
    assert_eq!(
      properties_asked("var( --a )"),
      Ok(vec![("--a".to_string(), ')')])
    );
    assert_eq!(properties_asked("var(--a;"), Ok(Vec::new()));
    assert_eq!(properties_asked("var(--)"), Ok(Vec::new()));
  }
}
