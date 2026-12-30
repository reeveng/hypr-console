//! Qt's colors.
//!
//! Qt applications ask for a role rather than a color, and Fusion answers out
//! of this file, so a file manager and a print dialogue arrive already wearing
//! the palette without a widget theme being installed to do it.

use crate::palette::Palette;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_color::Short;

fn rgb(code: &str) -> Result<String, Short> {
  let code_2 = code.trim_start_matches('#');
  let mut said: Vec<String> = Vec::new();

  for at in [0usize, 2, 4] {
    let pair = code_2.get(at..at.within_limits_add(2)).ok_or_else(|| {
      Short(format!(
        "{code} is not the six hex digits a color is",
        code = code_2
      ))
    })?;
    let number = u8::from_str_radix(pair, 16).map_err(|why| {
      Short(format!(
        "{pair}, in {code}, is not a hex number: {why}",
        code = code_2
      ))
    })?;
    said.push(number.to_string());
  }

  Ok(said.join(","))
}

const INK: [(&str, &str); 10] = [
  ("DecorationFocus", "pink"),
  ("DecorationHover", "pink"),
  ("ForegroundActive", "peach"),
  ("ForegroundInactive", "soft"),
  ("ForegroundLink", "sky"),
  ("ForegroundNegative", "coral"),
  ("ForegroundNeutral", "butter"),
  ("ForegroundNormal", "text"),
  ("ForegroundPositive", "leaf"),
  ("ForegroundVisited", "mauve"),
];

const SECTIONS: [(&str, &str, &str); 6] = [
  ("Colors:Button", "panel", "ground"),
  ("Colors:Complementary", "ground", "night"),
  ("Colors:Header", "ground", "night"),
  ("Colors:Tooltip", "panel", "ground"),
  ("Colors:View", "night", "ground"),
  ("Colors:Window", "ground", "night"),
];

const ON_A_SELECTION: [&str; 8] = [
  "ForegroundActive",
  "ForegroundInactive",
  "ForegroundLink",
  "ForegroundNegative",
  "ForegroundNeutral",
  "ForegroundNormal",
  "ForegroundPositive",
  "ForegroundVisited",
];

fn role_rgb(palette: &Palette, role: &str) -> Result<String, Short> {
  palette.must(role).and_then(rgb)
}

pub fn spend(palette: &Palette) -> Result<String, Short> {
  let mut lines: Vec<String> = Vec::new();

  write_sections(palette, &mut lines)?;
  write_selection(palette, &mut lines)?;
  write_window_manager(palette, &mut lines)?;

  Ok(lines.join("\n"))
}

fn write_sections(palette: &Palette, lines: &mut Vec<String>) -> Result<(), Short> {
  for (name, normal, alternate) in SECTIONS {
    lines.push(format!("[{name}]"));
    let second = role_rgb(palette, alternate)?;
    let first = role_rgb(palette, normal)?;

    lines.push(format!("BackgroundAlternate={second}"));
    lines.push(format!("BackgroundNormal={first}"));
    write_ink(palette, lines)?;
    lines.push(String::new());
  }

  Ok(())
}

fn write_ink(palette: &Palette, lines: &mut Vec<String>) -> Result<(), Short> {
  for (role, color) in INK {
    let ink = role_rgb(palette, color)?;

    lines.push(format!("{role}={ink}"));
  }

  Ok(())
}

fn write_selection(palette: &Palette, lines: &mut Vec<String>) -> Result<(), Short> {
  lines.push("[Colors:Selection]".to_string());

  let pink = role_rgb(palette, "pink")?;
  let night = role_rgb(palette, "night")?;

  for name in [
    "BackgroundAlternate",
    "BackgroundNormal",
    "DecorationFocus",
    "DecorationHover",
  ] {
    lines.push(format!("{name}={pink}"));
  }

  for role in ON_A_SELECTION {
    lines.push(format!("{role}={night}"));
  }

  lines.push(String::new());

  Ok(())
}

fn write_window_manager(palette: &Palette, lines: &mut Vec<String>) -> Result<(), Short> {
  lines.push("[WM]".to_string());

  for (name, role) in [
    ("activeBackground", "panel"),
    ("activeBlend", "pink"),
    ("activeForeground", "text"),
    ("inactiveBackground", "ground"),
    ("inactiveBlend", "soft"),
    ("inactiveForeground", "soft"),
  ] {
    let color = role_rgb(palette, role)?;

    lines.push(format!("{name}={color}"));
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::spend::tests::blossom;
  use console_core_iteration::reject::*;
  use std::error::Error;

  #[test]
  fn a_color_is_three_decimal_numbers() {
    assert_eq!(rgb("000000"), Ok("0,0,0".to_string()));
    assert_eq!(rgb("ffffff"), Ok("255,255,255".to_string()));
    assert_eq!(rgb("#ff8040"), Ok("255,128,64".to_string()));
    assert!(
      matches!(rgb("nope"), Err(Short(_))),
      "a code that is not a color is said rather than drawn"
    );
  }

  #[test]
  fn every_section_qt_asks_for_is_written() -> Result<(), Box<dyn Error>> {
    let palette = blossom()?;
    let ini = spend(&palette)?;

    for (name, _, _) in SECTIONS {
      assert!(ini.contains(&format!("[{name}]")), "{name} is missing");
    }

    assert!(ini.contains("[Colors:Selection]"));
    assert!(ini.contains("[WM]"));

    Ok(())
  }

  fn selection_ink() -> Result<(String, String), Box<dyn Error>> {
    let palette = blossom()?;
    let ini = spend(&palette)?;
    let (_, after_heading) = ini.split_once("[Colors:Selection]").ok_or("the section")?;
    let selection = after_heading
      .split_once("[WM]")
      .map_or(after_heading, |(head, _)| head);
    let dark_ink = palette.must("night")?;
    let night = rgb(dark_ink)?;

    Ok((selection.to_string(), night))
  }

  #[test]
  fn every_foreground_on_a_selection_is_the_dark_ink() -> Result<(), Box<dyn Error>> {
    let (selection, night) = selection_ink()?;

    for role in ON_A_SELECTION {
      assert!(
        selection.contains(&format!("{role}={night}")),
        "{role} on a selection is not the dark ink"
      );
    }

    Ok(())
  }

  #[test]
  fn it_parses_as_the_ini_qt_would_read() -> Result<(), Box<dyn Error>> {
    let palette = blossom()?;
    let spent = spend(&palette)?;

    for line in spent.lines().reject(|line| line.is_empty()) {
      let shaped = match line.as_bytes() {
        [b'[', .., b']'] => true,
        _ => line.contains('='),
      };
      assert!(shaped, "{line:?} is neither a section nor a setting");
    }

    Ok(())
  }
}
