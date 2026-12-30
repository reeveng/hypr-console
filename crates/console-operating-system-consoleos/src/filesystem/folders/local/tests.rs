use super::*;
use console_core_number_conversion::checked_index;
use console_program_contract::services::storage::{
  Block, BlockReading, BlockSynchronization, BlockWriting,
};

const OWNER: User = User(11);
const ARCHIVE: &[u8; 80] =
  b"!<arch>\ncaf\xc3\xa9.txt/      0           0     0     100644  12        \x60\nHello world!";

struct Disk([[u8; 512]; 32]);

impl BlockReading for Disk {
  type Error = Error;

  fn read_blocks(&mut self, Block(number): Block, into: &mut [u8]) -> Result<(), Error> {
    let index = checked_index(number).map_err(|_| Error::OutOfRange)?;
    let source = self.0.get(index).ok_or(Error::OutOfRange)?;
    let target: &mut [u8; 512] = into.try_into().map_err(|_| Error::InvalidGeometry)?;
    *target = *source;
    Ok(())
  }
}

impl BlockWriting for Disk {
  type Error = Error;

  fn write_blocks(&mut self, Block(number): Block, bytes: &[u8]) -> Result<(), Error> {
    let index = checked_index(number).map_err(|_| Error::OutOfRange)?;
    let target = self.0.get_mut(index).ok_or(Error::OutOfRange)?;
    let block = bytes.try_into().map_err(|_| Error::InvalidGeometry)?;
    *target = block;
    Ok(())
  }
}

impl BlockSynchronization for Disk {
  type Error = Error;

  fn flush(&mut self) -> Result<(), Error> {
    Ok(())
  }
}

fn create(
  volume: &mut Volume<Disk>,
  parent: File,
  name: &str,
  kind: ItemKind,
  bytes: &[u8],
) -> Result<File, Failure<Error>> {
  let rights = [Permit {
    grant: Grant(1),
    file: parent,
    access: Access::Edit,
  }];
  let mut files = volume.client(OWNER, &rights)?;
  let opened = filesystem::open(Grant(1), parent, Access::Edit).run(&mut files)?;
  let version = filesystem::create(opened, name, kind, bytes).run(&mut files)?;
  Ok(version.file)
}

fn folders(namespace: u128) -> Result<(Volume<Disk>, File, File), Failure<Error>> {
  let mut volume = Volume::format(Disk([[0; 512]; 32]), namespace, 32)?;
  let root = volume.root()?;
  let home = create(&mut volume, root, "home", ItemKind::Directory, &[])?;
  let work = create(&mut volume, root, "work", ItemKind::Directory, &[])?;
  Ok((volume, home, work))
}

#[test]
fn grants_are_fresh_after_mutations_and_do_not_cross_volumes() -> Result<(), Failure<Error>> {
  let (mut first, _, _) = folders(1)?;
  let (mut second, _, _) = folders(2)?;
  let mut active = local(&mut first, OWNER)?;
  directory::stage(Update::Download(ARCHIVE)).run(&mut active)?;
  directory::stage(Update::Extract).run(&mut active)?;
  directory::stage(Update::Move(directory::EXTRACTED, "work/text")).run(&mut active)?;
  directory::stage(Update::Copy("work/text", "home/copy")).run(&mut active)?;
  directory::stage(Update::Delete("work/text")).run(&mut active)?;
  let mut refreshed = local(&mut first, OWNER)?;
  let saved = directory::read().run(&mut refreshed)?;
  assert_eq!(saved.read("home/copy"), Ok(b"Hello world!".as_slice()));
  assert_eq!(
    saved.read("work/text"),
    Err(configuration::Error::Unavailable)
  );
  let mut other = local(&mut second, OWNER)?;
  let unchanged = directory::read().run(&mut other)?;
  let Ok(mut entries) = unchanged.entries();
  assert!(entries.next().is_none());
  Ok(())
}

#[test]
fn only_the_move_source_and_destination_receive_mutation_rights() -> Result<(), Failure<Error>> {
  let (mut volume, home, work) = folders(3)?;
  let source = create(&mut volume, home, "a", ItemKind::File, b"source")?;
  let other = create(&mut volume, work, "a", ItemKind::File, b"other")?;
  let root = volume.root()?;
  let _private = create(&mut volume, root, "private", ItemKind::File, b"secret")?;
  let mut active = local(&mut volume, OWNER)?;
  let change = Update::Move("home/a", "work/b");
  active.with_turn(Some(change), |turn| {
    assert_eq!(turn.permits.len(), 4);

    for (file, access) in [
      (home, Access::Read),
      (work, Access::Edit),
      (source, Access::Transfer),
      (other, Access::Read),
    ] {
      let found = turn
        .permits
        .iter()
        .find_map(|entry| ((entry.file, entry.access) == (file, access)).then_some(entry.grant));
      assert!(found.is_some());
    }

    Ok(())
  })?;
  directory::stage(change).run(&mut active)?;
  active.with_turn(None, |turn| {
    for permit in turn.permits {
      assert_eq!(permit.access, Access::Read);
    }

    let moved = turn.source("work/b", Access::Read)?;
    assert_eq!(moved.version.file, source);
    Ok(())
  })
}

#[test]
fn a_fifth_file_prevents_mutation_of_the_projected_directory() -> Result<(), Failure<Error>> {
  let (mut volume, home, work) = folders(4)?;

  for name in ["one", "two", "three", "four"] {
    let _file = create(&mut volume, home, name, ItemKind::File, b"data")?;
  }

  let _extra = create(&mut volume, work, "five", ItemKind::File, b"extra")?;
  let mut active = local(&mut volume, OWNER)?;
  assert_eq!(
    directory::stage(Update::Delete("home/one")).run(&mut active),
    Err(Failure::Directory(configuration::Error::Full))
  );
  assert!(matches!(
    directory::read().run(&mut active),
    Err(Failure::Directory(configuration::Error::Full))
  ));
  Ok(())
}

#[test]
fn missing_or_malformed_folders_fail_before_any_stage() -> Result<(), Failure<Error>> {
  let mut volume = Volume::format(Disk([[0; 512]; 32]), 5, 32)?;
  assert!(matches!(
    local(&mut volume, OWNER),
    Err(Failure::Request(PlatformError::SystemError {
      source: Error::NotFound,
      ..
    }))
  ));
  let root = volume.root()?;
  let _wrong = create(&mut volume, root, "home", ItemKind::File, b"wrong")?;
  assert!(matches!(
    local(&mut volume, OWNER),
    Err(Failure::Request(PlatformError::SystemError {
      source: Error::NotDirectory,
      ..
    }))
  ));
  let (mut nested_volume, home, _) = folders(6)?;
  let nested = create(&mut nested_volume, home, "nested", ItemKind::Directory, &[])?;
  let mut view = local(&mut nested_volume, OWNER)?;
  assert_eq!(
    directory::stage(Update::Download(ARCHIVE)).run(&mut view),
    Err(Failure::NestedDirectory(nested))
  );
  Ok(())
}

#[test]
fn the_projection_reserves_space_but_the_volume_decides_collisions() -> Result<(), Failure<Error>>
{
  let (mut volume, home, _) = folders(7)?;
  let _first = create(&mut volume, home, "été", ItemKind::File, b"\0a")?;
  let mut active = local(&mut volume, OWNER)?;
  let source = "home/été";

  for name in ["work/a", "work/b", "work/c"] {
    directory::stage(Update::Copy(source, name)).run(&mut active)?;
  }

  assert_eq!(
    directory::stage(Update::Copy(source, "work/d")).run(&mut active),
    Err(Failure::Directory(configuration::Error::Full))
  );
  assert!(matches!(
    directory::stage(Update::Move(source, "work/b")).run(&mut active),
    Err(Failure::Request(PlatformError::SystemError {
      source: Error::NameTaken,
      ..
    }))
  ));
  directory::stage(Update::Move(source, "work/d")).run(&mut active)?;
  let moved = directory::read().run(&mut active)?;
  assert_eq!(moved.read(source), Err(configuration::Error::Unavailable));
  assert_eq!(moved.read("work/d"), Ok(b"\0a".as_slice()));
  directory::stage(Update::Delete("work/d")).run(&mut active)?;
  let deleted = directory::read().run(&mut active)?;
  assert_eq!(
    deleted.read("work/d"),
    Err(configuration::Error::Unavailable)
  );
  Ok(())
}

#[test]
fn invalid_destinations_preserve_the_source() -> Result<(), Failure<Error>> {
  let (mut volume, home, _) = folders(8)?;
  let _first = create(&mut volume, home, "été", ItemKind::File, b"\0a")?;
  let mut active = local(&mut volume, OWNER)?;
  let source = "home/été";

  for name in [
    "work/..",
    "home/a/b",
    "/root",
    "home/.",
    "work/",
    "home/a\0b",
    "home/a\nb",
  ] {
    assert_eq!(
      directory::stage(Update::Move(source, name)).run(&mut active),
      Err(Failure::Directory(configuration::Error::InvalidData))
    );
  }

  assert_eq!(
    directory::stage(Update::Move(source, "work/12345678901234567890é")).run(&mut active),
    Err(Failure::Directory(configuration::Error::Full))
  );
  let unchanged = directory::read().run(&mut active)?;
  assert_eq!(unchanged.read(source), Ok(b"\0a".as_slice()));
  directory::stage(Update::Move(source, "work/1234567890123456789é")).run(&mut active)?;
  let moved = directory::read().run(&mut active)?;
  assert_eq!(
    moved.read("work/1234567890123456789é"),
    Ok(b"\0a".as_slice())
  );
  Ok(())
}

#[test]
fn an_oversized_sibling_refuses_the_edit_before_any_write() -> Result<(), Failure<Error>> {
  let (mut volume, home, work) = folders(9)?;
  let _first = create(&mut volume, home, "a", ItemKind::File, b"small")?;
  let _other = create(&mut volume, work, "b", ItemKind::File, &[0; 81])?;
  let (_device, mut writer) = volume.into_staged()?;
  let result = writer.access(|staged: &mut Volume<versioned::staged::Batch>| {
    let mut active = local(staged, OWNER)?;
    directory::stage(Update::Delete("home/a")).run(&mut active)
  });
  assert_eq!(result, Err(Failure::Directory(configuration::Error::Full)));
  let pending = writer.pending()?;
  assert!(pending.is_none());
  Ok(())
}

#[test]
fn deferred_extraction_uses_only_a_verified_archive_at_submission() -> Result<(), Failure<Error>>
{
  let (mut volume, _, _) = folders(10)?;
  let mut active = local(&mut volume, OWNER)?;
  let listing = directory::read();
  let extraction = directory::stage(Update::Extract);
  let mut damaged = *ARCHIVE;
  let last = damaged
    .last_mut()
    .ok_or(configuration::Error::InvalidData)?;
  *last ^= 1;
  assert_eq!(
    directory::stage(Update::Download(&damaged)).run(&mut active),
    Err(Failure::Directory(configuration::Error::InvalidData))
  );
  assert!(matches!(
    directory::stage(Update::Extract).run(&mut active),
    Err(Failure::Request(PlatformError::SystemError {
      source: Error::NotFound,
      ..
    }))
  ));
  directory::stage(Update::Download(ARCHIVE)).run(&mut active)?;
  let snapshot = listing.run(&mut active)?;
  assert_eq!(snapshot.read(directory::ARCHIVE), Ok(ARCHIVE.as_slice()));
  extraction.run(&mut active)?;
  let extracted = directory::read().run(&mut active)?;
  assert_eq!(
    extracted.read(directory::EXTRACTED),
    Ok(b"Hello world!".as_slice())
  );
  assert_eq!(
    snapshot.read(directory::EXTRACTED),
    Err(configuration::Error::Unavailable)
  );
  Ok(())
}
