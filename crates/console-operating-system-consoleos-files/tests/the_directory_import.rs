mod support;

use console_core_computer_concepts::BytePosition;
use console_core_effect::{
  filesystem::{self, Access, File, ItemKind, PlatformError},
  portable::Effect,
};
use console_core_number_conversion::checked_index;
use console_core_state_machine::{
  Never,
  identity::{Grant, User},
};
use console_operating_system_consoleos_files::{
  Configuration,
  directory::{Directory, Folder},
  versioned::{
    Error, Permit, Volume,
    import::{Failure, directory},
  },
};
use support::{BLOCKS, Disk};

const OWNER: User = User(9);
const NAMESPACE: u128 = 451;
const ARCHIVE: &[u8; 80] =
  b"!<arch>\ncaf\xc3\xa9.txt/      0           0     0     100644  12        \x60\nHello world!";

fn compact() -> Result<Directory, Failure> {
  let mut file = Configuration::open(Disk::default())?;
  let mut legacy = Directory::open(&mut file)?;
  legacy.add_child(Folder::Home, "download.a", ARCHIVE)?;
  legacy.add_child(Folder::Home, "café.txt", b"Hello world!")?;
  legacy.add_child(Folder::Work, "café.txt", b"Hello world!")?;
  legacy.write(&mut file)?;
  let reopened = Directory::open(&mut file)?;
  Ok(reopened)
}

fn permit(file: File, access: Access) -> Result<[Permit; 1], Never> {
  Ok([Permit {
    grant: Grant(1),
    file,
    access,
  }])
}

fn lookup(volume: &mut Volume<Disk>, parent: File, name: &str) -> Result<File, Failure> {
  let Ok(permits) = permit(parent, Access::Read);
  let mut files = volume.client(OWNER, &permits)?;
  let opened = filesystem::open(Grant(1), parent, Access::Read).run(&mut files)?;
  let found = filesystem::lookup(opened, name).run(&mut files)?;
  Ok(found.file)
}

#[cfg(test)]
fn check_bytes(volume: &mut Volume<Disk>, file: File, expected: &[u8]) -> Result<(), Failure> {
  let Ok(permits) = permit(file, Access::Read);
  let mut files = volume.client(OWNER, &permits)?;
  let opened = filesystem::open(Grant(1), file, Access::Read).run(&mut files)?;
  let mut bytes = [0; 82];
  let count = filesystem::read(opened, BytePosition(0), &mut bytes).run(&mut files)?;
  let length = checked_index(count.0).map_err(|_| Error::OutOfRange)?;
  assert_eq!(bytes.get(..length), Some(expected));
  Ok(())
}

#[test]
fn import_reports_distinct_ids_and_retries_without_writes() -> Result<(), Failure> {
  let source = compact()?;
  let mut volume = support::volume(NAMESPACE)?;
  let report = directory(OWNER, &source).run(&mut volume)?;
  let root = volume.root()?;
  assert_eq!(lookup(&mut volume, root, "home"), Ok(report.home));
  assert_eq!(lookup(&mut volume, root, "work"), Ok(report.work));
  assert_ne!(report.home, report.work);

  let (archive, original, copy) = match report.files {
    [Some(archive), Some(original), Some(copy), None] => (archive, original, copy),
    [None, ..] | [_, None, ..] | [_, _, None, _] | [_, _, _, Some(_)] => {
      return Err(Failure::Volume(Error::Corrupt));
    }
  };

  assert_eq!(archive.path, "home/download.a");
  assert_eq!(original.path, "home/café.txt");
  assert_eq!(copy.path, "work/café.txt");
  assert_ne!(original.file, copy.file);

  for (parent, name, entry) in [
    (report.home, "download.a", archive),
    (report.home, "café.txt", original),
    (report.work, "café.txt", copy),
  ] {
    assert_eq!(lookup(&mut volume, parent, name), Ok(entry.file));
    let expected = source.read(entry.path)?;
    check_bytes(&mut volume, entry.file, expected)?;
  }

  let Ok(mut disk) = volume.into_device();
  const MOUNT_FLUSHES: u32 = 1;
  disk.lose_reply = Some(MOUNT_FLUSHES);
  let mut recovered = Volume::open(disk, NAMESPACE, BLOCKS)?;
  let repeated = directory(OWNER, &source).run(&mut recovered)?;
  assert_eq!(repeated, report);
  let Ok(device) = recovered.into_device();
  assert_eq!(device.lose_reply, Some(0));
  Ok(())
}

#[test]
fn recovery_reuses_a_committed_file_after_a_lost_reply() -> Result<(), Failure> {
  let source = compact()?;
  let initial = support::volume(NAMESPACE)?;
  let Ok(mut disk) = initial.into_device();
  const FLUSHES_BEFORE_FIRST_FILE_COMMIT: u32 = 6;
  disk.lose_reply = Some(FLUSHES_BEFORE_FIRST_FILE_COMMIT);
  let mut volume = Volume::open(disk, NAMESPACE, BLOCKS)?;
  assert!(matches!(
    directory(OWNER, &source).run(&mut volume),
    Err(Failure::Request(PlatformError::SystemError {
      source: Error::Uncertain,
      ..
    }))
  ));
  let Ok(mut interrupted) = volume.into_device();
  interrupted.pending.clone_from(&interrupted.durable);
  let mut recovered = Volume::open(interrupted, NAMESPACE, BLOCKS)?;
  let root = recovered.root()?;
  let home = lookup(&mut recovered, root, "home")?;
  let first = lookup(&mut recovered, home, "download.a")?;
  let report = directory(OWNER, &source).run(&mut recovered)?;
  assert_eq!(home, report.home);
  assert_eq!(lookup(&mut recovered, home, "download.a"), Ok(first));
  let copy = lookup(&mut recovered, report.work, "café.txt")?;
  check_bytes(&mut recovered, copy, b"Hello world!")?;
  assert_eq!(source.read("home/download.a"), Ok(ARCHIVE.as_slice()));
  Ok(())
}

fn create(
  volume: &mut Volume<Disk>,
  parent: File,
  name: &str,
  kind: ItemKind,
  data: &[u8],
) -> Result<File, Failure> {
  let Ok(permits) = permit(parent, Access::Edit);
  let mut files = volume.client(OWNER, &permits)?;
  let opened = filesystem::open(Grant(1), parent, Access::Edit).run(&mut files)?;
  let version = filesystem::create(opened, name, kind, data).run(&mut files)?;
  Ok(version.file)
}

#[test]
fn a_prefix_match_or_a_directory_in_place_of_a_file_is_a_conflict() -> Result<(), Failure> {
  let source = compact()?;
  let mut longer = [1; 81];
  let prefix = longer.first_chunk_mut::<80>().ok_or(Error::OutOfRange)?;
  *prefix = *ARCHIVE;

  for (kind, bytes) in [
    (ItemKind::File, longer.as_slice()),
    (ItemKind::File, &[0; 80]),
    (ItemKind::Directory, &[]),
  ] {
    let mut volume = support::volume(NAMESPACE)?;
    let root = volume.root()?;
    let home = create(&mut volume, root, "home", ItemKind::Directory, &[])?;
    let existing = create(&mut volume, home, "download.a", kind, bytes)?;
    assert_eq!(
      directory(OWNER, &source).run(&mut volume),
      Err(Failure::Conflict(existing))
    );
    assert_eq!(lookup(&mut volume, home, "download.a"), Ok(existing));

    match kind {
      ItemKind::File => check_bytes(&mut volume, existing, bytes)?,
      ItemKind::Directory => {}
    }
  }

  assert_eq!(source.read("home/download.a"), Ok(ARCHIVE.as_slice()));
  Ok(())
}

#[test]
fn a_nonportable_name_is_refused_before_any_destination_change() -> Result<(), Failure> {
  let mut invalid = compact()?;
  invalid.add_child(Folder::Work, "not:portable", b"Hello world!")?;
  let mut volume = support::volume(NAMESPACE)?;
  assert_eq!(
    directory(OWNER, &invalid).run(&mut volume),
    Err(Failure::InvalidName)
  );
  let root = volume.root()?;
  assert!(matches!(
    lookup(&mut volume, root, "home"),
    Err(Failure::Request(PlatformError::SystemError {
      source: Error::NotFound,
      ..
    }))
  ));
  Ok(())
}
