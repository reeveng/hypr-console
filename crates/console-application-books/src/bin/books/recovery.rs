//! A book owns the meaning of its annotations. The window owns checkpoints.
//! Match a live book by path. Never use a saved path to open a book.

use super::{Edits, Never, Note, Path, Reader, notes, window};
use std::io;
use std::os::unix::ffi::OsStrExt;

console_core_state_machine::recovery_record! {
  pub(super) struct Draft("books", 1) {
    book: Vec<u8>,
    base: Option<[u8; 32]>,
    markdown: String,
  }
}

#[doc = "For diverged annotations, reserve a create-only destination and defer writing until the next edit."]
pub(super) fn offer(
  recovery: &mut window::Recovery<Draft>,
  home: &Path,
  reader: &mut Reader,
  choose: impl Fn(std::time::SystemTime) -> Result<window::Review, Never>,
) -> io::Result<Option<Vec<Note>>> {
  let recovered =
    recovery.restore(|draft, modified| draft.review(reader, || choose(modified)))?;

  let draft = match recovered {
    Some(selected) => selected,
    None => return Ok(None),
  };

  draft.apply(recovery, home, reader).map(Some)
}

#[derive(Clone, Copy)]
pub(super) enum Destination {
  Original,
  NewCopy,
}

impl Draft {
  fn apply(
    self,
    recovery: &window::Recovery<Draft>,
    home: &Path,
    reader: &mut Reader,
  ) -> io::Result<Vec<Note>> {
    let Ok(destination) = self.destination(reader);

    match destination {
      Destination::Original => {}
      Destination::NewCopy => {
        let Ok(path) = notes::path(home, &reader.book.title);
        let Ok(identity) = recovery.id();
        let id = identity.ok_or(io::ErrorKind::InvalidData)?;
        reader.notes_at = Some(path.with_file_name(format!("Recovered annotations {id}.md")));
        reader.destination = Destination::NewCopy;
        reader.base = None;
      }
    }

    let Ok(notes) = notes::parse(&self.markdown);
    reader.edits = Edits::Unsaved;
    Ok(notes)
  }

  fn review(
    &self,
    reader: &Reader,
    choose: impl FnOnce() -> Result<window::Review, Never>,
  ) -> io::Result<window::Review> {
    use std::cmp::Ordering;

    match self
      .book
      .as_slice()
      .cmp(reader.book.path.as_os_str().as_bytes())
    {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => return Ok(window::Review::Later),
    }

    let Ok(notes) = notes::parse(&self.markdown);
    let Ok(canonical) = notes::serialize(&reader.book.title, &notes);

    match canonical.cmp(&self.markdown) {
      Ordering::Equal => {
        let Ok(choice) = choose();
        Ok(choice)
      }
      Ordering::Less | Ordering::Greater => Err(io::Error::from(io::ErrorKind::InvalidData)),
    }
  }

  fn destination(&self, reader: &Reader) -> Result<Destination, Never> {
    use std::cmp::Ordering;

    Ok(
      match (reader.notes_at.as_ref(), self.base.cmp(&reader.base)) {
        (Some(_), Ordering::Equal) => Destination::Original,
        (None, _) | (Some(_), Ordering::Less | Ordering::Greater) => Destination::NewCopy,
      },
    )
  }
}
