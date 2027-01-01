//! Only the draft and its cursor survive. A reference can select one
//! Markdown leaf under the current Notes folder after checking its base.

use super::{
  App, CommandLine, Edits, Never, NoSubcommand, NoteNotifications, OpenNote, TextArea, View,
  notify, window,
};
use console_core_checksums::sha256;
use console_core_state_machine::{Decoder, Encoder, ParseError, RecoveryRecord, Serializable};
use console_operating_system_atomic_writes::{LocalFiles, filesystem, read_bounded_bytes};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Draft {
  pub leaf: Option<String>,
  pub base: [u8; 32],
  pub caret: u32,
  pub text: String,
}

impl RecoveryRecord for Draft {
  const APPLICATION: &'static str = "notes";
  const VERSION: u8 = 1;
}

impl Serializable for Draft {
  fn encode(&self, out: &mut Encoder) -> Result<(), Never> {
    let Ok(()) = self.leaf.encode(out);
    let Ok(()) = self.base.encode(out);
    let Ok(()) = self.caret.encode(out);
    let Ok(()) = self.text.encode(out);
    Ok(())
  }

  fn decode(input: &mut Decoder<'_>) -> Result<Self, ParseError> {
    let leaf = Serializable::decode(input)?;
    let base = Serializable::decode(input)?;
    let caret = Serializable::decode(input)?;
    let text = Serializable::decode(input)?;
    Ok(Self {
      leaf,
      base,
      caret,
      text,
    })
  }
}

pub(super) fn report(message: &str, fault: &io::Error) -> Result<(), Never> {
  notify(
    &mut NoteNotifications::default(),
    message,
    Some(&fault.to_string()),
  )
}

impl OpenNote {
  pub(super) fn draft(&self, folder: &Path) -> Result<Draft, Never> {
    let Ok(text) = self.area.text();
    let Ok(caret) = self.area.caret();
    let leaf = self.at.as_deref().and_then(|path| {
      let name = path.file_name().and_then(|part| part.to_str());
      (path.parent() == Some(folder)).then_some(name).flatten()
    });
    let Ok(base) = sha256::of(self.known.as_bytes());
    Ok(Draft {
      leaf: leaf.map(str::to_owned),
      base,
      caret,
      text: text.to_owned(),
    })
  }
}

struct MarkdownName<'a>(&'a Path);

impl AsRef<Path> for MarkdownName<'_> {
  fn as_ref(&self) -> &Path {
    self.0
  }
}

fn markdown_name(name: &str) -> io::Result<MarkdownName<'_>> {
  let path = Path::new(name);
  let file = path.file_name().ok_or(io::ErrorKind::InvalidData)?;
  let markdown = path
    .extension()
    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));

  match (file == name, markdown, name.chars().any(char::is_control)) {
    (true, true, false) => Ok(MarkdownName(path)),
    _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
  }
}

impl Draft {
  fn validate(&self) -> io::Result<()> {
    let _leaf = self.leaf.as_deref().map(markdown_name).transpose()?;
    let Ok(area) = TextArea::holding(&self.text);
    let Ok(end) = area.caret();

    match self.caret.cmp(&end) {
      std::cmp::Ordering::Greater => Err(io::Error::from(io::ErrorKind::InvalidData)),
      std::cmp::Ordering::Equal | std::cmp::Ordering::Less => Ok(()),
    }
  }

  fn original(&self, path: &Path) -> io::Result<String> {
    let metadata = LocalFiles::run(filesystem::link_metadata(path))?;
    metadata
      .is_file()
      .then_some(())
      .ok_or(io::ErrorKind::InvalidData)?;
    let known = LocalFiles::run(read_bounded_bytes(path, 1_048_576))?;
    let Ok(actual) = sha256::of(&known);
    (actual == self.base)
      .then_some(())
      .ok_or(io::ErrorKind::InvalidData)?;

    String::from_utf8(known).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
  }

  fn destination(&self, folder: &Path) -> io::Result<(Option<PathBuf>, String)> {
    let name = match &self.leaf {
      Some(name) => markdown_name(name)?,
      None => return Ok((None, String::new())),
    };
    let path = folder.join(name);

    match self.original(&path) {
      Ok(known) => Ok((Some(path), known)),
      Err(_unavailable) => {
        let Ok(()) = notify(
          &mut NoteNotifications::default(),
          "Opened a separate recovery copy",
          Some("The original note changed or could not be opened."),
        );
        Ok((None, String::new()))
      }
    }
  }
}

impl App {
  pub(super) fn cold_start(&mut self, line: &CommandLine<NoSubcommand>) -> Result<(), Never> {
    match self.offer(window::review) {
      Ok(Some(())) => return Ok(()),
      Ok(None) => {}
      Err(fault) => {
        let Ok(()) = report("Cannot recover a note", &fault);
      }
    }

    self.restore(line)
  }

  pub(super) fn offer(
    &mut self,
    review: impl Fn(std::time::SystemTime) -> Result<window::Review, Never>,
  ) -> io::Result<Option<()>> {
    let selected = self.drafts.restore(|copy, modified| {
      copy.validate()?;
      let Ok(choice) = review(modified);
      Ok(choice)
    })?;

    match selected {
      Some(copy) => self.open_draft(copy).map(Some),
      None => Ok(None),
    }
  }

  fn open_draft(&mut self, copy: Draft) -> io::Result<()> {
    let (at, known) = copy.destination(&self.folder)?;
    let Ok(()) = self.show_note(at, known);
    let note = match &mut self.view {
      View::Page(note) => note,
      View::List(_) => return Err(io::Error::other("The recovered note could not be opened")),
    };
    let Ok(mut area) = TextArea::holding(&copy.text);
    let Ok(_moved) = area.placed(copy.caret);
    note.area = area;
    note.edits = Edits::Unsaved;
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn recovery_leaf_must_be_a_single_markdown_file_name() -> io::Result<()> {
    let accepted = markdown_name("Notes.MD")?;
    assert_eq!(accepted.as_ref(), Path::new("Notes.MD"));

    for invalid in [
      "./note.md",
      "../note.md",
      "sub/note.md",
      "/note.md",
      "note.txt",
      "a\nb.md",
    ] {
      assert!(
        matches!(markdown_name(invalid), Err(fault) if fault.kind() == io::ErrorKind::InvalidData)
      );
    }

    Ok(())
  }
}
