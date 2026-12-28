//! A small atomic directory. Names are relative UTF-8 paths in two fixed
//! folders. The whole directory fits in one version of a two-sector file.

use super::{Equality, Error, File, sha256};
use console_core_number_conversion::index;
use console_core_state_machine::Never;

const EMPTY: [u8; 108] = [0; 108];
const ARCHIVE: &str = "home/download.a";
const DIGEST: [u8; 32] = [
  12, 159, 131, 84, 218, 37, 218, 27, 61, 19, 86, 48, 167, 148, 141, 3, 14, 197, 175, 209, 56,
  30, 29, 235, 78, 170, 147, 101, 50, 52, 23, 177,
];

pub struct Directory([Slot; 4]);

pub trait Folders {
  fn directory(&mut self) -> Result<Directory, Error>;

  fn commit(&mut self, next: Directory) -> Result<(), Error>;
}

pub enum Update<'a> {
  Download(&'a [u8; 80]),
  Extract,
  Move(&'a str, &'a str),
  Copy(&'a str, &'a str),
  Delete(&'a str),
}

pub struct Entry<'a> {
  pub name: &'a str,
  pub data: &'a [u8],
}

fn valid(name: &str) -> Result<(), Error> {
  let (folder, leaf) = name.split_once('/').ok_or(Error::InvalidData)?;

  match (folder, leaf) {
    ("home" | "work", "" | "." | "..") => Err(Error::InvalidData),
    ("home" | "work", _) => valid_leaf(leaf),
    _ => Err(Error::InvalidData),
  }
}

fn valid_leaf(leaf: &str) -> Result<(), Error> {
  leaf
    .chars()
    .all(|ch| match ch {
      '/' => false,
      other => !other.is_control(),
    })
    .then_some(())
    .ok_or(Error::InvalidData)
}

type Slot = [u8; 108];

struct Transfer<'a> {
  from: &'a str,
  to: &'a str,
}

fn occupied(slot: &Slot) -> Result<Option<&Slot>, Never> {
  Ok(match Equality::from(*slot == EMPTY) {
    Equality::Equal => None,
    Equality::Unequal => Some(slot),
  })
}

fn unpack(slot: &Slot) -> Result<Entry<'_>, Error> {
  let ([length, size], fields) = slot.split_first_chunk().ok_or(Error::InvalidData)?;
  let (path, body) = fields.split_first_chunk::<26>().ok_or(Error::InvalidData)?;
  let Ok(count) = index(u16::from(*length));
  let Ok(bytes) = index(u16::from(*size));
  let encoded = path.get(..count).ok_or(Error::InvalidData)?;
  let name = core::str::from_utf8(encoded).map_err(|_encoding| Error::InvalidData)?;
  let data = body.get(..bytes).ok_or(Error::InvalidData)?;
  Ok(Entry { name, data })
}

fn field(out: &mut [u8], input: &[u8]) -> Result<u8, Error> {
  let places = out.get_mut(..input.len()).ok_or(Error::Full)?;

  for (place, value) in places.iter_mut().zip(input) {
    *place = *value;
  }

  u8::try_from(input.len()).map_err(|_overflow| Error::Full)
}

fn pack(name: &str, data: &[u8]) -> Result<Slot, Error> {
  valid(name)?;
  let mut result = EMPTY;
  let ([length, size], fields) = result.split_first_chunk_mut().ok_or(Error::Full)?;
  let (path, body) = fields.split_first_chunk_mut::<26>().ok_or(Error::Full)?;
  let path_length = field(path, name.as_bytes())?;
  let body_length = field(body, data)?;
  *length = path_length;
  *size = body_length;
  Ok(result)
}

impl Directory {
  pub fn open(file: &mut impl File) -> Result<Self, Error> {
    let saved = file.read::<432>()?;
    let mut result = Self([EMPTY; 4]);
    let bytes = match saved {
      Some(bytes) => bytes,
      None => return Ok(result),
    };

    for slot in bytes.as_chunks::<108>().0 {
      result.restore(slot)?;
    }

    Ok(result)
  }

  fn restore(&mut self, slot: &Slot) -> Result<(), Error> {
    let Ok(saved) = occupied(slot);

    match saved {
      None => Ok(()),
      Some(record) => self.restore_entry(record),
    }
  }

  fn restore_entry(&mut self, record: &Slot) -> Result<(), Error> {
    let entry = unpack(record)?;
    let canonical = pack(entry.name, entry.data)?;
    (canonical == *record)
      .then_some(())
      .ok_or(Error::InvalidData)?;
    let slot = self.vacant(entry.name)?;
    *slot = canonical;
    Ok(())
  }

  pub fn write(&self, file: &mut impl File) -> Result<(), Error> {
    file.replace(self.0.as_flattened())
  }

  pub fn entries(&self) -> Result<impl Iterator<Item = Result<Entry<'_>, Error>>, Never> {
    Ok(self.0.iter().flat_map(|slot| {
      let Ok(saved) = occupied(slot);
      saved.map(unpack)
    }))
  }

  fn find(&self, name: &str) -> Result<Option<u16>, Error> {
    for (position, slot) in (0_u16..).zip(&self.0) {
      let Ok(saved) = occupied(slot);
      let entry = saved.map(unpack).transpose()?;

      match Equality::from(entry.map(|found| found.name) == Some(name)) {
        Equality::Equal => return Ok(Some(position)),
        Equality::Unequal => {}
      }
    }

    Ok(None)
  }

  fn locate(&self, name: &str) -> Result<u16, Error> {
    let found = self.find(name)?;
    found.ok_or(Error::Unavailable)
  }

  pub fn read(&self, name: &str) -> Result<&[u8], Error> {
    let position = self.locate(name)?;
    let Ok(at) = index(position);
    let slot = self.0.get(at).ok_or(Error::InvalidData)?;
    let entry = unpack(slot)?;
    Ok(entry.data)
  }

  fn vacant(&mut self, name: &str) -> Result<&mut Slot, Error> {
    let found = self.find(name)?;
    found.is_none().then_some(()).ok_or(Error::InvalidData)?;
    self
      .0
      .iter_mut()
      .find(|slot| **slot == EMPTY)
      .ok_or(Error::Full)
  }

  fn insert(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
    let slot = self.vacant(name)?;
    let record = pack(name, data)?;
    *slot = record;
    Ok(())
  }

  fn remove(&mut self, name: &str) -> Result<(), Error> {
    let position = self.locate(name)?;
    let Ok(at) = index(position);
    let slot = self.0.get_mut(at).ok_or(Error::InvalidData)?;
    *slot = EMPTY;
    Ok(())
  }

  #[doc = "Build a complete successor before publishing any change."]
  pub fn apply(&self, change: Update<'_>) -> Result<Self, Error> {
    let mut next = Self(self.0);
    next.update(self, change)?;
    Ok(next)
  }

  fn update(&mut self, source: &Self, change: Update<'_>) -> Result<(), Error> {
    match change {
      Update::Download(bytes) => self.download(bytes),
      Update::Extract => self.extract(source),
      Update::Move(from, to) => self.move_from(source, Transfer { from, to }),
      Update::Copy(from, to) => self.copy_from(source, Transfer { from, to }),
      Update::Delete(path) => self.remove(path),
    }
  }

  fn move_from(&mut self, source: &Self, transfer: Transfer<'_>) -> Result<(), Error> {
    self.remove(transfer.from)?;
    self.copy_from(source, transfer)
  }

  fn copy_from(&mut self, source: &Self, transfer: Transfer<'_>) -> Result<(), Error> {
    let data = source.read(transfer.from)?;
    self.insert(transfer.to, data)
  }

  fn download(&mut self, bytes: &[u8; 80]) -> Result<(), Error> {
    let _member = member(bytes)?;
    self.insert(ARCHIVE, bytes)
  }

  fn extract(&mut self, source: &Self) -> Result<(), Error> {
    let archive = source.read(ARCHIVE)?;
    let content = member(archive)?;
    self.insert("home/café.txt", content)
  }
}

#[doc = "The pinned digest covers the single-member ar fixture, including name and length."]
fn member(bytes: &[u8]) -> Result<&[u8], Error> {
  let Ok(digest) = sha256::of(bytes);
  (digest == DIGEST).then_some(()).ok_or(Error::InvalidData)?;
  bytes.get(68..80).ok_or(Error::InvalidData)
}

#[cfg(test)]
mod tests {
  use super::*;

  const DEMO: &str =
    "!<arch>\ncafé.txt/      0           0     0     100644  12        `\nHello world!";

  fn archive() -> Result<&'static [u8; 80], Error> {
    DEMO
      .as_bytes()
      .try_into()
      .map_err(|_length| Error::InvalidData)
  }

  #[test]
  fn reopening_rejects_duplicate_names_and_nonzero_padding() -> Result<(), Error> {
    let mut files = Directory([EMPTY; 4]);
    let record = pack("home/a", b"first")?;
    let other = pack("home/a", b"second")?;
    files.restore(&record)?;
    assert_eq!(files.restore(&other), Err(Error::InvalidData));
    let mut padded = pack("work/b", b"data")?;
    let last = padded.last_mut().ok_or(Error::Full)?;
    *last = 1;
    assert_eq!(files.restore(&padded), Err(Error::InvalidData));
    assert_eq!(files.read("work/b"), Err(Error::Unavailable));
    assert_eq!(files.read("home/a"), Ok(b"first".as_slice()));
    Ok(())
  }

  #[test]
  fn rejects_each_damaged_archive_without_publishing_a_member() -> Result<(), Error> {
    let empty = Directory([EMPTY; 4]);
    let bytes = archive()?;

    for position in 0_u16..80 {
      let mut changed = *bytes;
      let Ok(at) = index(position);
      let byte = changed.get_mut(at).ok_or(Error::Full)?;
      *byte ^= 1;
      assert!(matches!(
        empty.apply(Update::Download(&changed)),
        Err(Error::InvalidData)
      ));
    }

    Ok(())
  }

  #[test]
  fn extraction_requires_an_explicit_update() -> Result<(), Error> {
    let empty = Directory([EMPTY; 4]);
    let bytes = archive()?;
    let downloaded = empty.apply(Update::Download(bytes))?;
    assert_eq!(downloaded.read("home/café.txt"), Err(Error::Unavailable));
    let extracted = downloaded.apply(Update::Extract)?;
    let data = extracted.read("home/café.txt")?;
    assert_eq!(data, b"Hello world!");
    Ok(())
  }

  #[test]
  fn traversal_preserves_the_source() -> Result<(), Error> {
    let mut files = Directory([EMPTY; 4]);
    let source = "home/été";
    files.insert(source, b"\0a")?;

    for name in [
      "work/..",
      "home/a/b",
      "/root",
      "home/.",
      "work/",
      "home/a\0b",
      "home/a\nb",
    ] {
      assert!(matches!(
        files.apply(Update::Move(source, name)),
        Err(Error::InvalidData)
      ));
    }

    let original = files.read(source)?;
    assert_eq!(original, b"\0a");
    Ok(())
  }

  #[test]
  fn a_full_directory_can_move_but_cannot_overwrite_another_file() -> Result<(), Error> {
    let mut files = Directory([EMPTY; 4]);
    let source = "home/été";
    files.insert(source, b"\0a")?;

    for name in ["work/a", "work/b", "work/c"] {
      let copied = files.apply(Update::Copy(source, name))?;
      files = copied;
    }

    assert!(matches!(
      files.apply(Update::Copy(source, "work/d")),
      Err(Error::Full)
    ));
    assert!(matches!(
      files.apply(Update::Move(source, "work/b")),
      Err(Error::InvalidData)
    ));
    let original = files.read(source)?;
    assert_eq!(original, b"\0a");
    let moved = files.apply(Update::Move(source, "work/d"))?;
    assert_eq!(moved.read(source), Err(Error::Unavailable));
    check_deletion(moved)
  }

  fn check_deletion(moved: Directory) -> Result<(), Error> {
    let data = moved.read("work/d")?;
    assert_eq!(data, b"\0a");
    let deleted = moved.apply(Update::Delete("work/d"))?;
    assert_eq!(deleted.read("work/d"), Err(Error::Unavailable));
    Ok(())
  }
}
