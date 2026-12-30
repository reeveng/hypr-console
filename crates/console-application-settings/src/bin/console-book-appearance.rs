//! How a book is set: the page, the ink, the face and the size.
//!
//!     console-book-appearance get
//!     console-book-appearance typeface serif|sans-serif|monospaced|fantasque
//!     console-book-appearance size POINTS
//!     console-book-appearance color background|text desktop
//!     console-book-appearance color background|text LIGHTNESS CHROMA HUE
//!
//! A colour is the three numbers the Books tab stores. `desktop` is the page
//! as the rest of the desktop wears it.

use std::process::ExitCode;

use console_application_settings_books::Books;
use console_application_settings_controls::Linux;
use console_core_arguments::{Operand, Operands, Reason, Subcommand, ValidationError};
use console_core_never::Never;
use console_core_schema::Codec;
use console_core_words::Words;
use console_panel_user_interface::reading::appearance::{
  self, ColorRole, InvalidPaint, Paint, PaintSchema, TextSize, Typeface,
};

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-book-appearance",
  about: "how a book is set",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Asked {
  #[words(word = "get", about = "the page, the ink, the face and the size")]
  Get,
  #[words(word = "typeface", about = "set the letters in FACE")]
  Typeface,
  #[words(word = "size", about = "set the letters at POINTS")]
  Size,
  #[words(
    word = "color",
    about = "set ROLE to desktop or to LIGHTNESS CHROMA HUE"
  )]
  Color,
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
  Typeface(Typeface),
  Size(TextSize),
  Color(ColorRole, Paint),
}

fn main() -> ExitCode {
  let Ok(code) =
    console_application_settings::command::run_lines(std::env::args(), &COMMAND, request, carry);

  code
}

fn request(words: &[String]) -> Result<Request, ValidationError> {
  console_core_arguments::parse_request(&COMMAND, words, REQUESTS)
}

const REQUESTS: &[console_core_arguments::RequestParser<Asked, Request>] = &[
  (Asked::Get, |line| line.exactly([]).map(|[]| Request::Get)),
  (Asked::Typeface, |line| {
    let [value] = line.exactly(["FACE"])?;

    line.validate(face(value)).map(Request::Typeface)
  }),
  (Asked::Size, |line| {
    let [value] = line.exactly(["POINTS"])?;

    line.validate(points(value)).map(Request::Size)
  }),
  (Asked::Color, |line| {
    let Ok(operands) = line.operands();
    line.validate(color(operands))
  }),
];

#[test]
fn each_command_has_one_parser() {
  assert_eq!(REQUESTS.len(), Asked::VARIANTS.len());

  for asked in Asked::VARIANTS.iter() {
    assert!(
      REQUESTS
        .iter()
        .any(|(candidate, _parse)| candidate == asked)
    );
  }
}

fn carry(request: Request) -> Result<Vec<String>, Never> {
  match request {
    Request::Get => show(),
    Request::Typeface(face) => {
      let Ok(()) = Linux::typeface(face);

      show()
    }
    Request::Size(size) => {
      let Ok(()) = size.choose();

      show()
    }
    Request::Color(role, paint) => {
      let Ok(()) = Linux::paint(role, paint);

      show()
    }
  }
}

fn show() -> Result<Vec<String>, Never> {
  let Ok(appearance) = Linux::appearance();
  let Ok(face) = appearance.typeface.word();
  let Ok(background) = appearance::serialize(appearance.background);
  let Ok(text) = appearance::serialize(appearance.text);

  Ok(vec![
    format!("typeface\t{face}"),
    format!("size\t{}", appearance.text_size.0),
    format!("background\t{background}"),
    format!("text\t{text}"),
  ])
}

struct ColorWords<'a> {
  role: &'a str,
  color: &'a str,
}

struct ChosenWords<'a> {
  role: &'a str,
  lightness: &'a str,
  chroma: &'a str,
  hue: &'a str,
}

fn color(operands: &[String]) -> Result<Request, Reason> {
  match operands.split_first() {
    Some((role, values)) => color_values(role, values),
    None => Err(Reason::MissingOperands(vec!["ROLE"])),
  }
}

fn color_values(role: &str, values: &[String]) -> Result<Request, Reason> {
  match values {
    [] => Err(Reason::MissingOperands(vec!["COLOR"])),
    [color] => desktop_color(ColorWords { role, color }),
    [_, _] => Err(Reason::MissingOperands(vec!["HUE"])),
    [lightness, chroma, hue] => chosen_color(ChosenWords {
      role,
      lightness,
      chroma,
      hue,
    }),
    [_, _, _, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

fn desktop_color(words: ColorWords<'_>) -> Result<Request, Reason> {
  let role = role_word(words.role)?;

  match words.color {
    appearance::DESKTOP => Ok(Request::Color(role, Paint::Desktop)),
    _other => Operand("COLOR").invalid(words.color),
  }
}

fn chosen_color(words: ChosenWords<'_>) -> Result<Request, Reason> {
  let role = role_word(words.role)?;
  let paint = words.paint()?;
  Ok(Request::Color(role, paint))
}

impl ChosenWords<'_> {
  fn paint(&self) -> Result<Paint, Reason> {
    let components = [self.lightness, self.chroma, self.hue];

    match PaintSchema::components(components) {
      Ok(paint) => Ok(paint),
      Err(InvalidPaint::Lightness) => Operand("LIGHTNESS").invalid(self.lightness),
      Err(InvalidPaint::Chroma) => Operand("CHROMA").invalid(self.chroma),
      Err(InvalidPaint::Hue) => Operand("HUE").invalid(self.hue),
      Err(InvalidPaint::Components) => Operand("COLOR").invalid(&components.join(" ")),
    }
  }
}

fn face(said: &str) -> Result<Typeface, Reason> {
  match Typeface::SCHEMA.decode(said) {
    Ok(face) => Ok(face),
    Err(_unknown) => Operand("FACE").invalid(said),
  }
}

fn role_word(said: &str) -> Result<ColorRole, Reason> {
  match ColorRole::SCHEMA.decode(said) {
    Ok(role) => Ok(role),
    Err(_unknown) => Operand("ROLE").invalid(said),
  }
}

fn points(said: &str) -> Result<TextSize, Reason> {
  match appearance::SIZE.schema.decode(said) {
    Ok(size) => Ok(size),
    Err(_invalid) => Operand("POINTS").invalid(said),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn command_enforces_the_reader_size_and_color_rules() {
    assert!(matches!(points("999"), Ok(TextSize::LARGEST)));
    assert!(matches!(points("1"), Ok(TextSize::SMALLEST)));

    for invalid in ["NaN", "inf", "-inf"] {
      let request = chosen_color(ChosenWords {
        role: "text",
        lightness: "0.5",
        chroma: invalid,
        hue: "0",
      });
      assert!(matches!(
        request,
        Err(Reason::InvalidValue { of: "CHROMA", .. })
      ));
    }
  }

  #[test]
  fn a_face_and_a_desktop_colour_parse() -> Result<(), ValidationError> {
    let face = request(&["typeface".to_string(), "serif".to_string()])?;

    assert!(matches!(face, Request::Typeface(Typeface::Serif)));

    let color = request(&[
      "color".to_string(),
      "background".to_string(),
      "desktop".to_string(),
    ])?;

    assert!(matches!(
      color,
      Request::Color(ColorRole::Background, Paint::Desktop)
    ));

    Ok(())
  }
}
