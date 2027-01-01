//! The notes on the disk, read and written.
//!
//! A note is a Markdown file whose name is its title: the title as the
//! heading Markdown reads as one, a blank line, and the rest of the note under
//! it. In the app it is one text whose first line is the title, the
//! way Apple's Notes has it, so there is nothing to name before writing and
//! nothing to rename through a second question. [`text`] and [`file`] are the
//! two directions between the file and that text, and a file written somewhere
//! else with no heading is read as its name over everything it holds.
//!
//! A note is kept whole at every change, because the moment somebody stops
//! typing is the moment nobody is going to press anything to say so. What the
//! file held when it was last read or written is carried beside it, and a file
//! that no longer holds that was changed by something else -- the folder may
//! be synced. The change is then kept under a name of its own rather than
//! written over the other one, so neither of the two is lost.
//!
//! The name follows the title when the note is left rather than at every
//! letter, so a title being typed is not a file renamed once per key; a note
//! left with nothing in it was never made, and goes.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, Reader, Unread, Unwritten, Writer};
use console_core_never::Never;

pub const FOLDER: &str = "Notes";

pub const UNTITLED: &str = "New Note";

const ENDING: &str = "md";

const HEADING: &str = "# ";

const ANOTHER: std::ops::Range<u32> = 2..1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
  pub path: PathBuf,
  pub title: String,
  pub opening: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnDisk<'a> {
  pub at: Option<&'a Path>,
  pub known: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
  pub at: PathBuf,
  pub known: String,
  pub destination: Destination,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
  Original,
  Copy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
  Retain,
  Rename(PathBuf),
  Remove,
}

#[derive(Debug)]
pub enum Unkept {
  Unlisted(PathBuf, std::io::Error),
  Unread(Unread),
  Unwritten(Unwritten),
  Unnamed(PathBuf, std::io::Error),
  NamesTaken(String),
}

impl fmt::Display for Unkept {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Unkept::Unlisted(at, fault) => write!(to, "{}: listing the notes: {fault}", at.display()),
      Unkept::Unread(fault) => write!(to, "{fault}"),
      Unkept::Unwritten(fault) => write!(to, "{fault}"),
      Unkept::Unnamed(at, fault) => write!(
        to,
        "{}: naming the note after its title: {fault}",
        at.display()
      ),
      Unkept::NamesTaken(title) => {
        write!(to, "every filename for the note {title:?} is already taken")
      }
    }
  }
}

impl std::error::Error for Unkept {}

impl From<Unread> for Unkept {
  fn from(fault: Unread) -> Self {
    Unkept::Unread(fault)
  }
}

impl From<Unwritten> for Unkept {
  fn from(fault: Unwritten) -> Self {
    Unkept::Unwritten(fault)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn listed<Dependency: Reader + FileSystem>(
  folder: &Path,
) -> impl Effect<Vec<Note>, Unkept, Dependency> {
  move |files: &mut Dependency| list_notes(folder, files)
}

fn list_notes(
  folder: &Path,
  files: &mut (impl Reader + FileSystem),
) -> Result<Vec<Note>, Unkept> {
  let entries = match filesystem::read_directory(folder).run(files) {
    Ok(entries) => entries,
    Err(fault) => {
      return match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => Ok(Vec::new()),
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          Err(Unkept::Unlisted(folder.to_path_buf(), fault))
        }
      };
    }
  };

  let mut found = Vec::new();

  for entry in entries.flat_map(Result::ok) {
    let Ok(listed) = note(entry.path(), files);

    found.extend(listed);
  }

  found.sort_by(|(one, _), (other, _)| other.cmp(one));

  Ok(found.into_iter().map(|(_, note)| note).collect())
}

fn note(
  path: PathBuf,
  files: &mut (impl Reader + FileSystem),
) -> Result<Option<(SystemTime, Note)>, Never> {
  let title = match (
    path.extension().and_then(|ending| ending.to_str()),
    path.file_stem().and_then(|stem| stem.to_str()),
  ) {
    (Some(ENDING), Some(stem)) => stem.to_string(),
    (Some(_) | None, Some(_) | None) => return Ok(None),
  };
  let Ok(changed) = recorded(&path, files);
  let Ok(opening) = preview(&path, files);

  Ok(Some((
    changed,
    Note {
      path,
      title,
      opening,
    },
  )))
}

fn recorded(path: &Path, files: &mut (impl Reader + FileSystem)) -> Result<SystemTime, Never> {
  Ok(
    match filesystem::metadata(path)
      .run(files)
      .and_then(|held| held.modified())
    {
      Ok(changed) => changed,
      Err(_said_when_it_is_opened) => SystemTime::UNIX_EPOCH,
    },
  )
}

fn preview(path: &Path, files: &mut (impl Reader + FileSystem)) -> Result<String, Never> {
  Ok(
    match console_operating_system_atomic_writes::text_or_empty(path).run(files) {
      Ok(file) => {
        let Ok(written) = text(&file, path);
        let Ok(opening) = opening(&written);

        opening
      }
      Err(_said_when_it_is_opened) => String::new(),
    },
  )
}

struct NoteFile(String);

impl AsRef<Path> for NoteFile {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

pub fn path(folder: &Path, title: &str) -> Result<PathBuf, Never> {
  let Ok(valid) = console_core_file_names::a_name(title);
  let name = match &valid {
    Some(name) => name.as_str(),
    None => UNTITLED,
  };

  Ok(folder.join(NoteFile(format!("{name}.{ENDING}"))))
}

#[must_use = "this effect does nothing until it is run"]
pub fn rename_hint<Files: FileSystem>(
  at: &Path,
) -> impl Effect<Option<&str>, std::io::Error, Files> {
  move |files: &mut Files| {
    let name = match at.to_str() {
      Some(name) => name,
      None => return Ok(None),
    };

    match filesystem::link_metadata(at).run(files) {
      Ok(_) => Ok(None),
      Err(fault) => absent_name(name, fault),
    }
  }
}

fn absent_name(name: &str, fault: std::io::Error) -> Result<Option<&str>, std::io::Error> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => Ok(Some(name)),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
  }
}

pub fn text(file: &str, at: &Path) -> Result<String, Never> {
  let Ok(parts) = heading_of(file, at);

  joined(parts)
}

fn stem_name(at: &Path) -> Result<&str, Never> {
  Ok(match at.file_stem().and_then(|stem| stem.to_str()) {
    Some(stem) => stem,
    None => "",
  })
}

fn split_line(file: &str) -> Result<(&str, &str), Never> {
  Ok(match file.split_once('\n') {
    Some((first, rest)) => (first, rest),
    None => (file, ""),
  })
}

fn heading_of<'a>(file: &'a str, at: &'a Path) -> Result<(&'a str, &'a str), Never> {
  let Ok((first, rest)) = split_line(file);

  match first.strip_prefix(HEADING) {
    Some(title) => {
      let Ok(under) = after_heading(rest);

      Ok((title, under))
    }
    None => {
      let Ok(name) = stem_name(at);

      Ok((name, file))
    }
  }
}

fn after_heading(rest: &str) -> Result<&str, Never> {
  Ok(match rest.strip_prefix('\n') {
    Some(under) => under,
    None => rest,
  })
}

fn joined((title, under): (&str, &str)) -> Result<String, Never> {
  let body = under.trim_end();

  Ok(match body.len() {
    0 => title.trim().to_string(),
    1.. => format!("{}\n{body}", title.trim()),
  })
}

pub fn file(text: &str) -> Result<String, Never> {
  let (title, under) = match text.split_once('\n') {
    Some((title, under)) => (title, under),
    None => (text, ""),
  };

  let body = under.trim_end();

  Ok(match (title.trim(), body.is_empty()) {
    ("", true) => String::new(),
    (heading, true) => format!("{HEADING}{heading}\n"),
    (heading, false) => format!("{HEADING}{heading}\n\n{body}\n"),
  })
}

pub fn title(text: &str) -> Result<String, Never> {
  let first = match text.split_once('\n') {
    Some((first, _under)) => first,
    None => text,
  };

  let Ok(named) = console_core_file_names::a_name(first);

  Ok(match named {
    Some(named_2) => named_2,
    None => UNTITLED.to_string(),
  })
}

fn opening(text: &str) -> Result<String, Never> {
  Ok(
    match text
      .lines()
      .skip(1)
      .map(str::trim)
      .find(|line| !line.is_empty())
    {
      Some(line) => line.to_string(),
      None => String::new(),
    },
  )
}

fn keep_new(
  folder: &Path,
  title: &str,
  bytes: &[u8],
  files: &mut impl Writer,
) -> Result<PathBuf, Unkept> {
  let Ok(first) = path(folder, title);

  let another = ANOTHER.map(|count| {
    let Ok(another) = path(folder, &format!("{title} {count}"));

    another
  });

  for at in std::iter::once(first).chain(another) {
    let kept = place_new(at, bytes, files)?;

    match kept {
      Some(path) => return Ok(path),
      None => {}
    }
  }

  Err(Unkept::NamesTaken(title.to_string()))
}

fn place_new(
  at: PathBuf,
  bytes: &[u8],
  files: &mut impl Writer,
) -> Result<Option<PathBuf>, Unkept> {
  match console_operating_system_atomic_writes::whole_in_new_file_with_folders(&at, bytes).run(files) {
    Ok(()) => Ok(Some(at)),
    Err(Unwritten::Moving(target, fault)) => already_there(target, fault),
    Err(fault) => Err(Unkept::Unwritten(fault)),
  }
}

fn already_there(target: PathBuf, fault: std::io::Error) -> Result<Option<PathBuf>, Unkept> {
  match fault.kind().cmp(&std::io::ErrorKind::AlreadyExists) {
    ::core::cmp::Ordering::Equal => Ok(None),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
      Err(Unkept::Unwritten(Unwritten::Moving(target, fault)))
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn save<'note, Dependency: Reader + Writer>(
  folder: &'note Path,
  written: OnDisk<'note>,
  text: &'note str,
) -> impl Effect<Record, Unkept, Dependency> + 'note {
  move |files: &mut Dependency| save_note(folder, written, text, files)
}

fn save_note(
  folder: &Path,
  written: OnDisk<'_>,
  text: &str,
  files: &mut (impl Reader + Writer),
) -> Result<Record, Unkept> {
  let OnDisk { at, known } = written;
  let Ok(whole) = file(text);
  let Ok(title) = title(text);

  match at {
    Some(path) => {
      let placed = write_where_it_was(path, known.as_bytes(), &whole, files)?;

      match placed {
        Placed::Written(record) => Ok(record),
        Placed::Aside => copied(folder, &title, whole, Destination::Copy, files),
      }
    }
    None => copied(folder, &title, whole, Destination::Original, files),
  }
}

enum Placed {
  Written(Record),
  Aside,
}

fn write_where_it_was(
  at: &Path,
  known: &[u8],
  whole: &str,
  files: &mut (impl Reader + Writer),
) -> Result<Placed, Unkept> {
  let now = console_operating_system_atomic_writes::text_or_empty(at).run(files)?;

  match now.as_bytes().cmp(known) {
    core::cmp::Ordering::Equal => {
      console_operating_system_atomic_writes::whole_with_folders(at, whole.as_bytes()).run(files)?;

      Ok(Placed::Written(Record {
        at: at.to_path_buf(),
        known: whole.to_string(),
        destination: Destination::Original,
      }))
    }
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => Ok(Placed::Aside),
  }
}

fn copied(
  folder: &Path,
  title: &str,
  whole: String,
  destination: Destination,
  files: &mut (impl Reader + Writer),
) -> Result<Record, Unkept> {
  let saved = keep_new(folder, title, whole.as_bytes(), files)?;

  Ok(Record {
    at: saved,
    known: whole,
    destination,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn leave<'note, Dependency: Reader + Writer + FileSystem>(
  folder: &'note Path,
  written: OnDisk<'note>,
  text: &'note str,
) -> impl Effect<Leave, Unkept, Dependency> + 'note {
  move |files: &mut Dependency| finish_note(folder, written, text, files)
}

fn finish_note(
  folder: &Path,
  written: OnDisk<'_>,
  text: &str,
  files: &mut (impl Reader + Writer + FileSystem),
) -> Result<Leave, Unkept> {
  let (at, known) = match written {
    OnDisk {
      at: Some(at),
      known,
    } => (at, known),
    OnDisk { at: None, .. } => return Ok(Leave::Retain),
  };
  let now = console_operating_system_atomic_writes::text_or_empty(at).run(files)?;

  match now.as_str().cmp(known) {
    core::cmp::Ordering::Equal => leave_body(folder, text, at, files),
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => Ok(Leave::Retain),
  }
}

fn leave_body(
  folder: &Path,
  text: &str,
  at: &Path,
  files: &mut (impl Reader + Writer + FileSystem),
) -> Result<Leave, Unkept> {
  match text.trim().as_bytes() {
    [] => remove_note(at, files),
    [_, ..] => rename_if_needed(folder, text, at, files),
  }
}

fn remove_note(
  at: &Path,
  files: &mut (impl Reader + Writer + FileSystem),
) -> Result<Leave, Unkept> {
  match filesystem::remove_file(at).run(files) {
    Ok(()) => Ok(Leave::Remove),
    Err(fault) => gone_already(at, fault),
  }
}

fn gone_already(at: &Path, fault: std::io::Error) -> Result<Leave, Unkept> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    ::core::cmp::Ordering::Equal => Ok(Leave::Remove),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
      Err(Unkept::Unnamed(at.to_path_buf(), fault))
    }
  }
}

fn rename_if_needed(
  folder: &Path,
  text: &str,
  at: &Path,
  files: &mut (impl Reader + Writer + FileSystem),
) -> Result<Leave, Unkept> {
  let Ok(title) = title(text);
  let Ok(named) = path(folder, &title);

  match named.as_path().cmp(at) {
    core::cmp::Ordering::Equal => Ok(Leave::Retain),
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => rename_away(at, named, files),
  }
}

fn rename_away(
  at: &Path,
  named: PathBuf,
  files: &mut (impl Reader + Writer + FileSystem),
) -> Result<Leave, Unkept> {
  match console_operating_system_atomic_writes::rename_without_overwriting(at, &named).run(files) {
    Ok(()) => Ok(Leave::Rename(named)),
    Err(fault) => name_taken(at, fault),
  }
}

fn name_taken(at: &Path, fault: std::io::Error) -> Result<Leave, Unkept> {
  match fault.kind().cmp(&std::io::ErrorKind::AlreadyExists) {
    ::core::cmp::Ordering::Equal => Ok(Leave::Retain),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
      Err(Unkept::Unnamed(at.to_path_buf(), fault))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::LocalFiles;
  use std::path::Path;

  type Failure = Box<dyn std::error::Error>;

  const NOTHING_YET: OnDisk<'static> = OnDisk {
    at: None,
    known: "",
  };

  #[test]
  fn a_note_is_its_title_over_a_blank_line_over_the_rest() {
    assert_eq!(
      file("Groceries\nmilk\n\neggs"),
      Ok("# Groceries\n\nmilk\n\neggs\n".to_string())
    );
    assert_eq!(file("Later"), Ok("# Later\n".to_string()));
    assert_eq!(
      file("  \n"),
      Ok(String::new()),
      "nothing written is nothing to keep"
    );
  }

  #[test]
  fn a_file_read_back_is_the_text_it_was_written_from() {
    let written = "Groceries\nmilk\n\n- eggs\n- bread";
    let Ok(kept) = file(written);

    assert_eq!(
      text(&kept, Path::new("Groceries.md")),
      Ok(written.to_string())
    );
  }

  #[test]
  fn a_file_written_somewhere_else_without_a_heading_is_its_name_over_all_of_it() {
    assert_eq!(
      text("first\n\nsecond\n", Path::new("Ideas.md")),
      Ok("Ideas\nfirst\n\nsecond".to_string())
    );
    assert_eq!(
      text("#hashtag\nmore", Path::new("Tags.md")),
      Ok("Tags\n#hashtag\nmore".to_string()),
      "a tag is not a heading"
    );
    assert_eq!(
      text("# Only a title", Path::new("Elsewhere.md")),
      Ok("Only a title".to_string())
    );
  }

  #[test]
  fn the_title_is_the_first_line_or_a_new_note() {
    assert_eq!(title("Groceries\nmilk"), Ok("Groceries".to_string()));
    assert_eq!(title("\nmilk"), Ok(UNTITLED.to_string()));
    assert_eq!(
      title("a/b"),
      Ok(UNTITLED.to_string()),
      "a slash cannot be in a file's name"
    );
  }

  #[test]
  fn the_notes_are_the_markdown_files_newest_first_with_how_each_opens() -> Result<(), Failure> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-listed"),
    )?;
    let _old = age_the_first(&folder)?;
    let notes = LocalFiles::run(listed(&folder))?;
    let seen: Vec<(String, String)> = notes
      .into_iter()
      .map(|note| (note.title, note.opening))
      .collect();

    assert_eq!(
      seen,
      vec![
        ("New".to_string(), String::new()),
        ("Old".to_string(), "first words".to_string())
      ]
    );

    Ok(())
  }

  #[test]
  fn a_folder_not_made_yet_holds_no_notes() -> Result<(), Failure> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-none"),
    )?;

    let notes = LocalFiles::run(listed(&folder.join(FOLDER)))?;

    assert_eq!(notes, Vec::new());

    Ok(())
  }

  #[test]
  fn a_new_note_takes_a_name_nobody_has() -> Result<(), Failure> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-free"),
    )?;

    let first = LocalFiles::run(save(&folder, NOTHING_YET, "Groceries"))?;
    let second = LocalFiles::run(save(&folder, NOTHING_YET, "Groceries\nfor Sunday"))?;

    assert_eq!(first.at, folder.join("Groceries.md"));
    assert_eq!(
      second.at,
      folder.join("Groceries 2.md"),
      "the first is somebody's note"
    );

    Ok(())
  }

  #[test]
  fn a_note_kept_twice_is_written_over_itself() -> Result<(), Failure> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-again"),
    )?;

    let first = LocalFiles::run(save(&folder, NOTHING_YET, "Groceries\nmilk"))?;
    let again = LocalFiles::run(save(
      &folder,
      OnDisk {
        at: Some(&first.at),
        known: &first.known,
      },
      "Groceries\nmilk and eggs",
    ))?;

    assert_eq!(
      again,
      Record {
        at: first.at.clone(),
        known: "# Groceries\n\nmilk and eggs\n".to_string(),
        destination: Destination::Original
      }
    );
    let on_the_disk = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&first.at),
    )?;

    assert_eq!(on_the_disk, again.known);

    Ok(())
  }

  #[test]
  fn a_note_changed_somewhere_else_is_not_written_over() -> Result<(), Failure> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-copy"),
    )?;

    let first = LocalFiles::run(save(&folder, NOTHING_YET, "Groceries\nmilk"))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &first.at,
      b"# Groceries\n\nbread\n",
    ))?;

    let kept = LocalFiles::run(save(
      &folder,
      OnDisk {
        at: Some(&first.at),
        known: &first.known,
      },
      "Groceries\nmilk and eggs",
    ))?;

    assert_eq!(kept.destination, Destination::Copy);
    assert_eq!(kept.at, folder.join("Groceries 2.md"));
    let (theirs, mine) = both_texts(&first.at, &kept.at)?;

    assert_eq!(
      theirs, "# Groceries\n\nbread\n",
      "the other change is still there"
    );
    assert_eq!(mine, "# Groceries\n\nmilk and eggs\n", "and so is this one");

    Ok(())
  }

  #[test]
  fn a_note_left_takes_its_title_as_its_name() -> Result<(), Failure> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-renamed"),
    )?;

    let first = LocalFiles::run(save(&folder, NOTHING_YET, "G"))?;
    let typed = LocalFiles::run(save(
      &folder,
      OnDisk {
        at: Some(&first.at),
        known: &first.known,
      },
      "Groceries\nmilk",
    ))?;
    let left = LocalFiles::run(leave(
      &folder,
      OnDisk {
        at: Some(&typed.at),
        known: &typed.known,
      },
      "Groceries\nmilk",
    ))?;

    assert_eq!(left, Leave::Rename(folder.join("Groceries.md")));
    assert!(
      matches!(console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(&first.at)), Err(fault) if fault.kind() == std::io::ErrorKind::NotFound)
    );

    Ok(())
  }

  #[test]
  fn a_note_left_under_a_title_somebody_has_keeps_its_own_name() -> Result<(), Failure> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-taken"),
    )?;
    let (mine, typed, left) = leave_a_taken_title(&folder)?;
    let kept = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&mine.at),
    )?;

    assert_eq!(left, Leave::Retain);
    assert_eq!(kept, typed.known);

    Ok(())
  }

  #[test]
  fn a_note_left_empty_was_never_made() -> Result<(), Failure> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("notes-empty"),
    )?;

    let first = LocalFiles::run(save(&folder, NOTHING_YET, "G"))?;
    let emptied = LocalFiles::run(save(
      &folder,
      OnDisk {
        at: Some(&first.at),
        known: &first.known,
      },
      "",
    ))?;
    let left = LocalFiles::run(leave(
      &folder,
      OnDisk {
        at: Some(&emptied.at),
        known: &emptied.known,
      },
      "",
    ))?;

    assert_eq!(left, Leave::Remove);
    assert!(
      matches!(console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(&first.at)), Err(fault) if fault.kind() == std::io::ErrorKind::NotFound)
    );

    Ok(())
  }

  fn age_the_first(folder: &Path) -> Result<Record, Failure> {
    let old = LocalFiles::run(save(folder, NOTHING_YET, "Old\nfirst words"))?;
    let _new = LocalFiles::run(save(folder, NOTHING_YET, "New"))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &folder.join("picture.png"),
      b"",
    ))?;

    let older = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::open_read_only(&old.at),
    )?;

    filesystem::set_file_modified(SystemTime::UNIX_EPOCH).run(&mut &older)?;

    Ok(old)
  }

  fn both_texts(theirs: &Path, mine: &Path) -> Result<(String, String), Failure> {
    let theirs_2 = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(theirs),
    )?;
    let mine_2 = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(mine),
    )?;

    Ok((theirs_2, mine_2))
  }

  fn leave_a_taken_title(folder: &Path) -> Result<(Record, Record, Leave), Failure> {
    let _theirs = LocalFiles::run(save(folder, NOTHING_YET, "Groceries"))?;
    let mine = LocalFiles::run(save(folder, NOTHING_YET, "Shopping"))?;
    let typed = LocalFiles::run(save(
      folder,
      OnDisk {
        at: Some(&mine.at),
        known: &mine.known,
      },
      "Groceries\nmilk",
    ))?;
    let left = LocalFiles::run(leave(
      folder,
      OnDisk {
        at: Some(&typed.at),
        known: &typed.known,
      },
      "Groceries\nmilk",
    ))?;

    Ok((mine, typed, left))
  }
}
