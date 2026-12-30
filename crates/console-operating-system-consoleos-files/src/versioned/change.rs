//! Canonical payloads for the ITEMS001 journal. A create records the chosen
//! identity, even when its bytes are shared with an older revision.
use super::{Error, FileId, check_content};
use alloc::vec::Vec;
use console_core_effect::filesystem::ItemKind;
use console_core_number_conversion::index;
use console_core_state_machine::identity::{Operation, User};

#[derive(Clone, Copy)]
pub(super) struct Save {
  pub user: User,
  pub operation: Operation,
}

#[derive(Clone, Copy)]
pub(super) enum Change<'a> {
  Create {
    id: FileId,
    parent: FileId,
    name: &'a str,
    kind: ItemKind,
    bytes: &'a [u8],
  },
  Move {
    id: FileId,
    parent: FileId,
    name: &'a str,
  },
  Remove(FileId),
  Write {
    id: FileId,
    base: [u8; 32],
    save: Option<Save>,
    bytes: &'a [u8],
  },
}

fn component(output: &mut Vec<u8>, parent: FileId, name: &str) -> Result<(), Error> {
  let length = u8::try_from(name.len()).map_err(|_| Error::TooLong)?;
  output.extend_from_slice(&parent.0);
  output.push(length);
  output.extend_from_slice(name.as_bytes());
  Ok(())
}

impl<'a> Change<'a> {
  fn header(&self) -> Result<(u8, FileId), super::Never> {
    Ok(match *self {
      Self::Create {
        id,
        kind: ItemKind::File,
        ..
      } => (1, id),
      Self::Create {
        id,
        kind: ItemKind::Directory,
        ..
      } => (2, id),
      Self::Move { id, .. } => (3, id),
      Self::Remove(id) => (4, id),
      Self::Write {
        id, save: Some(_), ..
      } => (5, id),
      Self::Write { id, save: None, .. } => (6, id),
    })
  }

  pub(super) fn encode(self) -> Result<Vec<u8>, Error> {
    match self {
      Self::Create { bytes, .. } | Self::Write { bytes, .. } => check_content(bytes)?,
      Self::Move { .. } | Self::Remove(_) => {}
    }

    let Ok((tag, id)) = self.header();
    let mut record = Vec::new();
    record.push(tag);
    record.extend_from_slice(&id.0);

    match self {
      Self::Create {
        parent,
        name,
        bytes,
        ..
      } => {
        component(&mut record, parent, name)?;
        record.extend_from_slice(bytes);
      }
      Self::Move { parent, name, .. } => component(&mut record, parent, name)?,
      Self::Remove(_) => {}
      Self::Write {
        base, save, bytes, ..
      } => {
        record.extend_from_slice(&base);

        match save {
          Some(key) => {
            record.extend_from_slice(&key.user.0.to_be_bytes());
            record.extend_from_slice(&key.operation.0.to_be_bytes());
          }
          None => {}
        }

        record.extend_from_slice(bytes);
      }
    }

    Ok(record)
  }

  pub(super) fn decode(record: &'a [u8]) -> Result<Self, Error> {
    let (tag, rest) = record.split_first().ok_or(Error::Corrupt)?;
    let (identity, body) = rest.split_first_chunk().ok_or(Error::Corrupt)?;
    let id = FileId(*identity);

    match tag {
      1..=3 => {
        let (directory, tail) = body.split_first_chunk().ok_or(Error::Corrupt)?;
        let parent = FileId(*directory);
        let (length, data) = tail.split_first().ok_or(Error::Corrupt)?;
        let Ok(count) = index(u16::from(*length));
        let (label, bytes) = data.split_at_checked(count).ok_or(Error::Corrupt)?;
        let name = core::str::from_utf8(label).map_err(|_| Error::Corrupt)?;
        let kind = match (tag, bytes) {
          (1, _) => ItemKind::File,
          (2, _) => ItemKind::Directory,
          (3, []) => return Ok(Self::Move { id, parent, name }),
          _ => return Err(Error::Corrupt),
        };
        Ok(Self::Create {
          id,
          parent,
          name,
          kind,
          bytes,
        })
      }
      4 => body
        .is_empty()
        .then_some(Self::Remove(id))
        .ok_or(Error::Corrupt),
      5 | 6 => {
        let (from, payload) = body.split_first_chunk().ok_or(Error::Corrupt)?;
        let base = *from;
        let (save, bytes) = match tag {
          5 => {
            let (caller, tail) = payload.split_first_chunk().ok_or(Error::Corrupt)?;
            let (operation, bytes) = tail.split_first_chunk().ok_or(Error::Corrupt)?;
            let key = Save {
              user: User(u128::from_be_bytes(*caller)),
              operation: Operation(u128::from_be_bytes(*operation)),
            };
            (Some(key), bytes)
          }
          6 => (None, payload),
          _ => return Err(Error::Corrupt),
        };
        Ok(Self::Write {
          id,
          base,
          save,
          bytes,
        })
      }
      _ => Err(Error::Corrupt),
    }
  }
}
