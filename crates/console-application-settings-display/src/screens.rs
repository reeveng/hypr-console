//! Where a screen's own answers are kept.
//!
//! The size and the turn were one word each for the whole machine, which is
//! right for exactly as long as there is one screen. Two is enough to break
//! it in both directions: a monitor on a desk wearing the quarter turn a
//! handheld is held at comes up on its side, and a handheld wearing the
//! density someone chose for a 27 inch panel comes up at a size no one can
//! read. Neither of those is a setting gone wrong -- both are one answer being
//! asked of two different questions.
//!
//! So an answer is kept under the connector it is about:
//! `~/.config/console/screens/eDP-1/turn`, beside `scale-wider` and `scale-taller`. A
//! screen with nothing under its name wears what the compositor gave it, which
//! is what `console apply` wrote out of the panel's own mode -- so a monitor
//! plugged in for the first time is upright at its own density rather than
//! wearing whatever the last screen was set to.
//!
//! Keep the compositor's full connector name, including a secondary GPU prefix
//! such as `card2:DP-1`. Validate it before joining it to the settings path.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use console_core_never::Never;
use console_core_schema::{
  Choices, Codec, Schema, Selection, Structural, Unknown, Variant, select_first,
};
use console_device_screen::Shape;
use console_operating_system_atomic_writes::{Effect, Reader, Stored, read};

use crate::size::Size;
use crate::turning::Turn;

pub const UNDER: &str = "screens";

#[derive(Clone, Copy)]
pub struct Setting<T: 'static> {
  pub name: &'static str,
  choices: Choices<T>,
}

pub const TURN: Setting<Turn> = Setting {
  name: "turn",
  choices: Turn::SCHEMA,
};

pub const SCALE_WIDER: Setting<Size> = Setting {
  name: "scale-wider",
  choices: Size::SCHEMA,
};

pub const SCALE_TALLER: Setting<Size> = Setting {
  name: "scale-taller",
  choices: Size::SCHEMA,
};

pub fn scale(shape: Shape) -> Result<Setting<Size>, Never> {
  Ok(match shape {
    Shape::Wider => SCALE_WIDER,
    Shape::Taller => SCALE_TALLER,
  })
}

impl<T: Copy + PartialEq> Schema for Setting<T> {
  type Value = T;
  type Description = &'static [Variant<T>];
  type Encoded = str;
  type Requirements = ();
  type Error = Unknown;

  fn describe(&self) -> Result<Self::Description, Never> {
    self.choices.describe()
  }

  fn check(&self, value: &T) -> Result<(), Unknown> {
    self.choices.check(value)
  }

  fn read(&self, text: &str, _: &mut ()) -> Result<T, Unknown> {
    self.choices.decode_trimmed(text)
  }

  fn write(&self, value: &T, _: &mut ()) -> Result<String, Unknown> {
    let word = self.choices.spelling(value)?;
    Ok(format!("{word}\n"))
  }
}

impl<T: Copy + PartialEq> Structural for Setting<T> {
  fn shape(&self) -> Result<console_core_schema::Shape, Never> {
    self.choices.shape()
  }
}

impl<T: Copy + PartialEq> Setting<T> {
  pub fn at(self, home: &Path, panel: Output<'_>) -> Result<PathBuf, Unnamed> {
    panel.path_for(home, self.name)
  }

  fn decoded_at(self, path: &Path, text: &str) -> Result<Option<T>, Never> {
    Ok(match self.decode(text) {
      Ok(value) => Some(value),
      Err(fault) => {
        console_core_logging::warn!("{}: invalid display preference: {fault:?}", path.display());
        None
      }
    })
  }

  #[must_use = "read the choice for this connector with the supplied file reader"]
  pub fn load<Files: Reader>(
    self,
    home: &Path,
    panel: Output<'_>,
  ) -> impl Effect<Option<T>, Unnamed, Files> {
    move |files: &mut Files| {
      let path = self.at(home, panel)?;
      let Ok(stored) = read(&path).run(files);

      match stored {
        Stored::Absent => Ok(None),
        Stored::Text(text) => {
          let Ok(value) = self.decoded_at(&path, &text);
          Ok(value)
        }
        Stored::Failed(fault) => {
          console_core_logging::warn!("{}: {fault}", path.display());
          Ok(None)
        }
      }
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Output<'a>(pub &'a str);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unnamed {
  NotAConnector(String),
  NotAFileName(String),
}

impl std::fmt::Display for Unnamed {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unnamed::NotAConnector(said) => {
        write!(to, "{said:?} is not what a kernel calls a connector")
      }
      Unnamed::NotAFileName(said) => {
        write!(to, "{said:?} is not a settings file name")
      }
    }
  }
}

impl std::error::Error for Unnamed {}

struct FileName<'a>(&'a OsStr);

impl AsRef<Path> for FileName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

impl Output<'_> {
  #[must_use = "look up zoom in the target orientation before trying the other orientation"]
  pub fn saved_size<Files: Reader>(
    self,
    home: &Path,
    shape: Shape,
  ) -> impl Effect<Option<Size>, Unnamed, Files> {
    move |files: &mut Files| {
      let Ok(other) = shape.other();
      let shapes = [shape, other];
      select_first(&shapes, |&orientation| {
        move |reader: &mut Files| {
          let Ok(setting) = scale(orientation);
          let stored = setting.load(home, self).run(reader)?;
          Ok(match stored {
            Some(size) => Selection::Take(size),
            None => Selection::Skip,
          })
        }
      })
      .run(files)
    }
  }

  pub fn under(self, home: &Path) -> Result<PathBuf, Unnamed> {
    let named = self.0.trim();
    console_compositor::setup::check_connector(named)
      .map_err(|_| Unnamed::NotAConnector(self.0.to_string()))?;

    let Ok(ours) = console_device_locations::Base::Configuration.application_under(home);

    let connector = FileName(OsStr::new(named));

    Ok(ours.join(UNDER).join(connector))
  }

  pub fn path_for(self, home: &Path, called: &str) -> Result<PathBuf, Unnamed> {
    let under = self.under(home)?;
    let path = Path::new(called);
    let mut components = path.components();
    let file = match (components.next(), components.next()) {
      (Some(Component::Normal(name)), None) => FileName(name),
      _ => return Err(Unnamed::NotAFileName(called.to_string())),
    };

    Ok(under.join(file))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::laws;

  fn at(output: Output<'_>, called: &str) -> Result<PathBuf, Unnamed> {
    output.path_for(Path::new("/home/ada"), called)
  }

  #[test]
  fn saved_words_match_the_cli_and_preserve_the_line_format() {
    for turn in Turn::VARIANTS {
      let Ok(word) = turn.written();
      assert_eq!(laws::round_trip(&TURN, turn), Ok(()));
      assert_eq!(TURN.encode(turn), Ok(format!("{word}\n")));
      assert_eq!(TURN.decode(&format!(" {word}\r\n")), Ok(*turn));
    }

    for setting in [SCALE_WIDER, SCALE_TALLER] {
      for size in Size::VARIANTS {
        let Ok(word) = size.written();
        assert_eq!(laws::round_trip(&setting, size), Ok(()));
        assert_eq!(setting.encode(size), Ok(format!("{word}\n")));
        assert_eq!(setting.decode(&format!(" {word}\r\n")), Ok(*size));
      }

      for invalid in ["", "2.0", "upright", "tiny\nhuge"] {
        assert_eq!(setting.decode(invalid), Err(Unknown::Encoding));
      }
    }

    for invalid in ["", "180", "normal", "left\nright"] {
      assert_eq!(TURN.decode(invalid), Err(Unknown::Encoding));
    }
  }

  #[test]
  fn a_screens_answers_are_kept_in_a_directory_named_after_it() {
    assert_eq!(
      at(Output("eDP-1"), "turn"),
      Ok(PathBuf::from(
        "/home/ada/.config/console/screens/eDP-1/turn"
      ))
    );
    assert_eq!(
      SCALE_TALLER.at(Path::new("/home/ada"), Output("DP-3")),
      Ok(PathBuf::from(
        "/home/ada/.config/console/screens/DP-3/scale-taller"
      ))
    );
  }

  #[test]
  fn a_secondary_card_has_its_own_scale_and_rotation() {
    let home = Path::new("/home/ada");
    let secondary = Output("card2:DP-1");
    let directory = home.join(".config/console/screens/card2:DP-1");
    assert_eq!(TURN.at(home, secondary), Ok(directory.join("turn")));
    assert_eq!(
      SCALE_WIDER.at(home, secondary),
      Ok(directory.join("scale-wider"))
    );
    assert_ne!(TURN.at(home, secondary), TURN.at(home, Output("DP-1")));
    assert_eq!(
      at(Output("card2:../DP-1"), "turn"),
      Err(Unnamed::NotAConnector("card2:../DP-1".to_owned()))
    );
  }

  #[test]
  fn two_screens_do_not_share_an_answer() {
    assert_ne!(at(Output("eDP-1"), "turn"), at(Output("HDMI-A-1"), "turn"));
  }

  #[test]
  fn an_answer_stays_under_its_connector() {
    assert_eq!(
      at(Output("eDP-1"), "../turn"),
      Err(Unnamed::NotAFileName("../turn".to_string()))
    );
    assert_eq!(
      at(Output("eDP-1"), "/scale"),
      Err(Unnamed::NotAFileName("/scale".to_string()))
    );
  }

  #[test]
  fn a_name_that_could_leave_the_directory_is_not_a_connector() {
    assert_eq!(
      at(Output("../../.."), "turn"),
      Err(Unnamed::NotAConnector("../../..".to_string()))
    );
    assert_eq!(
      at(Output("eDP-1/../../x"), "turn"),
      Err(Unnamed::NotAConnector("eDP-1/../../x".to_string()))
    );
    assert_eq!(
      at(Output(""), "turn"),
      Err(Unnamed::NotAConnector(String::new()))
    );
  }
}
