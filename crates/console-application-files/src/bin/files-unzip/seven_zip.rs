//! List a private copy and send each member's bytes through stdout. Only the
//! Files helper creates paths, and it publishes the folder after all members
//! have passed validation.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read};
use std::path::Path;
use std::process::Command;

use console_application_files::paths::ChildName;
use console_core_atomic_writes::{LocalFiles, filesystem, whole_in_new_file_with_folders};
use console_core_external_programs::{Effect, Program, Programs};
use console_core_number_conversion::fixed_index;

const ARCHIVE_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const EXPANDED_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MEMBER_BYTES: u64 = 128 * 1024 * 1024;
const MEMBERS: u64 = 4096;
const PATH_BYTES: u64 = 4095;
const INVALID: ErrorKind = ErrorKind::InvalidData;

#[must_use = "this effect does nothing until it is run"]
pub(super) fn unpack<'files, Dependency: Programs>(
  archive: &'files Path,
  contents: &'files Path,
) -> impl Effect<(), io::Error, Dependency> + 'files {
  move |programs: &mut Dependency| {
    let snapshot = contents.with_file_name("archive");
    copy_archive(archive, &snapshot)?;
    let directory = listing(&snapshot, programs)?;
    let entries = members(&directory)?;

    for (name, member) in entries {
      let destination = contents.join(name);

      match member {
        Member::Directory => LocalFiles::run(filesystem::create_folders(&destination))?,
        Member::File(expected) => {
          let bytes = read_member(&snapshot, name.0, expected, programs)?;
          LocalFiles::run(whole_in_new_file_with_folders(&destination, &bytes))
            .map_err(io::Error::other)?;
        }
      }
    }

    Ok(())
  }
}

fn copy_archive(from: &Path, snapshot: &Path) -> io::Result<()> {
  let source = LocalFiles::run(filesystem::metadata(from))?;
  source
    .is_file()
    .then_some(())
    .ok_or_else(|| io::Error::new(INVALID, "the archive must be a regular file"))?;
  let input = LocalFiles::run(filesystem::open_read_only(from))?;
  let metadata = console_core_atomic_writes::run_shared(
    console_core_atomic_writes::filesystem::file_metadata(),
    &input,
  )?;
  metadata
    .is_file()
    .then_some(())
    .ok_or_else(|| io::Error::new(INVALID, "the archive must be a regular file"))?;

  match metadata.len().cmp(&ARCHIVE_BYTES) {
    Ordering::Less | Ordering::Equal => {}
    Ordering::Greater => {
      return Err(io::Error::new(
        INVALID,
        "the archive exceeds its compressed size limit",
      ));
    }
  }

  let mut options = std::fs::OpenOptions::new();
  #[cfg_attr(
    dylint_lib = "explicit040_no_torn_write",
    expect(
      explicit040_no_torn_write,
      reason = "this new file is scratch inside the private extraction directory and is read only after the copy completes"
    )
  )]
  options.write(true).create_new(true);
  let mut output = LocalFiles::run(filesystem::open(snapshot, &options))?;
  let copied = io::copy(
    &mut input.take(ARCHIVE_BYTES.saturating_add(1)),
    &mut output,
  )?;

  match copied.cmp(&ARCHIVE_BYTES) {
    Ordering::Less | Ordering::Equal => Ok(()),
    Ordering::Greater => Err(io::Error::new(
      INVALID,
      "the archive exceeds its compressed size limit",
    )),
  }
}

fn listing(archive: &Path, programs: &mut impl Programs) -> io::Result<String> {
  let Ok(mut seven) = Program::SevenZip.command();
  seven
    .args(["l", "-slt", "-ba", "-sccUTF-8", "-p", "--"])
    .arg(archive);
  let listing = output(&mut seven, programs)?;

  String::from_utf8(listing).map_err(|fault| io::Error::new(ErrorKind::InvalidData, fault))
}

#[derive(Debug)]
enum Member {
  Directory,
  File(u64),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct MemberName<'a>(&'a str);

impl<'a> MemberName<'a> {
  fn checked(name: &'a str) -> io::Result<Self> {
    let Ok(length) = fixed_index(name.len());
    let valid =
      length <= PATH_BYTES && !name.contains(['\\', ':']) && !name.chars().any(char::is_control);
    valid
      .then_some(())
      .ok_or_else(|| io::Error::new(INVALID, format!("invalid archive member path {name:?}")))?;

    for part in name.split('/') {
      let _component = ChildName::new(part)
        .map_err(|_| io::Error::new(INVALID, format!("invalid archive member path {name:?}")))?;
    }

    Ok(Self(name))
  }
}

impl AsRef<Path> for MemberName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

fn members(listing: &str) -> io::Result<BTreeMap<MemberName<'_>, Member>> {
  let mut entries = BTreeMap::new();
  let mut total = 0_u64;

  for block in listing
    .split("\n\n")
    .filter(|block| !block.trim().is_empty())
  {
    let record = MemberRecord(block);
    let path = record.field("Path = ")?;
    let path_text =
      path.ok_or_else(|| io::Error::new(INVALID, "an archive entry has no path"))?;
    let name = MemberName::checked(path_text)?;
    let member = member_kind(&record)?;
    let Ok(count) = fixed_index(entries.len());
    total = match member {
      Member::Directory => total,
      Member::File(length) => total.saturating_add(length),
    };

    match (count.cmp(&MEMBERS), total.cmp(&EXPANDED_BYTES)) {
      (Ordering::Less, Ordering::Less | Ordering::Equal) => {}
      (_, _) => {
        return Err(io::Error::new(
          INVALID,
          "the archive exceeds its member or expanded size limit",
        ));
      }
    }

    match entries.entry(name) {
      std::collections::btree_map::Entry::Vacant(slot) => {
        slot.insert(member);
      }
      std::collections::btree_map::Entry::Occupied(_) => {
        return Err(io::Error::new(
          INVALID,
          format!("duplicate archive member {path_text:?}"),
        ));
      }
    }
  }

  Ok(entries)
}

enum EntryType {
  Special,
  Regular,
}

impl From<bool> for EntryType {
  fn from(special: bool) -> Self {
    match special {
      true => Self::Special,
      false => Self::Regular,
    }
  }
}

fn member_kind(record: &MemberRecord<'_>) -> io::Result<Member> {
  let mode_field = record.field("Attributes = ")?;
  let attributes = mode_field.map_or("", std::convert::identity);
  let special_mode = attributes
    .split_ascii_whitespace()
    .any(|mode| mode.len() == 10 && mode.starts_with(['l', 'b', 'c', 'p', 's']));
  let symbolic = record.field("Symbolic Link = ")?;
  let hard = record.field("Hard Link = ")?;
  let stream = record.field("Alternate Stream = ")?;
  let links = symbolic.is_some() || hard.is_some() || stream == Some("+");

  match EntryType::from(special_mode || links) {
    EntryType::Special => {
      return Err(io::Error::new(
        INVALID,
        "the archive contains a link, stream, or special file",
      ));
    }
    EntryType::Regular => {}
  }

  let folder = record.field("Folder = ")?;

  match (folder, attributes.as_bytes()) {
    (Some("+"), _) | (None, [b'D', ..]) => return Ok(Member::Directory),
    (Some("-") | None, _) => {}
    (Some(_), _) => return Err(io::Error::new(INVALID, "invalid archive folder marker")),
  }

  let size_field = record.field("Size = ")?;
  let size_text =
    size_field.ok_or_else(|| io::Error::new(INVALID, "an archive member has no size"))?;
  let size = size_text
    .parse::<u64>()
    .map_err(|fault| io::Error::new(INVALID, fault))?;

  match size.cmp(&MEMBER_BYTES) {
    Ordering::Less | Ordering::Equal => Ok(Member::File(size)),
    Ordering::Greater => Err(io::Error::new(
      INVALID,
      "an archive member exceeds its expanded size limit",
    )),
  }
}

struct MemberRecord<'a>(&'a str);

impl<'a> MemberRecord<'a> {
  fn field(&self, label: &str) -> io::Result<Option<&'a str>> {
    let mut values = self.0.lines().filter_map(|line| line.strip_prefix(label));
    let field = values.next();

    match (field, values.next()) {
      (_, Some(_)) => Err(io::Error::new(
        INVALID,
        format!("duplicate archive field {label:?}"),
      )),
      (value, None) => Ok(value),
    }
  }
}

fn read_member(
  archive: &Path,
  name: &str,
  expected: u64,
  programs: &mut impl Programs,
) -> io::Result<Vec<u8>> {
  let Ok(mut seven) = Program::SevenZip.command();
  #[cfg_attr(
    dylint_lib = "explicit107_no_unconfined_archive_extraction",
    expect(
      explicit107_no_unconfined_archive_extraction,
      reason = "7z writes one checked member to bounded stdout and the caller owns every filesystem write in the private stage"
    )
  )]
  seven
    .args(["x", "-so", "-spd", "-ssc", "-bsp0", "-p", "--"])
    .arg(archive)
    .arg(name);
  let bytes = output(&mut seven, programs)?;
  let length = u64::try_from(bytes.len()).map_err(|fault| io::Error::new(INVALID, fault))?;

  match length.cmp(&expected) {
    Ordering::Equal => Ok(bytes),
    Ordering::Less | Ordering::Greater => Err(io::Error::new(
      INVALID,
      format!("archive member {name:?} differs from its listed size"),
    )),
  }
}

fn output(command: &mut Command, programs: &mut impl Programs) -> io::Result<Vec<u8>> {
  let done = programs.capture(command)?;

  match done.status.code() {
    Some(0) => Ok(done.stdout),
    Some(_) | None => {
      #[cfg_attr(
        dylint_lib = "explicit089_no_lossy_text",
        expect(
          explicit089_no_lossy_text,
          reason = "7z stderr is displayed only as a diagnostic"
        )
      )]
      let said = String::from_utf8_lossy(&done.stderr);
      let last = said.lines().rev().find(|line| !line.trim().is_empty());

      Err(io::Error::new(
        INVALID,
        last.map_or("7z could not unpack this", str::trim),
      ))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_archive_keeps_literal_names_and_empty_directories() -> io::Result<()> {
    let listing = "Path = wrapper\nAttributes = D drwxr-xr-x\nSize = 0\n\n\
      Path = wrapper/file [1].txt\nFolder = -\nSize = 4\n";
    let parsed = members(listing)?;

    assert!(matches!(
      parsed.get(&MemberName("wrapper")),
      Some(Member::Directory)
    ));
    assert!(matches!(
      parsed.get(&MemberName("wrapper/file [1].txt")),
      Some(Member::File(4))
    ));

    Ok(())
  }

  #[test]
  fn an_archive_refuses_unsafe_members_and_budgets() {
    let ordinary = "Path = file\nSize = 4\n";
    let duplicate = format!("{ordinary}\n{ordinary}");
    let oversized = format!("Path = file\nSize = {}", MEMBER_BYTES.saturating_add(1));

    for rejected in [
      "Path = ../escape\nSize = 4",
      "Path = /absolute\nSize = 4",
      "Path = link\nAttributes = A lrwxrwxrwx\nSize = 4",
      "Path = link\nHard Link = target\nSize = 4",
      &duplicate,
      &oversized,
    ] {
      assert!(matches!(members(rejected), Err(fault) if fault.kind() == ErrorKind::InvalidData));
    }
  }
}
