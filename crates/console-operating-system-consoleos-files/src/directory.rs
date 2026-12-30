//! Compact import format and bounded boot listing. The versioned filesystem
//! applies edits. Only listing and legacy import need packed directory slots.

use super::{Equality, Error, File, sha256};
use console_core_effect::channel_schema::{Choices, Schema, Variant};
use console_core_number_conversion::{fixed_index, index};
use console_core_state_machine::{Never, portable::Effect};

const EMPTY: [u8; 108] = [0; 108];
pub const EXTRACTED: &str = "home/café.txt";
pub const ARCHIVE: &str = "home/download.a";
const DIGEST: [u8; 32] = [
  12, 159, 131, 84, 218, 37, 218, 27, 61, 19, 86, 48, 167, 148, 141, 3, 14, 197, 175, 209, 56,
  30, 29, 235, 78, 170, 147, 101, 50, 52, 23, 177,
];

pub const MAX_FILES: u8 = 4;
pub const MAX_CONTENT: u64 = 80;

pub struct Directory([Slot; 4]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Folder {
  Home,
  Work,
}

pub trait Folders {
  type Failure;

  fn directory(&mut self) -> Result<Directory, Self::Failure>;

  #[doc = "Apply the change to the authorized snapshot in one turn. Success"]
  #[doc = "means the provider accepted the write. Completion confirms durability."]
  fn stage(&mut self, change: Update<'_>) -> Result<(), Self::Failure>;
}

#[must_use = "run the effect against the active seat's directory service"]
pub fn read<P: Folders>() -> impl Effect<Directory, P::Failure, P> {
  |provider: &mut P| provider.directory()
}

#[must_use = "run the effect to submit the change for publication"]
pub fn stage<P: Folders>(change: Update<'_>) -> impl Effect<(), P::Failure, P> {
  move |provider: &mut P| provider.stage(change)
}

#[derive(Clone, Copy)]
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

impl Folder {
  const PREFIXES: Choices<Self> = Choices(&[
    Variant {
      encoded: "home/",
      value: Self::Home,
    },
    Variant {
      encoded: "work/",
      value: Self::Work,
    },
  ]);

  pub fn parse(path: &str) -> Result<(Self, &str), Error> {
    let Ok(length) = fixed_index(path.len());

    match length {
      0..=26 => {}
      _ => return Err(Error::Full),
    }

    let (parent, name) = path.split_at_checked(5).ok_or(Error::InvalidData)?;
    let folder = Self::PREFIXES
      .decode_effect(parent)
      .run(&mut ())
      .map_err(|_| Error::InvalidData)?;
    check_leaf(name)?;
    Ok((folder, name))
  }
}

#[doc = "Both folder prefixes occupy five of the 26 path bytes."]
pub fn check_leaf(leaf: &str) -> Result<(), Error> {
  match leaf {
    "" | "." | ".." => return Err(Error::InvalidData),
    _ => {}
  }

  let Ok(length) = fixed_index(leaf.len());

  match length {
    0..=21 => {}
    _ => return Err(Error::Full),
  }

  for character in leaf.chars() {
    match character {
      '/' => return Err(Error::InvalidData),
      other if other.is_control() => return Err(Error::InvalidData),
      _ => {}
    }
  }

  Ok(())
}

type Slot = [u8; 108];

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
  let _path = Folder::parse(name)?;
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
  pub fn empty() -> Result<Self, Never> {
    Ok(Self([EMPTY; 4]))
  }

  #[doc = "Project one live child into the bounded boot directory. Refuse truncation."]
  pub fn add_child(&mut self, folder: Folder, name: &str, bytes: &[u8]) -> Result<(), Error> {
    let mut buffer = [0; 26];
    let prefix = Folder::PREFIXES
      .spelling(&folder)
      .map_err(|_| Error::InvalidData)?;
    let parent = field(&mut buffer, prefix.as_bytes())?;
    let Ok(start) = index(u16::from(parent));
    let leaf = buffer.get_mut(start..).ok_or(Error::Full)?;
    let written = field(leaf, name.as_bytes())?;
    let length = written.checked_add(parent).ok_or(Error::Full)?;
    let Ok(end) = index(u16::from(length));
    let encoded = buffer.get(..end).ok_or(Error::Full)?;
    let path = core::str::from_utf8(encoded).map_err(|_| Error::InvalidData)?;
    self.insert(path, bytes)
  }

  pub fn open(file: &mut impl File) -> Result<Self, Error> {
    let saved = file.read::<432>()?;
    let Ok(mut result) = Self::empty();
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
      .find_map(|slot| {
        let Ok(saved) = occupied(slot);

        match saved {
          Some(_) => None,
          None => Some(slot),
        }
      })
      .ok_or(Error::Full)
  }

  fn insert(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
    let slot = self.vacant(name)?;
    let record = pack(name, data)?;
    *slot = record;
    Ok(())
  }
}

#[doc = "The pinned digest covers the single-member ar fixture, including name and length."]
pub fn member(bytes: &[u8]) -> Result<&[u8], Error> {
  let archive: &[u8; 80] = bytes.try_into().map_err(|_| Error::InvalidData)?;
  let Ok(digest) = sha256::of(archive);
  (digest == DIGEST).then_some(()).ok_or(Error::InvalidData)?;
  archive.get(68..80).ok_or(Error::InvalidData)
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
  fn child_paths_round_trip_only_within_their_named_folder() -> Result<(), Error> {
    let Ok(mut directory) = Directory::empty();

    for (folder, path) in [(Folder::Home, "home/café"), (Folder::Work, "work/café")] {
      directory.add_child(folder, "café", path.as_bytes())?;
      assert_eq!(Folder::parse(path), Ok((folder, "café")));
      assert_eq!(directory.read(path), Ok(path.as_bytes()));
    }

    for path in ["unknown/a", "home/", "home/..", "work/a/b", "work/a\u{85}"] {
      assert_eq!(Folder::parse(path), Err(Error::InvalidData));
    }

    assert_eq!(
      Folder::parse("home/12345678901234567890é"),
      Err(Error::Full)
    );
    Ok(())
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
    let bytes = archive()?;

    for position in 0_u16..80 {
      let mut changed = *bytes;
      let Ok(at) = index(position);
      let byte = changed.get_mut(at).ok_or(Error::Full)?;
      *byte ^= 1;
      assert!(matches!(member(&changed), Err(Error::InvalidData)));
    }

    Ok(())
  }
}
