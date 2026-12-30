//! Exercise independent terminal and directory grants through the portable facade.

use console_core_effect::{
  path::{self, Directory},
  platform_error::{PlatformError, SystemError},
  portable::{Effect, Never},
  terminal::{self, Answer, Input, Line, Output},
};

struct Keyboard<'a>(&'a [Line<'a>]);

impl Input for Keyboard<'_> {
  type Error = SystemError;

  fn read_line<'buffer>(
    &mut self,
    buffer: &'buffer mut [u8],
  ) -> Result<Line<'buffer>, SystemError> {
    let (line, rest) = self.0.split_first().ok_or(SystemError::PermissionDenied)?;
    self.0 = rest;

    match line {
      Line::End => Ok(Line::End),
      Line::Quit => Ok(Line::Quit),
      Line::Text(text) => {
        let bytes = buffer
          .get_mut(..text.len())
          .ok_or(SystemError::InvalidData)?;

        for (destination, source) in bytes.iter_mut().zip(text.bytes()) {
          *destination = source;
        }

        core::str::from_utf8(bytes)
          .map(Line::Text)
          .map_err(|_encoding| SystemError::InvalidData)
      }
    }
  }
}

#[test]
fn empty_text_quit_and_end_supply_distinct_prompt_answers() {
  let mut input = Keyboard(&[Line::Text(""), Line::Quit, Line::End]);
  let mut buffer = [0; 8];

  let answer = terminal::read_line(&mut buffer)
    .map(Answer::<&str, Never>::from)
    .run(&mut input);
  assert_eq!(answer, Ok(Answer::Chosen("")));
  let quit = terminal::read_line(&mut buffer)
    .map(Answer::<&str, Never>::from)
    .run(&mut input);
  assert_eq!(quit, Ok(Answer::Cancelled));
  let end = terminal::read_line(&mut buffer)
    .map(Answer::<&str, Never>::from)
    .run(&mut input);
  assert_eq!(end, Ok(Answer::Ended));
  assert!(matches!(
    terminal::read_line(&mut buffer).run(&mut input),
    Err(PlatformError::SystemError {
      module: "Terminal",
      method: "read_line",
      kind: SystemError::PermissionDenied,
      ..
    })
  ));
}

#[derive(Default)]
struct Screen(String);

impl Output for Screen {
  type Error = SystemError;

  fn display(&mut self, text: &str) -> Result<(), SystemError> {
    match self.0.as_str() {
      "" => {
        self.0.push_str(text);
        Ok(())
      }
      _ => Err(SystemError::PermissionDenied),
    }
  }
}

#[test]
fn invalid_buffers_leave_the_next_line_available_and_display_preserves_text() {
  let mut input = Keyboard(&[Line::Text("é"), Line::Text("long")]);
  assert!(matches!(
    terminal::read_line(&mut []).run(&mut input),
    Err(PlatformError::BadArgument {
      module: "Terminal",
      method: "read_line",
      ..
    })
  ));
  let output = Screen::default();
  let mut buffer = [0; 2];
  drop(terminal::display::<Screen>("not sent"));
  assert!(output.0.is_empty());
  let echo = terminal::read_line(&mut buffer)
    .requiring(|services: &mut (Keyboard<'_>, Screen)| &mut services.0)
    .and_then(|line| {
      move |services: &mut (Keyboard<'_>, Screen)| match line {
        Line::Text(text) => terminal::display(text).run(&mut services.1),
        Line::Quit | Line::End => Ok(()),
      }
    });
  let mut services = (input, output);
  assert_eq!(echo.run(&mut services), Ok(()));
  let (mut keyboard, mut screen) = services;
  assert_eq!(screen.0, "é");
  assert!(matches!(
    terminal::display("again").run(&mut screen),
    Err(PlatformError::SystemError {
      module: "Terminal",
      method: "display",
      kind: SystemError::PermissionDenied,
      ..
    })
  ));
  assert!(matches!(
    terminal::read_line(&mut buffer).run(&mut keyboard),
    Err(PlatformError::SystemError {
      kind: SystemError::InvalidData,
      ..
    })
  ));
}

#[derive(Debug, PartialEq, Eq)]
enum Folder {
  Root,
  Package,
  Assets,
  Inspected,
}

impl Directory for Folder {
  type Child = Self;
  type Error = SystemError;

  fn child(&mut self, name: &str) -> Result<Self, SystemError> {
    let location = core::mem::replace(self, Self::Inspected);

    match (location, name) {
      (Self::Root, "package") => Ok(Self::Package),
      (Self::Package, "assets") => Ok(Self::Assets),
      (Self::Package, "private") => Err(SystemError::PermissionDenied),
      _ => Err(SystemError::NotFound),
    }
  }
}

#[test]
fn malformed_suffixes_cannot_trigger_a_prefix_lookup() {
  let mut root = Folder::Root;

  for suffix in ["", ".", "..", "nested/name", "a\\b", "x:y", "a\0b"] {
    assert!(matches!(
      path::resolve(&["package", suffix]).run(&mut root),
      Err(PlatformError::BadArgument {
        module: "Path",
        method: "resolve",
        ..
      })
    ));
  }

  assert!(matches!(
    path::resolve(&[]).run(&mut root),
    Err(PlatformError::BadArgument { .. })
  ));
  assert_eq!(root, Folder::Root);
}

#[test]
fn each_lookup_uses_the_preceding_directory_and_stops_at_denial() {
  let route = ["package", "assets"];
  drop(path::resolve::<Folder>(&route));
  assert_eq!(
    path::resolve(&route).run(&mut Folder::Root),
    Ok(Folder::Assets)
  );
  assert!(matches!(
    path::resolve(&["package", "private", "assets"]).run(&mut Folder::Root),
    Err(PlatformError::SystemError {
      module: "Path",
      method: "resolve",
      kind: SystemError::PermissionDenied,
      ..
    })
  ));
}
