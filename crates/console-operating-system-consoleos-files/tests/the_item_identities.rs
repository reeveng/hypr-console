//! Run the public filesystem effects against a real versioned volume.

mod support;

use console_core_computer_concepts::{ByteCount, BytePosition};
use console_core_effect::{
  filesystem::{self, Access, Item, ItemKind, Opened, PlatformError},
  platform_logger::{FileFailure, FileLogger, FileOutcome, Record, Severity},
  portable::Effect,
};
use console_core_state_machine::identity::{Grant, User};
use console_operating_system_consoleos_files::versioned::{Client, Error, Permit, Volume};
use support::Disk;

fn fresh(namespace: u128) -> Result<(Volume<Disk>, Permit), PlatformError<Error>> {
  let volume = support::volume(namespace)
    .map_err(|source| PlatformError::from(("Volume", "format", source)))?;
  let file = volume
    .root()
    .map_err(|source| PlatformError::from(("Volume", "root", source)))?;
  Ok((
    volume,
    Permit {
      grant: Grant(1),
      file,
      access: Access::Edit,
    },
  ))
}

fn client<'a>(
  volume: &'a mut Volume<Disk>,
  permits: &'a [Permit],
) -> Result<Client<'a, Disk>, PlatformError<Error>> {
  volume
    .client(User(3), permits)
    .map_err(|source| PlatformError::from(("Volume", "client", source)))
}

fn open(permit: Permit, files: &mut Client<'_, Disk>) -> Result<Opened, PlatformError<Error>> {
  filesystem::open(permit.grant, permit.file, permit.access).run(files)
}

#[test]
fn selecting_a_grant_never_combines_edit_and_transfer_authority()
-> Result<(), PlatformError<Error>> {
  let (_volume, root) = fresh(11)?;
  let (_other_volume, other) = fresh(12)?;
  let granted = Some(root.grant);

  for (access, edit, transfer) in [
    (Access::Read, None, None),
    (Access::Edit, granted, None),
    (Access::Transfer, None, granted),
  ] {
    let permit = Permit { access, ..root };
    assert_eq!(permit.grant_for(root.file, Access::Read), Ok(granted));
    assert_eq!(permit.grant_for(root.file, Access::Edit), Ok(edit));
    assert_eq!(permit.grant_for(root.file, Access::Transfer), Ok(transfer));
    assert_eq!(permit.grant_for(other.file, access), Ok(None));
  }

  Ok(())
}

#[test]
fn moves_keep_identity_and_recreation_retires_it() -> Result<(), PlatformError<Error>> {
  let (mut volume, root) = fresh(11)?;
  let initial = [root];
  let mut creator = client(&mut volume, &initial)?;
  let home = open(root, &mut creator)?;
  let original = filesystem::create(home, "draft", ItemKind::File, b"one").run(&mut creator)?;
  let folder = filesystem::create(home, "folder", ItemKind::Directory, &[]).run(&mut creator)?;
  let source = Permit {
    grant: Grant(2),
    file: original.file,
    access: Access::Transfer,
  };
  let target = Permit {
    grant: Grant(3),
    file: folder.file,
    access: Access::Edit,
  };
  let permits = [root, source, target];
  let mut files = client(&mut volume, &permits)?;
  let draft = open(source, &mut files)?;
  let destination = open(target, &mut files)?;
  let item = Item {
    file: original.file,
    kind: ItemKind::File,
  };

  assert!(matches!(
    filesystem::rename(draft, "folder").run(&mut files),
    Err(PlatformError::SystemError {
      source: Error::NameTaken,
      ..
    })
  ));
  assert_eq!(filesystem::lookup(home, "draft").run(&mut files), Ok(item));
  filesystem::rename(draft, "ready").run(&mut files)?;
  assert_eq!(filesystem::lookup(home, "ready").run(&mut files), Ok(item));
  assert!(matches!(
    filesystem::lookup(home, "draft").run(&mut files),
    Err(PlatformError::SystemError {
      source: Error::NotFound,
      ..
    })
  ));
  filesystem::move_to(draft, destination, "final").run(&mut files)?;
  assert_eq!(
    filesystem::lookup(destination, "final").run(&mut files),
    Ok(item)
  );
  assert!(matches!(
    filesystem::lookup(home, "ready").run(&mut files),
    Err(PlatformError::SystemError {
      source: Error::NotFound,
      ..
    })
  ));
  assert_eq!(open(source, &mut files), Ok(draft));

  filesystem::remove(draft).run(&mut files)?;
  let replacement =
    filesystem::create(destination, "final", ItemKind::File, b"one").run(&mut files)?;
  assert_ne!(replacement.file, original.file);
  assert!(matches!(
    open(source, &mut files),
    Err(PlatformError::SystemError {
      source: Error::Deleted,
      ..
    })
  ));
  let current = filesystem::lookup(destination, "final").run(&mut files)?;
  assert_eq!(current.file, replacement.file);
  Ok(())
}

#[cfg(test)]
fn check_directory_restrictions(
  files: &mut Client<'_, Disk>,
  source: Opened,
  descendant: Opened,
) -> Result<(), console_core_state_machine::Never> {
  assert!(matches!(
    filesystem::move_to(source, descendant, "cycle").run(files),
    Err(PlatformError::SystemError {
      source: Error::Cycle,
      ..
    })
  ));
  assert!(matches!(
    filesystem::remove(source).run(files),
    Err(PlatformError::SystemError {
      source: Error::DirectoryNotEmpty,
      ..
    })
  ));
  Ok(())
}

#[test]
fn moves_keep_descendants_and_reject_cycles() -> Result<(), PlatformError<Error>> {
  let (mut volume, root) = fresh(12)?;
  let initial = [root];
  let mut creator = client(&mut volume, &initial)?;
  let home = open(root, &mut creator)?;
  let parent = filesystem::create(home, "inbox", ItemKind::Directory, &[]).run(&mut creator)?;
  let archive =
    filesystem::create(home, "archive", ItemKind::Directory, &[]).run(&mut creator)?;
  let edit = Permit {
    grant: Grant(2),
    file: parent.file,
    access: Access::Edit,
  };
  let building = [edit];
  let mut builder = client(&mut volume, &building)?;
  let inbox = open(edit, &mut builder)?;
  let nested = filesystem::create(inbox, "nested", ItemKind::Directory, &[]).run(&mut builder)?;
  let note = filesystem::create(inbox, "note", ItemKind::File, b"text").run(&mut builder)?;

  let transfer = Permit {
    grant: Grant(3),
    file: parent.file,
    access: Access::Transfer,
  };
  let child = Permit {
    grant: Grant(4),
    file: nested.file,
    access: Access::Edit,
  };
  let target = Permit {
    grant: Grant(5),
    file: archive.file,
    access: Access::Edit,
  };
  let moving = [root, transfer, child, target];
  let mut files = client(&mut volume, &moving)?;
  let source = open(transfer, &mut files)?;
  let descendant = open(child, &mut files)?;
  let destination = open(target, &mut files)?;
  let Ok(()) = check_directory_restrictions(&mut files, source, descendant);
  let directory = Item {
    file: parent.file,
    kind: ItemKind::Directory,
  };
  assert_eq!(
    filesystem::lookup(home, "inbox").run(&mut files),
    Ok(directory)
  );
  filesystem::move_to(source, destination, "saved").run(&mut files)?;
  assert_eq!(
    filesystem::lookup(destination, "saved").run(&mut files),
    Ok(directory)
  );
  assert_eq!(
    filesystem::lookup(home, "inbox").run(&mut files),
    Err(PlatformError::from((
      "FileSystem",
      "lookup",
      Error::NotFound
    )))
  );
  let saved = open(transfer, &mut files)?;
  assert_eq!(saved.version, parent);
  let folder = filesystem::lookup(saved, "nested").run(&mut files)?;
  let file = filesystem::lookup(saved, "note").run(&mut files)?;
  assert_eq!(folder.file, nested.file);
  assert_eq!(file.file, note.file);
  Ok(())
}

#[test]
fn transfer_cannot_remove_the_root_or_create_a_child() -> Result<(), PlatformError<Error>> {
  let (mut volume, root) = fresh(17)?;
  let transfer = Permit {
    access: Access::Transfer,
    ..root
  };
  let permits = [transfer];
  let mut files = client(&mut volume, &permits)?;
  let home = open(transfer, &mut files)?;
  assert_eq!(
    filesystem::remove(home).run(&mut files),
    Err(PlatformError::from(("FileSystem", "remove", Error::Root)))
  );
  assert_eq!(
    filesystem::create(home, "draft", ItemKind::File, b"one").run(&mut files),
    Err(PlatformError::from(("FileSystem", "create", Error::Denied)))
  );
  assert_eq!(
    filesystem::lookup(home, "draft").run(&mut files),
    Err(PlatformError::from((
      "FileSystem",
      "lookup",
      Error::NotFound
    )))
  );
  Ok(())
}

#[test]
fn duplicate_copies_the_bytes_into_a_distinct_identity() -> Result<(), PlatformError<Error>> {
  let (mut volume, root) = fresh(13)?;
  let initial = [root];
  let mut creator = client(&mut volume, &initial)?;
  let home = open(root, &mut creator)?;
  let original =
    filesystem::create(home, "original", ItemKind::File, b"same").run(&mut creator)?;
  let source = Permit {
    grant: Grant(2),
    file: original.file,
    access: Access::Read,
  };
  let copying = [root, source];
  let mut copier = client(&mut volume, &copying)?;
  let document = open(source, &mut copier)?;
  let copy = filesystem::duplicate(document, home, "copy").run(&mut copier)?;
  assert_ne!(copy.file, original.file);
  let target = Permit {
    grant: Grant(3),
    file: copy.file,
    access: Access::Read,
  };
  let reading = [source, target];
  let mut files = client(&mut volume, &reading)?;

  for permit in reading {
    let opened = open(permit, &mut files)?;
    let mut buffer = [0; 5];
    let count = filesystem::read(opened, BytePosition(0), &mut buffer).run(&mut files)?;
    assert_eq!(count, ByteCount(4));
    assert_eq!(&buffer, b"same\0");
  }

  Ok(())
}

#[test]
fn identical_local_ids_do_not_authorize_a_different_volume() -> Result<(), PlatformError<Error>> {
  let (mut volume, local) = fresh(14)?;
  let (_other, foreign) = fresh(15)?;
  assert_eq!(local.file.identity, foreign.file.identity);
  assert_ne!(local.file.namespace, foreign.file.namespace);
  let permits = [foreign];
  let mut files = client(&mut volume, &permits)?;
  assert!(matches!(
    open(foreign, &mut files),
    Err(PlatformError::SystemError {
      source: Error::WrongNamespace,
      ..
    })
  ));
  assert!(matches!(
    open(local, &mut files),
    Err(PlatformError::SystemError {
      source: Error::Denied,
      ..
    })
  ));
  Ok(())
}

#[test]
fn a_stale_logger_cannot_overwrite_newer_records() -> Result<(), PlatformError<Error>> {
  const READY: Record<'static> = Record {
    severity: Severity::Info,
    module: "worker",
    message: format_args!("ready"),
  };

  let (mut volume, root) = fresh(16)?;
  let initial = [root];
  let mut creator = client(&mut volume, &initial)?;
  let home = open(root, &mut creator)?;
  let log = filesystem::create(home, "service.log", ItemKind::File, &[]).run(&mut creator)?;
  let edit = Permit {
    grant: Grant(2),
    file: log.file,
    access: Access::Edit,
  };
  let writing = [edit];
  let mut files = client(&mut volume, &writing)?;
  let opened = open(edit, &mut files)?;
  let Ok(mut logger) = FileLogger::<64>::new(opened, Severity::Info);
  let Ok(mut stale) = FileLogger::<64>::new(opened, Severity::Info);

  for _ in 0..2 {
    let result = logger.record(READY).run(&mut files);
    let current = open(edit, &mut files)?;
    assert_eq!(result, Ok(FileOutcome::Appended(current.version)));
    assert_eq!(logger.version(), Ok(current.version));
  }

  assert!(matches!(
    stale.record(READY).run(&mut files),
    Err(FileFailure::Append(PlatformError::SystemError {
      source: Error::Stale,
      ..
    }))
  ));
  assert_eq!(stale.version(), Ok(log));
  let current = open(edit, &mut files)?;
  let mut buffer = [0; 39];
  let count = filesystem::read(current, BytePosition(0), &mut buffer).run(&mut files)?;
  assert_eq!(count, ByteCount(38));
  assert_eq!(&buffer, b"info worker: ready\ninfo worker: ready\n\0");
  Ok(())
}

#[test]
fn listing_uses_identity_order_and_never_returns_a_truncated_name()
-> Result<(), PlatformError<Error>> {
  let (mut volume, root) = fresh(21)?;
  let initial = [root];
  let mut creator = client(&mut volume, &initial)?;
  let home = open(root, &mut creator)?;
  let first = filesystem::create(home, "zéro", ItemKind::Directory, &[]).run(&mut creator)?;
  let second = filesystem::create(home, "a", ItemKind::File, b"a").run(&mut creator)?;
  let mut short = [7; 4];
  assert!(matches!(
    filesystem::next_child(home, None, &mut short).run(&mut creator),
    Err(PlatformError::SystemError {
      source: Error::NameBufferTooSmall { required: 5 },
      ..
    })
  ));
  assert_eq!(short, [7; 4]);
  let mut name = [0; 5];
  let found = filesystem::next_child(home, None, &mut name).run(&mut creator)?;
  assert_eq!(
    found,
    Some(filesystem::DirectoryEntry {
      item: Item {
        file: first.file,
        kind: ItemKind::Directory
      },
      name: "zéro"
    })
  );
  let transfer = Permit {
    grant: Grant(2),
    file: first.file,
    access: Access::Transfer,
  };
  let rights = [root, transfer];
  let mut files = client(&mut volume, &rights)?;
  let folder = open(transfer, &mut files)?;
  filesystem::remove(folder).run(&mut files)?;
  let next = filesystem::next_child(home, Some(first.file), &mut name).run(&mut files)?;
  assert_eq!(
    next,
    Some(filesystem::DirectoryEntry {
      item: Item {
        file: second.file,
        kind: ItemKind::File
      },
      name: "a"
    })
  );
  assert_eq!(
    filesystem::next_child(home, Some(second.file), &mut name).run(&mut files),
    Ok(None)
  );
  Ok(())
}
