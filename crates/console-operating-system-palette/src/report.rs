//! The numbers, written down where someone can read them without running this.

use console_core_color::{Ansi, Ground};
use console_core_never::Never;

use crate::measure::Row;
use console_operating_system_palette::configuration::{Configuration, LightnessContrast, Ratio};
use console_operating_system_palette::palette::Palette;
use console_operating_system_palette::terminal::{SLOTS, Shade, Terminal};

pub fn ratio(Ratio(value): Ratio) -> Result<String, Never> {
  Ok(format!("{value}"))
}

pub fn asked_lightness_contrast(
  LightnessContrast(value): LightnessContrast,
) -> Result<String, Never> {
  Ok(match value.partial_cmp(&0.0) {
    Some(std::cmp::Ordering::Greater) => format!("Contrast {value}"),
    Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal) | None => "--".to_string(),
  })
}

pub fn write(
  configuration: &Configuration,
  palette: &Palette,
  rows: &[Row],
  terminal: &Terminal,
) -> Result<String, console_core_color::Short> {
  let Ok(head) = head(configuration);
  let colors = colors(configuration, palette)?;
  let Ok(asked) = requested_section(rows);
  let Ok(sixteen) = sixteen(terminal);

  let lines: Vec<String> = head
    .into_iter()
    .chain(colors)
    .chain(asked)
    .chain(sixteen)
    .collect();
  Ok(format!("{}\n", lines.join("\n")))
}

fn head(configuration: &Configuration) -> Result<[String; 20], Never> {
  Ok([
    format!("# {}", configuration.metadata.name),
    String::new(),
    configuration.metadata.about.to_string(),
    String::new(),
    String::from("Written by `console-palette` from `theme/palette.toml`. Every number"),
    String::from("here is measured after the color has been quantised to eight bits a"),
    String::from("channel, which is what a contrast checker reads off the screen and is a"),
    String::from("tenth of a point away from the arithmetic on the same two colors."),
    String::new(),
    String::from("Every pairing is measured twice. The ratio is WCAG 2, which is what the"),
    String::from("law asks for and what a checker will report. `Contrast` is APCA, which knows"),
    String::from("which of the two colors is the paper: it is negative here because"),
    String::from("everything on this desktop is pale ink on a dark ground. A color is"),
    String::from("lifted until it clears both, and on a palette this dark it is almost"),
    String::from("always `Contrast` that decides where it lands."),
    String::new(),
    String::from("## The colors"),
    String::new(),
    String::from("| | color | spent on |"),
    String::from("| --- | --- | --- |"),
  ])
}

fn colors(
  configuration: &Configuration,
  palette: &Palette,
) -> Result<Vec<String>, console_core_color::Short> {
  configuration
    .color
    .iter()
    .map(|(name, declared)| {
      let color = palette.must(name)?;

      Ok(format!("| `{name}` | `#{color}` | {} |", declared.spent))
    })
    .collect::<Result<Vec<String>, console_core_color::Short>>()
}

fn requested_section(rows: &[Row]) -> Result<impl Iterator<Item = String> + '_, Never> {
  Ok([
        String::new(),
        String::from("## What was asked of them"),
        String::new(),
        String::from("| front | on | asked | got | | asked | got | |"),
        String::from("| --- | --- | --- | --- | --- | --- | --- | --- |"),
    ]
    .into_iter()
    .chain(rows.iter().map(|row| {
        let Ok(asked) = ratio(row.asked);

        let Ok(grade) = row.grade();

        let Ok(lightness_contrast) = asked_lightness_contrast(row.asked_lightness_contrast);

        let Ok(grade_lightness_contrast) = row.grade_lightness_contrast();

        format!(
            "| `{}` | `{}` | {asked}:1 | **{:.2}:1** | {grade} | {lightness_contrast} | **{:.1}** | {grade_lightness_contrast} |",
            row.front, row.back, row.got.0, row.got_lightness_contrast.0
        )
    })))
}

fn sixteen(terminal: &Terminal) -> Result<impl Iterator<Item = String> + '_, Never> {
  Ok(
    [
      String::new(),
      String::from("## The terminal"),
      String::new(),
      String::from("| slot | normal | | | bright | | |"),
      String::from("| --- | --- | --- | --- | --- | --- | --- |"),
    ]
    .into_iter()
    .chain(SLOTS.map(|slot| {
      let Ok(normal) = terminal.slot(Shade::Normal, slot);

      let Ok(bright) = terminal.slot(Shade::Bright, slot);

      let Ok(normal_ratio) =
        console_core_color::contrast(Ansi(normal), Ground(&terminal.background));
      let Ok(normal_lightness_contrast) =
        console_core_color::lightness_contrast(Ansi(normal), Ground(&terminal.background));
      let Ok(bright_ratio) =
        console_core_color::contrast(Ansi(bright), Ground(&terminal.background));
      let Ok(bright_lightness_contrast) =
        console_core_color::lightness_contrast(Ansi(bright), Ground(&terminal.background));

      format!(
        "| {slot} | `#{normal}` | {normal_ratio:.2}:1 | {normal_lightness_contrast:.1} \
             | `#{bright}` | {bright_ratio:.2}:1 | {bright_lightness_contrast:.1} |"
      )
    })),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::measure::measure;
  use console_core_iteration::reject::*;
  use console_operating_system_palette::configuration::Configuration;
  use console_operating_system_palette::palette;
  use std::error::Error;

  const DECLARED: &str = include_str!("../../../theme/palette.toml");

  fn declared_palette() -> Result<Configuration, Box<dyn Error>> {
    let declared = toml::from_str(DECLARED)?;

    Ok(declared)
  }

  fn blossom() -> Result<palette::Palette, Box<dyn Error>> {
    let declared = declared_palette()?;
    let palette = palette::resolve(&declared.color)?;

    Ok(palette)
  }

  fn written() -> Result<String, Box<dyn Error>> {
    let configuration = declared_palette()?;
    let palette = blossom()?;
    let terminal = Terminal::of(&configuration, &palette)?;
    let rows = measure(&configuration, &palette)?;
    let report = write(&configuration, &palette, &rows, &terminal)?;

    Ok(report)
  }

  #[test]
  fn a_whole_ratio_loses_its_nought() {
    assert_eq!(ratio(Ratio(7.0)), Ok("7".to_string()));
    assert_eq!(ratio(Ratio(4.5)), Ok("4.5".to_string()));
    assert_eq!(ratio(Ratio(1.05)), Ok("1.05".to_string()));
    assert_eq!(ratio(Ratio(10.0)), Ok("10".to_string()));
  }

  #[test]
  fn a_pairing_with_no_lightness_contrast_to_ask_for_says_so_rather_than_saying_nought() {
    assert_eq!(
      asked_lightness_contrast(LightnessContrast(75.0)),
      Ok("Contrast 75".to_string())
    );
    assert_eq!(
      asked_lightness_contrast(LightnessContrast(0.0)),
      Ok("--".to_string())
    );
  }

  #[test]
  fn every_color_declared_is_listed_with_what_it_is_spent_on() -> Result<(), Box<dyn Error>> {
    let report = written()?;
    let configuration = declared_palette()?;

    for name in configuration.color.keys() {
      assert!(
        report.contains(&format!("| `{name}` |")),
        "{name} is not listed"
      );
    }

    Ok(())
  }

  #[test]
  fn every_pairing_measured_is_reported() -> Result<(), Box<dyn Error>> {
    let blossom_palette = blossom()?;
    let declared = declared_palette()?;

    let (configuration, palette) = (declared, blossom_palette);
    let rows = measure(&configuration, &palette)?;
    let report = written()?;
    assert_eq!(
      report.lines().reject(|l| !l.contains(":1 | **")).count(),
      rows.len()
    );

    Ok(())
  }

  #[test]
  fn the_report_is_three_tables_and_says_what_each_is() -> Result<(), Box<dyn Error>> {
    let report = written()?;

    for heading in [
      "## The colors",
      "## What was asked of them",
      "## The terminal",
    ] {
      assert!(report.contains(heading), "{heading} is missing");
    }

    Ok(())
  }

  #[test]
  fn nothing_in_it_is_reported_as_under() -> Result<(), Box<dyn Error>> {
    let written = written()?;

    assert!(!written.contains("| under |"));

    Ok(())
  }
}
