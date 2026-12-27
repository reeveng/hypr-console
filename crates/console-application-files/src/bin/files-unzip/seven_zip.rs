//! List a private copy and send each member's bytes through stdout. Only the
//! Files helper creates paths, and it publishes the folder after all members
//! have passed validation.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsAdd;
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
  move |programs: &mut Dependency| unpack_with(archive, contents, programs)
}

fn unpack_with(archive: &Path, contents: &Path, programs: &mut impl Programs) -> io::Result<()> {
  let snapshot = contents.with_file_name("archive");
  copy_archive(archive, &snapshot)?;
  let directory = listing(&snapshot, programs)?;
  let entries = members(&directory)?;

  write_members(&snapshot, contents, &entries, programs)
}

fn write_members(
  snapshot: &Path,
  contents: &Path,
  entries: &BTreeMap<MemberName<'_>, Member>,
  programs: &mut impl Programs,
) -> io::Result<()> {
  for (name, member) in entries {
    write_member(snapshot, contents, *name, member, programs)?;
  }

  Ok(())
}

fn write_member(
  snapshot: &Path,
  contents: &Path,
  name: MemberName<'_>,
  member: &Member,
  programs: &mut impl Programs,
) -> io::Result<()> {
  let destination = contents.join(name);

  match member {
    Member::Directory => {
      let _created = LocalFiles::run(filesystem::create_folders(&destination))?;

      Ok(())
    }
    Member::File(expected) => write_file(snapshot, name.0, *expected, &destination, programs),
  }
}

fn write_file(
  snapshot: &Path,
  name: &str,
  expected: u64,
  destination: &Path,
  programs: &mut impl Programs,
) -> io::Result<()> {
  let bytes = read_member(snapshot, name, expected, programs)?;
  let _written =
    LocalFiles::run(whole_in_new_file_with_folders(destination, &bytes)).map_err(io::Error::other)?;

  Ok(())
}

fn copy_archive(from: &Path, snapshot: &Path) -> io::Result<()> {
  let input = open_archive(from)?;
  let metadata = file_meta(&input)?;
  within_limit(metadata.len())?;

  write_snapshot(snapshot, input)
}

fn open_archive(from: &Path) -> io::Result<std::fs::File> {
  let source = LocalFiles::run(filesystem::metadata(from))?;
  regular(&source)?;

  LocalFiles::run(filesystem::open_read_only(from))
}

fn regular(metadata: &std::fs::Metadata) -> io::Result<()> {
  let _file = metadata
    .is_file()
    .then_some(())
    .ok_or_else(|| io::Error::new(INVALID, "the archive must be a regular file"))?;

  Ok(())
}

fn file_meta(input: &std::fs::File) -> io::Result<std::fs::Metadata> {
  let metadata = console_core_atomic_writes::run_shared(
    console_core_atomic_writes::filesystem::file_metadata(),
    input,
  )?;
  regular(&metadata)?;

  Ok(metadata)
}

fn within_limit(len: u64) -> io::Result<()> {
  match len.cmp(&ARCHIVE_BYTES) {
    Ordering::Less | Ordering::Equal => Ok(()),
    Ordering::Greater => Err(io::Error::new(
      INVALID,
      "the archive exceeds its compressed size limit",
    )),
  }
}

fn write_snapshot(snapshot: &Path, input: std::fs::File) -> io::Result<()> {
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
  let copied = io::copy(&mut input.take(ARCHIVE_BYTES.within_limits_add(1)), &mut output)?;

  copied_limit(copied)
}

fn copied_limit(copied: u64) -> io::Result<()> {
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

  for block in listing.split("\n\n").reject(|block| block.trim().is_empty()) {
    add_member(&mut entries, &mut total, block)?;
  }

  Ok(entries)
}

fn add_member<'a>(
  entries: &mut BTreeMap<MemberName<'a>, Member>,
  total: &mut u64,
  block: &'a str,
) -> io::Result<()> {
  let record = MemberRecord(block);
  let path = record.field("Path = ")?;
  let path_text = path.ok_or_else(|| io::Error::new(INVALID, "an archive entry has no path"))?;
  let name = MemberName::checked(path_text)?;
  let member = member_kind(&record)?;
  grow(entries, total, &member)?;

  insert(entries, name, member, path_text)
}

fn grow(
  entries: &BTreeMap<MemberName<'_>, Member>,
  total: &mut u64,
  member: &Member,
) -> io::Result<()> {
  *total = match member {
    Member::Directory => *total,
    Member::File(length) => total.within_limits_add(*length),
  };
  let Ok(count) = fixed_index(entries.len());

  match (count.cmp(&MEMBERS), (*total).cmp(&EXPANDED_BYTES)) {
    (Ordering::Less, Ordering::Less | Ordering::Equal) => Ok(()),
    (_, _) => Err(io::Error::new(
      INVALID,
      "the archive exceeds its member or expanded size limit",
    )),
  }
}

fn insert<'a>(
  entries: &mut BTreeMap<MemberName<'a>, Member>,
  name: MemberName<'a>,
  member: Member,
  path_text: &str,
) -> io::Result<()> {
  match entries.entry(name) {
    std::collections::btree_map::Entry::Vacant(slot) => {
      slot.insert(member);

      Ok(())
    }
    std::collections::btree_map::Entry::Occupied(_) => Err(io::Error::new(
      INVALID,
      format!("duplicate archive member {path_text:?}"),
    )),
  }
}

enum ModeMark {
  Special,
  Plain,
}

impl From<bool> for ModeMark {
  fn from(special: bool) -> Self {
    match special {
      true => Self::Special,
      false => Self::Plain,
    }
  }
}

enum Links {
  Present,
  Absent,
}

impl From<bool> for Links {
  fn from(present: bool) -> Self {
    match present {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

fn member_kind(record: &MemberRecord<'_>) -> io::Result<Member> {
  reject_special(record)?;
  let folder = record.field("Folder = ")?;
  let attributes = attribute_text(record)?;

  directory_or_file(record, folder, attributes.as_bytes())
}

fn attribute_text<'a>(record: &MemberRecord<'a>) -> io::Result<&'a str> {
  let mode_field = record.field("Attributes = ")?;

  Ok(mode_field.map_or("", std::convert::identity))
}

fn reject_special(record: &MemberRecord<'_>) -> io::Result<()> {
  let attributes = attribute_text(record)?;
  let symbolic = record.field("Symbolic Link = ")?;
  let hard = record.field("Hard Link = ")?;
  let stream = record.field("Alternate Stream = ")?;

  linked(attributes, symbolic, hard, stream)
}

fn linked(
  attributes: &str,
  symbolic: Option<&str>,
  hard: Option<&str>,
  stream: Option<&str>,
) -> io::Result<()> {
  let marked = attributes
    .split_ascii_whitespace()
    .any(|mode| mode.len() == 10 && mode.starts_with(['l', 'b', 'c', 'p', 's']));
  let links = Links::from(symbolic.is_some() || hard.is_some() || stream == Some("+"));

  match (ModeMark::from(marked), links) {
    (ModeMark::Special, _) | (ModeMark::Plain, Links::Present) => Err(io::Error::new(
      INVALID,
      "the archive contains a link, stream, or special file",
    )),
    (ModeMark::Plain, Links::Absent) => Ok(()),
  }
}

fn directory_or_file(
  record: &MemberRecord<'_>,
  folder: Option<&str>,
  attributes: &[u8],
) -> io::Result<Member> {
  let classified = folder_member(folder, attributes)?;

  match classified {
    Some(member) => Ok(member),
    None => file_member(record),
  }
}

fn folder_member(folder: Option<&str>, attributes: &[u8]) -> io::Result<Option<Member>> {
  match (folder, attributes) {
    (Some("+"), _) | (None, [b'D', ..]) => Ok(Some(Member::Directory)),
    (Some("-") | None, _) => Ok(None),
    (Some(_), _) => Err(io::Error::new(INVALID, "invalid archive folder marker")),
  }
}

fn file_member(record: &MemberRecord<'_>) -> io::Result<Member> {
  let size_field = record.field("Size = ")?;
  let size_text = size_field.ok_or_else(|| io::Error::new(INVALID, "an archive member has no size"))?;
  let size = size_text.parse::<u64>().map_err(|fault| io::Error::new(INVALID, fault))?;

  sized(size)
}

fn sized(size: u64) -> io::Result<Member> {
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
    let mut values = self.0.lines().flat_map(|line| line.strip_prefix(label));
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
  use console_core_arithmetic::WithinLimitsAdd;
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
    let oversized = format!("Path = file\nSize = {}", MEMBER_BYTES.within_limits_add(1));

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
