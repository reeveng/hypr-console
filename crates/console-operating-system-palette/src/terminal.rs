//! The sixteen colors a program may ask for by number.

use console_core_never::Never;
use console_core_words::Words;
use indexmap::IndexMap;

use crate::configuration::Configuration;
use crate::palette::Palette;

pub const SLOTS: [&str; 8] = [
  "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
];

#[derive(Debug, Clone)]
pub struct Terminal {
  pub background: String,
  pub foreground: String,
  pub cursor: String,
  pub selection: String,
  normal: IndexMap<String, String>,
  bright: IndexMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Shade {
  #[words(name = "normal")]
  Normal,
  #[words(name = "bright")]
  Bright,
}

impl Terminal {
  pub fn of(
    configuration: &Configuration,
    palette: &Palette,
  ) -> Result<Self, console_core_color::Short> {
    let setting = &configuration.terminal;
    let normal = normal_slots(palette, setting)?;
    let bright = bright_slots(palette, setting, &normal)?;

    require_slots(&normal, &bright)?;
    named_terminal(palette, setting, normal, bright)
  }

  pub fn slot(&self, shade: Shade, name: &str) -> Result<&str, Never> {
    let held = match shade {
      Shade::Normal => self.normal.get(name),
      Shade::Bright => self.bright.get(name),
    };

    Ok(match held {
      Some(code) => code,
      None => &self.background,
    })
  }
}

fn normal_slots(
  palette: &Palette,
  setting: &crate::configuration::Terminal,
) -> Result<IndexMap<String, String>, console_core_color::Short> {
  setting
    .normal
    .iter()
    .map(|(slot, name)| {
      let color = palette.must(name)?;

      Ok((slot.clone(), color.to_owned()))
    })
    .collect()
}

fn bright_one(
  palette: &Palette,
  setting: &crate::configuration::Terminal,
  (slot, code): (&str, &str),
) -> Result<(String, String), console_core_color::Short> {
  match slot {
    "white" => {
      let text = palette.must("text")?;

      Ok((slot.to_owned(), text.to_owned()))
    }
    _ => {
      let Ok(lifted) = console_core_color::lift(code, setting.bright_lift);

      Ok((slot.to_owned(), lifted))
    }
  }
}

fn bright_slots(
  palette: &Palette,
  setting: &crate::configuration::Terminal,
  normal: &IndexMap<String, String>,
) -> Result<IndexMap<String, String>, console_core_color::Short> {
  normal
    .iter()
    .map(|(slot, code)| bright_one(palette, setting, (slot, code)))
    .collect()
}

fn require_slots(
  normal: &IndexMap<String, String>,
  bright: &IndexMap<String, String>,
) -> Result<(), console_core_color::Short> {
  for slot in SLOTS {
    match (normal.get(slot), bright.get(slot)) {
      (Some(_), Some(_)) => {}
      (Some(_) | None, _) => {
        return Err(console_core_color::Short(format!(
          "the terminal table names no {slot}"
        )));
      }
    }
  }

  Ok(())
}

fn named_terminal(
  palette: &Palette,
  setting: &crate::configuration::Terminal,
  normal: IndexMap<String, String>,
  bright: IndexMap<String, String>,
) -> Result<Terminal, console_core_color::Short> {
  let background = palette.must(&setting.background)?;
  let foreground = palette.must(&setting.foreground)?;
  let cursor = palette.must(&setting.cursor)?;
  let selection = palette.must(&setting.selection)?;

  Ok(Terminal {
    background: background.to_owned(),
    foreground: foreground.to_owned(),
    cursor: cursor.to_owned(),
    selection: selection.to_owned(),
    normal,
    bright,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::configuration::Configuration;
  use console_core_color::{Ansi, Ground};
  use std::error::Error;

  const PALETTE: &str = include_str!("../../../theme/palette.toml");

  fn spent() -> Result<(Configuration, Palette, Terminal), Box<dyn Error>> {
    let configuration: Configuration = toml::from_str(PALETTE)?;
    let palette = crate::palette::resolve(&configuration.color)?;
    let terminal = Terminal::of(&configuration, &palette)?;
    Ok((configuration, palette, terminal))
  }

  #[test]
  fn bright_white_is_the_ink_and_not_a_lift_of_black() -> Result<(), Box<dyn Error>> {
    let spent = spent()?;

    let (_, palette, terminal) = spent;
    let text = palette.must("text")?;

    assert_eq!(terminal.slot(Shade::Bright, "white"), Ok(text));

    Ok(())
  }

  #[test]
  fn every_bright_is_lighter_than_its_normal() -> Result<(), Box<dyn Error>> {
    let spent = spent()?;

    let (_, _, terminal) = spent;

    for slot in SLOTS {
      let Ok(normal) = terminal.slot(Shade::Normal, slot);
      let Ok(bright) = terminal.slot(Shade::Bright, slot);

      let Ok(lighter) = console_core_color::luminance(bright);
      let Ok(darker) = console_core_color::luminance(normal);

      assert!(
        lighter > darker,
        "bright {slot} ({bright}) is no lighter than normal ({normal})"
      );
    }

    Ok(())
  }

  #[test]
  fn every_slot_can_be_read_on_the_background() -> Result<(), Box<dyn Error>> {
    let spent = spent()?;

    let (_, _, terminal) = spent;

    for shade in [Shade::Normal, Shade::Bright] {
      for slot in SLOTS {
        let Ok(code) = terminal.slot(shade, slot);

        let Ok(got) = console_core_color::contrast(Ansi(code), Ground(&terminal.background));

        let least = match slot {
          "black" => 4.5,
          _ => 7.0,
        };

        let Ok(name) = shade.name();

        assert!(
          got >= least,
          "{name} {slot} reaches only {got:.2}:1 on the background"
        );
      }
    }

    Ok(())
  }
}
