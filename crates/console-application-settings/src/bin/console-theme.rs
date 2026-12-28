//! The base theme and the colors that override it.
//!
//!     console-theme get
//!     console-theme set blossom|ocean|forest|slate|#hex
//!     console-theme color ROLE [#hex]
//!     console-theme reset
//!
//! Saving is what the Theme tab does: write the choice, wear it, and put the
//! window borders on the colors that came out.

use std::process::ExitCode;

use console_application_settings_theme::Themes;
use console_core_arguments::{Operand, Operands, Reason, Subcommand, ValidationError, read_with};
use console_core_color::Rgba;
use console_core_color::palette::{ColorRole, Theme, ThemeSettings};
use console_core_never::Never;
use console_core_words::Words;

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-theme",
  about: "the base theme and the colors that override it",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Asked {
  #[words(word = "get", about = "the base theme and any overridden colors")]
  Get,
  #[words(word = "set", about = "wear THEME")]
  Set,
  #[words(word = "color", about = "override ROLE, or clear it with no color")]
  Color,
  #[words(word = "reset", about = "clear every overridden color")]
  Reset,
}

impl Subcommand for Asked {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Asked::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Asked::about(self)
  }
}

enum Request {
  Get,
  Set(Theme),
  Color {
    role: ColorRole,
    color: Option<Rgba>,
  },
  Reset,
}

fn main() -> ExitCode {
  let Ok(code) =
    console_application_settings::command::run_lines(std::env::args(), &COMMAND, request, carry);

  code
}

struct ColorWords<'a> {
  role: &'a str,
  color: &'a str,
}

enum ThemeEdit {
  Unchanged,
  Changed,
}

impl From<bool> for ThemeEdit {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Unchanged,
      false => Self::Changed,
    }
  }
}

enum ThemeFault {
  Unsaved(std::io::Error),
}

impl std::fmt::Display for ThemeFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Unsaved(fault) => write!(to, "{fault}"),
    }
  }
}

impl From<std::io::Error> for ThemeFault {
  fn from(fault: std::io::Error) -> Self {
    Self::Unsaved(fault)
  }
}

fn request(words: &[String]) -> Result<Request, ValidationError> {
  let line = read_with::<Asked, String>(&COMMAND, words)?;
  let asked = line.require_subcommand()?;
  let Ok(operands) = line.operands();

  request_with_operands(&line, asked, operands)
}

fn request_with_operands(
  line: &console_core_arguments::CommandLine<Asked>,
  asked: Asked,
  operands: &[String],
) -> Result<Request, ValidationError> {
  match asked {
    Asked::Get => line.exactly([]).map(|[]| Request::Get),
    Asked::Set => {
      let [value] = line.exactly(["THEME"])?;

      line.validate(theme(value)).map(Request::Set)
    }
    Asked::Color => line.validate(color_request(operands)),
    Asked::Reset => line.exactly([]).map(|[]| Request::Reset),
  }
}

fn color_request(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [role] => cleared_color(role),
    [role, color] => painted_color(ColorWords { role, color }),
    [] => Err(Reason::MissingOperands(vec!["ROLE"])),
    [_, _, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn cleared_color(role: &str) -> Result<Request, Reason> {
  let role_2 = role_word(role)?;

  Ok(Request::Color {
    role: role_2,
    color: None,
  })
}

fn painted_color(words: ColorWords<'_>) -> Result<Request, Reason> {
  let role = role_word(words.role)?;
  let color = parsed_color(words.color)?;

  Ok(Request::Color {
    role,
    color: Some(color),
  })
}

fn carry(request: Request) -> Result<Vec<String>, ThemeFault> {
  match request {
    Request::Get => carried(show()),
    Request::Set(theme) => change(|settings| {
      settings.base = theme;

      Ok(())
    }),
    Request::Color { role, color } => change(|settings| settings.set_color(role, color)),
    Request::Reset => change(|settings| settings.reset_colors()),
  }
}

fn carried(lines: Result<Vec<String>, Never>) -> Result<Vec<String>, ThemeFault> {
  let Ok(lines_2) = lines;

  Ok(lines_2)
}

fn show() -> Result<Vec<String>, Never> {
  let Ok(settings) = console_application_settings_controls::Linux::theme();

  describe(&settings)
}

fn change(
  edit: impl FnOnce(&mut ThemeSettings) -> Result<(), Never>,
) -> Result<Vec<String>, ThemeFault> {
  let Ok(previous) = console_application_settings_controls::Linux::theme();
  let mut settings = previous.clone();
  let Ok(()) = edit(&mut settings);

  match ThemeEdit::from(settings == previous) {
    ThemeEdit::Unchanged => carried(describe(&settings)),
    ThemeEdit::Changed => saved(&settings),
  }
}

fn saved(settings: &ThemeSettings) -> Result<Vec<String>, ThemeFault> {
  console_application_settings_controls::Linux::save(settings)?;
  let Ok(()) = wear_theme();
  let Ok(()) = console_application_settings_controls::Linux::apply_borders("Theme saved");

  carried(describe(settings))
}

fn wear_theme() -> Result<(), Never> {
  Ok(match console_operating_system_palette::wear::here() {
    Ok(()) => {}
    Err(fault) => eprintln!("console-theme: wearing the theme: {fault}"),
  })
}

fn describe(settings: &ThemeSettings) -> Result<Vec<String>, Never> {
  let Ok(written) = settings.serialize();

  Ok(written.lines().map(str::to_string).collect())
}

fn theme(said: &str) -> Result<Theme, Reason> {
  let Ok(found) = Theme::named(said);

  found.map_or_else(|| Operand("THEME").invalid(said), Ok)
}

fn role_word(said: &str) -> Result<ColorRole, Reason> {
  let Ok(found) = ColorRole::named(said);

  found.map_or_else(|| Operand("ROLE").invalid(said), Ok)
}

fn parsed_color(said: &str) -> Result<Rgba, Reason> {
  match Rgba::of(said.trim()) {
    Ok(color) => Ok(color),
    Err(_invalid) => Operand("COLOR").invalid(said),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_base_and_a_cleared_color_parse() -> Result<(), ValidationError> {
    let got = request(&["get".to_string()])?;

    assert!(matches!(got, Request::Get));

    let set = request(&["set".to_string(), "ocean".to_string()])?;

    assert!(matches!(set, Request::Set(Theme::Ocean)));

    let parsed = request(&["color".to_string(), "text".to_string()])?;
    let cleared = match parsed {
      Request::Color { role, color: None } => {
        let Ok(key) = role.key();

        key == "text"
      }
      Request::Get | Request::Set(_) | Request::Color { color: Some(_), .. } | Request::Reset => {
        false
      }
    };

    assert!(cleared);

    Ok(())
  }
}
