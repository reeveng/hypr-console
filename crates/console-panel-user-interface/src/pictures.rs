//! Every picture a list wants, in one file, already the size it is drawn at.
//!
//! A row keeps a square at its front and most rows have something to put in it:
//! an application's icon, a photograph's thumbnail. Opening one is a file
//! opened, a format worked out and an image decoded, and the menu does sixty of
//! them between the card existing and the card being on the screen -- on the
//! loop that draws, because that is where the rows are built. Nearly all of
//! them are SVG, which is a parser and a rasteriser per row.
//!
//! It was the slowest part of opening a panel by a long way, and none of the
//! work was new: the same sixty icons, at the same size, every time anyone
//! opened the menu.
//!
//! So they are decoded once, into one file, at the size a row draws them. An
//! opening reads that file once and hands out slices of it. No format is worked
//! out, nothing is scaled, and sixty opens become one.
//!
//! ## The size is half of what a picture is called
//!
//! A row draws an icon at the size a row is, and the home screen draws the
//! same icon at a third of the width of the screen. One store holding one size
//! answers the second of those with the first one's picture scaled up, which is
//! the blurred square this was written to avoid -- and a second store beside it
//! is two files, two makers and two stale answers. So what a picture is called
//! here is the file it was made from and the side it was made at, and a size
//! nobody has asked for yet is simply a picture that is not in the store. The
//! whole of that is [`keyed`], and it is why the store carries a version: the
//! first one's names were paths, and a path is now half a name.
//!
//! ## Why raw pixels and not sixty small PNGs
//!
//! Sixty PNGs is sixty opens and sixty decodes, which is the same shape as the
//! fault, cheaper. What is wanted here is one read: the pictures are small at
//! this size -- a square of thirty-two is four kilobytes -- and the whole store
//! is smaller than the icon index the menu already reads.
//!
//! ## What keeps it honest
//!
//! ## Who reads it
//!
//! Two drawings now: the panel on GTK, which wants a texture, and the surface
//! this desktop draws itself, which wants the bytes. `ready` and `pixels` are
//! the same lookup ending in the two answers, and neither copies more than the
//! one picture asked for. What a surface must never do is decode: the store is
//! a file read once, and a picture that is not in it is asked for from the
//! maker and drawn on the next frame rather than in the middle of this one.
//!
//! ## Read again when it has been written again
//!
//! The store used to be read once per process and that was true for as long as
//! a panel was a process: it came up, read what was there, drew and went away.
//! `console-panel-service` holds every panel now, so the process that reads the store
//! is the one that was already running when the maker wrote it -- a menu opened
//! for the first time asks for sixty pictures, and the opening after it drew
//! none of them, because what the first opening had cached was the absence.
//! So what is held is the file's own stamp beside the bytes, and a store
//! written since is read again. Nothing above here knows the file was read
//! twice.
//!
//! It is a cache, under `~/.cache/console`, and it says what it was made from:
//! a picture is found by the path it was made out of, and the store is rebuilt
//! when the list it was made for is newer than it is. A picture that is not in
//! it is opened the old way, so a store that is missing, stale in part, or
//! written by an older version of this is slower and never wrong.

use console_core_arguments::{Flag, Takes};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::Size;
use console_core_internal_programs::InternalProgram;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_places::Base;
use console_core_places::LocalPlaces;
use console_operating_system::program_runtime::commands::{Linux, Timing};
use console_program_contract::{Command, Executable};
use console_program_runtime::Effect;
use console_program_runtime::commands::{Launch, Streams};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::SystemTime;

use console_core_shapes::Pixels;

pub const MAGIC: &[u8] = b"panel-pictures 2\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Side(pub u32);

pub fn key(of: &str, side: Side) -> Result<String, Never> {
  Ok(format!("{} {of}", side.0))
}

pub fn parse_key(key: &str) -> Result<Option<(&str, Side)>, Never> {
  let (side, of) = match key.split_once(' ') {
    Some((side, of)) => (side, of),
    None => return Ok(None),
  };

  Ok(match side.parse() {
    Ok(side_2) => Some((of, Side(side_2))),
    Err(_not_a_size) => None,
  })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
  pub of: String,
  pub pixels: Pixels,
}

pub const SIDE: Flag = Flag {
  spelling: "--side",
  takes: Takes::Value("PIXELS"),
  about: "the side the caller draws at, the rows' if none is said",
};

pub fn store() -> Result<Option<PathBuf>, Never> {
  let ours = LocalPlaces::run(Base::Cache.ours())?;

  Ok(ours.map(|ours_2| ours_2.join("pictures")))
}

pub fn serialize(pictures: &[Picture]) -> Result<Vec<u8>, Never> {
  let mut head: Vec<u8> = Vec::new();
  let mut body: Vec<u8> = Vec::new();
  let Ok(many) = fitted::<_, u32>(pictures.len());
  head.extend_from_slice(MAGIC);
  head.extend_from_slice(&many.to_le_bytes());

  for picture in pictures {
    let name = picture.of.as_bytes();
    let Ok(called) = fitted::<_, u32>(name.len());
    head.extend_from_slice(&called.to_le_bytes());
    head.extend_from_slice(name);

    let Ok(at) = fitted(body.len());
    let Ok(long) = fitted(picture.pixels.bytes.len());

    for number in [
      picture.pixels.width,
      picture.pixels.height,
      picture.pixels.stride,
      at,
      long,
    ] {
      head.extend_from_slice(&number.to_le_bytes());
    }

    body.extend_from_slice(&picture.pixels.bytes);
  }

  head.extend_from_slice(&body);

  Ok(head)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Where {
  pub width: u32,
  pub height: u32,
  pub stride: u32,
  pub at: u64,
  pub long: u64,
}

impl Where {
  pub fn in_store<'a>(&self, bytes: &'a [u8]) -> Result<Option<&'a [u8]>, Never> {
    let Ok(from) = index(self.at);
    let Ok(end) = index(self.at.within_limits_add(self.long));

    Ok(bytes.get(from..end))
  }

  pub fn pixels(&self, bytes: &[u8]) -> Result<Option<Pixels>, Never> {
    let Ok(held) = self.in_store(bytes);

    Ok(held.map(|held_2| Pixels {
      width: self.width,
      height: self.height,
      stride: self.stride,
      bytes: held_2.to_vec(),
    }))
  }
}

struct Directory<'a> {
  remaining: &'a [u8],
}

#[derive(Debug)]
enum InvalidStore {
  Header,
  Truncated,
  Name,
  Offset,
  Size,
}

struct Entry {
  name: String,
  size: Size<u32>,
  stride: u32,
  offset: u32,
  length: u32,
}

impl Directory<'_> {
  fn number(&mut self) -> Result<u32, InvalidStore> {
    let (word, rest) = self
      .remaining
      .split_first_chunk::<4>()
      .ok_or(InvalidStore::Truncated)?;
    self.remaining = rest;
    Ok(u32::from_le_bytes(*word))
  }

  fn name(&mut self) -> Result<String, InvalidStore> {
    let length = self.number()?;
    let Ok(count) = index(length);
    let (name, rest) = self
      .remaining
      .split_at_checked(count)
      .ok_or(InvalidStore::Truncated)?;
    self.remaining = rest;
    String::from_utf8(name.to_vec()).map_err(|_| InvalidStore::Name)
  }

  fn dimensions(&mut self) -> Result<Size<u32>, InvalidStore> {
    let width = self.number()?;
    let height = self.number()?;
    Ok(Size { width, height })
  }

  fn entry(&mut self) -> Result<Entry, InvalidStore> {
    let name = self.name()?;
    let size = self.dimensions()?;
    let stride = self.number()?;
    let offset = self.number()?;
    let length = self.number()?;
    Ok(Entry {
      name,
      size,
      stride,
      offset,
      length,
    })
  }

  fn entries(&mut self) -> Result<Vec<Entry>, InvalidStore> {
    let count = self.number()?;
    let mut entries = Vec::new();

    for _ in 0..count {
      let entry = self.entry()?;
      entries.push(entry);
    }

    Ok(entries)
  }
}

struct Body {
  start: u64,
  end: u64,
}

impl Body {
  fn locate(&self, entry: Entry) -> Result<(String, Where), InvalidStore> {
    let at = self
      .start
      .checked_add(u64::from(entry.offset))
      .ok_or(InvalidStore::Offset)?;
    let long = u64::from(entry.length);
    let end = at.checked_add(long).ok_or(InvalidStore::Offset)?;
    let Ok(required) = Pixels::required_bytes(entry.size, entry.stride);
    let minimum = required.ok_or(InvalidStore::Size)?;

    match (end <= self.end, long >= minimum, long) {
      (true, true, 1..) => Ok((
        entry.name,
        Where {
          width: entry.size.width,
          height: entry.size.height,
          stride: entry.stride,
          at,
          long,
        },
      )),
      _ => Err(InvalidStore::Size),
    }
  }
}

fn directory(bytes: &[u8]) -> Result<BTreeMap<String, Where>, InvalidStore> {
  let remaining = bytes.strip_prefix(MAGIC).ok_or(InvalidStore::Header)?;
  let mut directory = Directory { remaining };
  let entries = directory.entries()?;
  let Ok(end) = fitted::<_, u64>(bytes.len());
  let Ok(length) = fitted::<_, u64>(directory.remaining.len());
  let body = Body {
    start: end.within_limits_subtract(length),
    end,
  };
  entries
    .into_iter()
    .map(|entry| body.locate(entry))
    .collect()
}

pub fn read(bytes: &[u8]) -> Result<Option<BTreeMap<String, Where>>, Never> {
  Ok(match directory(bytes) {
    Ok(entries) => Some(entries),
    Err(_invalid_cache) => None,
  })
}

type Cache = (Vec<u8>, BTreeMap<String, Where>);

struct Stored {
  written: SystemTime,
  contents: Cache,
}

fn held_store() -> Result<Option<MutexGuard<'static, Option<Stored>>>, Never> {
  #[cfg_attr(
    dylint_lib = "explicit044_no_ambient_value",
    allow(
      explicit044_no_ambient_value,
      reason = "one file, read for as long as the process draws, and the process that draws is now the one holding every panel: what it read at the first opening has to be given up when the maker writes a newer store, so the holder is a lock beside the stamp it was read at and nothing above it knows the file was read twice"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit068_no_global_mutable_state",
    expect(
      explicit068_no_global_mutable_state,
      reason = "this lock owns the process picture store and lends entries to callers; the byte snapshot is replaced only after validation"
    )
  )]
  static HELD: Mutex<Option<Stored>> = Mutex::new(None);

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the store guard covers a map lookup or a memory copy; opening and reading the on-disk store occur outside the guard"
    )
  )]
  let held = HELD.lock();

  Ok(match held {
    Ok(checked) => Some(checked),
    Err(_faulted_cache) => None,
  })
}

struct Snapshot {
  path: PathBuf,
  written: SystemTime,
}

fn modified(path: &Path) -> std::io::Result<SystemTime> {
  let metadata = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::metadata(path),
  )?;
  metadata.modified()
}

impl Snapshot {
  fn current() -> Result<Option<Self>, Never> {
    let Ok(configured) = store();
    let path = match configured {
      Some(path) => path,
      None => return Ok(None),
    };

    Ok(match modified(&path) {
      Ok(written) => Some(Self { path, written }),
      Err(_not_created) => None,
    })
  }

  fn read_file(&self) -> std::io::Result<(Vec<u8>, SystemTime)> {
    let bytes = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(&self.path),
    )?;
    let written = modified(&self.path)?;
    Ok((bytes, written))
  }

  fn load(self) -> Result<Option<Stored>, Never> {
    let (bytes, written) = match self.read_file() {
      Ok(contents) => contents,
      Err(_store_changed) => return Ok(None),
    };

    match written.cmp(&self.written) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Ok(None),
    }

    let Ok(index) = read(&bytes);
    Ok(index.map(|entries| Stored {
      written,
      contents: (bytes, entries),
    }))
  }
}

fn with_cache<T>(
  read_cache: impl FnOnce(&Cache) -> Result<T, Never>,
) -> Result<Option<T>, Never> {
  let Ok(current) = Snapshot::current();

  match current {
    Some(snapshot) => lookup(snapshot, read_cache),
    None => Ok(None),
  }
}

fn lookup<T>(
  snapshot: Snapshot,
  read_cache: impl FnOnce(&Cache) -> Result<T, Never>,
) -> Result<Option<T>, Never> {
  let Ok(held) = held_store();
  let guard = match held {
    Some(guard) => guard,
    None => return Ok(None),
  };
  let prior = guard.as_ref().map(|record| record.written);

  match prior.cmp(&Some(snapshot.written)) {
    std::cmp::Ordering::Equal => read_stored(guard.as_ref(), read_cache),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      drop(guard);
      refresh(snapshot, prior, read_cache)
    }
  }
}

fn refresh<T>(
  snapshot: Snapshot,
  prior: Option<SystemTime>,
  read_cache: impl FnOnce(&Cache) -> Result<T, Never>,
) -> Result<Option<T>, Never> {
  let Ok(loaded) = snapshot.load();
  let fresh = match loaded {
    Some(record) => record,
    None => return Ok(None),
  };
  let Ok(holder) = held_store();
  let mut guard = match holder {
    Some(ready) => ready,
    None => return Ok(None),
  };
  let Ok(()) = publish(&mut guard, prior, fresh);
  read_stored(guard.as_ref(), read_cache)
}

fn publish(
  stored: &mut Option<Stored>,
  prior: Option<SystemTime>,
  fresh: Stored,
) -> Result<(), Never> {
  let current = stored.as_ref().map(|record| record.written);

  match current.cmp(&prior) {
    std::cmp::Ordering::Equal => *stored = Some(fresh),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
  }

  Ok(())
}

fn read_stored<T>(
  stored: Option<&Stored>,
  read_cache: impl FnOnce(&Cache) -> Result<T, Never>,
) -> Result<Option<T>, Never> {
  match stored {
    Some(record) => read_cache(&record.contents).map(Some),
    None => Ok(None),
  }
}

pub fn a_row() -> Result<Side, Never> {
  let Ok(side) = fitted::<i32, u32>(crate::strip::PICTURE);

  Ok(Side(side))
}

pub fn pixels(of: &Path) -> Result<Option<Pixels>, Never> {
  let Ok(side) = a_row();

  pixels_at(of, side)
}

pub fn missing_pictures(wanted: &[String]) -> Result<Vec<String>, Never> {
  let Ok(side) = a_row();

  missing_at(wanted, side)
}

pub fn make(wanted: &[String]) -> Result<(), Never> {
  let Ok(side) = a_row();

  make_at(wanted, side)
}

pub fn pixels_at(of: &Path, side: Side) -> Result<Option<Pixels>, Never> {
  let named = match of.to_str() {
    Some(text) => text,
    None => return Ok(None),
  };
  let Ok(named_key) = key(named, side);
  let Ok(found) = with_cache(|(bytes, entries)| match entries.get(&named_key) {
    Some(entry) => entry.pixels(bytes),
    None => Ok(None),
  });

  Ok(found.flatten())
}

pub fn missing_at(wanted: &[String], side: Side) -> Result<Vec<String>, Never> {
  let Ok(short) = with_cache(|(_, entries)| {
    Ok(
      wanted
        .iter()
        .reject(|path| {
          let Ok(named) = key(path, side);
          entries.contains_key(&named)
        })
        .cloned()
        .collect(),
    )
  });

  Ok(match short {
    Some(unmade) => unmade,
    None => wanted.to_vec(),
  })
}

pub fn make_at(wanted: &[String], side: Side) -> Result<(), Never> {
  #[cfg_attr(
    dylint_lib = "explicit044_no_ambient_value",
    allow(
      explicit044_no_ambient_value,
      reason = "what this process has already asked the maker for, so a second row wanting the same picture does not start a second maker; the rows are built in several places with nothing between them, which is the argument `opening`'s head makes about the same panel"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit068_no_global_mutable_state",
    expect(
      explicit068_no_global_mutable_state,
      reason = "the set deduplicates picture loads already in flight across all surfaces in the process"
    )
  )]
  static ASKED: std::sync::Mutex<Option<std::collections::BTreeSet<String>>> =
    std::sync::Mutex::new(None);

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "this request set is held only while remembering which icons were submitted; the maker is launched after unlocking"
    )
  )]
  let locking = ASKED.lock();
  let mut requested = match locking {
    Ok(entries) => entries,
    Err(_the_lock_is_poisoned) => return Ok(()),
  };

  let asked = requested.get_or_insert_with(std::collections::BTreeSet::new);
  let mut fresh: Vec<String> = Vec::new();

  for of in wanted {
    let Ok(named) = key(of, side);

    fresh.extend(asked.insert(named).then(|| of.clone()));
  }

  drop(requested);

  let missing = fresh.as_slice();

  make_command(side, missing)
}

fn make_command(side: Side, missing: &[String]) -> Result<(), Never> {
  match missing.len() {
    0 => return Ok(()),
    1.. => {}
  }

  let command = Command {
    program: Executable::Internal(InternalProgram::PanelPictures),
    arguments: [SIDE.spelling.to_string(), side.0.to_string()]
      .into_iter()
      .chain(missing.iter().cloned())
      .collect(),
  };
  let Ok(mut platform) = Linux::new(Timing::Background);

  match console_program_runtime::commands::spawn(&command, Streams::QUIET, Launch::Background)
    .run(&mut platform)
  {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("no pictures made: {fault}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};

  type Failure = Box<dyn std::error::Error>;

  const LARGE: u32 = 32 * 32 * 4;

  fn a_picture(of: &str, edge: u32) -> Result<Picture, Never> {
    let side = edge.min(32);
    let Ok(bytes) = index(
      side
        .within_limits_multiply(side)
        .within_limits_multiply(4)
        .min(LARGE),
    );

    let mut picture_bytes = vec![7; 4096];
    picture_bytes.truncate(bytes);
    let Ok(pixels) = Pixels::packed(
      Size {
        width: side,
        height: side,
      },
      picture_bytes,
    );

    Ok(Picture {
      of: of.to_string(),
      pixels,
    })
  }

  #[test]
  fn a_store_says_where_each_picture_is_and_how_big() -> Result<(), Failure> {
    let Ok(one) = a_picture("/usr/share/icons/one.svg", 32);
    let Ok(two) = a_picture("/two.png", 16);
    let Ok(bytes) = serialize(&[one, two]);
    let Ok(held) = read(&bytes);
    let held_2 = held.ok_or("a written store does not read back")?;

    assert_eq!(held_2.len(), 2);

    let one_2 = held_2
      .get("/usr/share/icons/one.svg")
      .ok_or("the first picture")?;
    assert_eq!((one_2.width, one_2.height, one_2.stride), (32, 32, 128));
    assert_eq!(one_2.in_store(&bytes), Ok(Some([7u8; 4096].as_slice())));

    let two_2 = held_2.get("/two.png").ok_or("the second picture")?;

    assert_eq!(two_2.in_store(&bytes), Ok(Some([7u8; 1024].as_slice())));

    Ok(())
  }

  #[test]
  fn half_a_store_is_no_store_rather_than_half_the_pictures() {
    let Ok(one) = a_picture("/one.svg", 32);
    let Ok(bytes) = serialize(&[one]);

    for cut in [
      0,
      4,
      MAGIC.len(),
      MAGIC.len().within_limits_add(4),
      bytes.len().within_limits_subtract(1),
    ] {
      assert_eq!(
        bytes.get(..cut).map(read),
        Some(Ok(None)),
        "a store cut at {cut} was read as a store"
      );
    }
  }

  #[test]
  fn a_file_that_is_not_this_file_is_not_read_at_all() {
    assert_eq!(read(b"not this at all"), Ok(None));
    assert_eq!(read(b"panel-pictures 2\n"), Ok(None));
  }

  #[test]
  fn a_picture_that_points_outside_the_store_is_refused() {
    let Ok(one) = a_picture("/one.svg", 32);
    let Ok(mut bytes) = serialize(&[one]);
    let far = (1_000_000u32).to_le_bytes();
    let Ok(behind) = index(LARGE.within_limits_add(4));

    for (slot, byte) in bytes
      .iter_mut()
      .rev()
      .skip(behind)
      .take(4)
      .zip(far.iter().rev())
    {
      *slot = *byte;
    }

    assert_eq!(read(&bytes), Ok(None));
  }

  #[test]
  fn a_picture_whose_rows_do_not_fit_its_own_pixels_is_refused() {
    let Ok(mut picture) = a_picture("/one.svg", 32);
    picture.pixels.stride = 4096;
    let Ok(bytes) = serialize(&[picture]);

    assert_eq!(read(&bytes), Ok(None));
  }

  #[test]
  fn a_late_file_read_cannot_replace_the_newer_snapshot() {
    let mut stored = None;
    let snapshot = |tag| Stored {
      written: SystemTime::UNIX_EPOCH,
      contents: (vec![tag], BTreeMap::new()),
    };
    let Ok(()) = publish(&mut stored, None, snapshot(2));
    let Ok(()) = publish(&mut stored, None, snapshot(1));
    let Ok(bytes) = read_stored(stored.as_ref(), |cache| Ok(cache.0.clone()));
    assert_eq!(bytes, Some(vec![2]));
  }

  #[test]
  fn an_empty_store_is_a_store_with_nothing_in_it() -> Result<(), Failure> {
    let Ok(bytes) = serialize(&[]);
    let Ok(held) = read(&bytes);
    let pictures = held.ok_or("an empty store is not a store")?;

    assert!(pictures.is_empty());

    Ok(())
  }
}
