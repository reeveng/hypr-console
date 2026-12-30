mod support;

use console_core_computer_concepts::{ByteCount, BytePosition};
use console_core_effect::{
  filesystem::{self, Access, ItemKind, Opened, PlatformError, SystemError, Version},
  portable::Effect,
};
use console_core_state_machine::identity::{Grant, Operation, User};
use console_operating_system_consoleos_files::versioned::{Error, Permit, Volume};
use support::{BLOCKS, Disk};

const OWNER: User = User(11);
const NAMESPACE: u128 = 700;
const SAVE: Operation = Operation(12);
type Failure = PlatformError<Error>;

fn setup<T>(result: Result<T, Error>) -> Result<T, Failure> {
  result.map_err(|error| PlatformError::from(("Volume", "setup", error)))
}

fn initial() -> Result<(Volume<Disk>, Permit, Opened), Failure> {
  let mut volume = setup(support::volume(NAMESPACE))?;
  let root = setup(volume.root())?;
  let permit = Permit {
    file: root,
    access: Access::Edit,
    grant: Grant(1),
  };
  let rights = [permit];
  let mut files = setup(volume.client(OWNER, &rights))?;
  let home = filesystem::open(permit.grant, root, Access::Edit).run(&mut files)?;
  let version = filesystem::create(home, "letter", ItemKind::File, b"draft").run(&mut files)?;
  let grant = Grant(2);
  let edit = Permit {
    file: version.file,
    grant,
    access: Access::Edit,
  };
  Ok((volume, edit, Opened { grant, version }))
}

fn restart(volume: Volume<Disk>) -> Result<Volume<Disk>, Failure> {
  let Ok(mut disk) = volume.into_device();
  disk.pending.clone_from(&disk.durable);
  setup(Volume::open(disk, NAMESPACE, BLOCKS))
}

#[test]
fn the_receipt_and_content_survive_the_same_commit() -> Result<(), Failure> {
  let (original, edit, draft) = initial()?;
  let Ok(disk) = original.into_device();
  let rights = [edit];

  const DATA_FLUSH: u32 = 1;
  const COMMIT_FLUSH: u32 = 2;

  for fail_after in [DATA_FLUSH, COMMIT_FLUSH] {
    let mut device = disk.clone();
    device.lose_reply = Some(fail_after);
    let mut volume = setup(Volume::open(device, NAMESPACE, BLOCKS))?;
    let mut writer = setup(volume.client(OWNER, &rights))?;
    let payload = [42; 1300];
    assert!(matches!(
      filesystem::save(SAVE, draft, &payload).run(&mut writer),
      Err(PlatformError::SystemError {
        source: Error::Uncertain,
        ..
      })
    ));
    assert!(matches!(
      filesystem::receipt(draft, SAVE).run(&mut writer),
      Err(PlatformError::SystemError {
        source: Error::Uncertain,
        ..
      })
    ));
    let mut recovered = restart(volume)?;
    let mut files = setup(recovered.client(OWNER, &rights))?;
    let receipt = filesystem::receipt(draft, SAVE).run(&mut files)?;
    let current = filesystem::open(edit.grant, edit.file, Access::Read).run(&mut files)?;

    match receipt {
      None => {
        assert_eq!(fail_after, DATA_FLUSH);
        assert_eq!(current, draft);
      }
      Some(version) => {
        assert_eq!(fail_after, COMMIT_FLUSH);
        assert_eq!(current.version, version);
        assert_ne!(version, draft.version);
      }
    }

    let published = filesystem::save(SAVE, draft, &payload).run(&mut files)?;
    assert_eq!(
      filesystem::receipt(draft, SAVE).run(&mut files),
      Ok(Some(published))
    );
    assert_eq!(
      filesystem::save(SAVE, draft, &payload).run(&mut files),
      Ok(published)
    );
    assert!(matches!(
      filesystem::save(SAVE, draft, b"different").run(&mut files),
      Err(PlatformError::SystemError {
        source: Error::ReceiptMismatch,
        ..
      })
    ));
    check_versions(recovered, edit, draft, published)?;
  }

  Ok(())
}

#[cfg(test)]
fn check_versions(
  volume: Volume<Disk>,
  edit: Permit,
  draft: Opened,
  published: Version,
) -> Result<(), Failure> {
  let mut recovered = restart(volume)?;
  let rights = [edit];
  let mut files = setup(recovered.client(OWNER, &rights))?;
  let current = filesystem::open(edit.grant, edit.file, Access::Read).run(&mut files)?;
  assert_eq!(current.version, published);
  assert_eq!(current.version.file, draft.version.file);
  let mut tail = [0; 5];
  let count = filesystem::read(current, BytePosition(1298), &mut tail).run(&mut files)?;
  assert_eq!(count, ByteCount(2));
  assert_eq!(tail, [42, 42, 0, 0, 0]);
  assert_eq!(
    filesystem::read(draft, BytePosition(0), &mut tail).run(&mut files),
    Ok(ByteCount(5))
  );
  assert_eq!(&tail, b"draft");
  assert!(matches!(
    filesystem::save(Operation(44), draft, b"stale").run(&mut files),
    Err(PlatformError::SystemError {
      source: Error::Stale,
      ..
    })
  ));
  assert_eq!(
    filesystem::receipt(draft, SAVE).run(&mut files),
    Ok(Some(published))
  );
  let mut other = setup(recovered.client(User(77), &rights))?;
  assert_eq!(filesystem::receipt(draft, SAVE).run(&mut other), Ok(None));
  Ok(())
}

#[test]
fn ids_and_retirements_survive_a_restart() -> Result<(), Failure> {
  let (volume, edit, draft) = initial()?;
  let root = setup(volume.root())?;
  let create = Permit {
    file: root,
    grant: Grant(1),
    access: Access::Edit,
  };
  let transfer = Permit {
    access: Access::Transfer,
    ..edit
  };
  let rights = [create, transfer];
  let mut original = restart(volume)?;
  let mut renamer = setup(original.client(OWNER, &rights))?;
  let folder = filesystem::open(create.grant, root, Access::Edit).run(&mut renamer)?;
  let before = filesystem::lookup(folder, "letter").run(&mut renamer)?;
  assert_eq!(before.file, draft.version.file);
  filesystem::rename(draft, "moved").run(&mut renamer)?;
  let mut renamed = restart(original)?;
  let mut remover = setup(renamed.client(OWNER, &rights))?;
  assert_eq!(
    filesystem::lookup(folder, "moved").run(&mut remover),
    Ok(before)
  );
  filesystem::remove(draft).run(&mut remover)?;
  let mut recovered = restart(renamed)?;
  let mut files = setup(recovered.client(OWNER, &rights))?;
  let replacement =
    filesystem::create(folder, "moved", ItemKind::Directory, &[]).run(&mut files)?;
  assert_ne!(replacement.file, root);
  assert_ne!(replacement.file, before.file);
  assert!(matches!(
    filesystem::open(edit.grant, before.file, Access::Read).run(&mut files),
    Err(PlatformError::SystemError {
      source: Error::Deleted,
      ..
    })
  ));
  assert!(matches!(
    filesystem::open(edit.grant, replacement.file, Access::Read).run(&mut files),
    Err(PlatformError::SystemError {
      source: Error::Denied,
      ..
    })
  ));
  Ok(())
}

#[test]
fn revocation_and_cancellation_leave_no_receipt_or_observable_bytes() -> Result<(), Failure> {
  let (mut volume, edit, draft) = initial()?;
  drop(filesystem::save::<
    console_operating_system_consoleos_files::versioned::Client<'_, Disk>,
  >(SAVE, draft, b"dropped"));
  let deferred = filesystem::save(SAVE, draft, b"forbidden");
  let mut revoked = setup(volume.client(OWNER, &[]))?;
  assert!(matches!(
    deferred.run(&mut revoked),
    Err(PlatformError::SystemError {
      source: Error::Denied,
      kind: SystemError::PermissionDenied,
      ..
    })
  ));
  let mut bytes = [9; 5];
  assert!(matches!(
    filesystem::read(draft, BytePosition(0), &mut bytes).run(&mut revoked),
    Err(PlatformError::SystemError {
      source: Error::Denied,
      ..
    })
  ));
  assert_eq!(bytes, [9; 5]);
  let read_only = [Permit {
    access: Access::Read,
    ..edit
  }];
  let mut reader = setup(volume.client(OWNER, &read_only))?;
  assert!(matches!(
    filesystem::save(SAVE, draft, b"unauthorized").run(&mut reader),
    Err(PlatformError::SystemError {
      source: Error::Denied,
      ..
    })
  ));
  let mut recovered = restart(volume)?;
  let rights = [edit];
  let mut files = setup(recovered.client(OWNER, &rights))?;
  assert_eq!(filesystem::receipt(draft, SAVE).run(&mut files), Ok(None));
  assert_eq!(
    filesystem::open(edit.grant, edit.file, Access::Read).run(&mut files),
    Ok(draft)
  );
  Ok(())
}

#[test]
fn storage_exhaustion_cannot_publish_half_an_edit() -> Result<(), Failure> {
  let (mut volume, edit, draft) = initial()?;
  let rights = [edit];
  let mut files = setup(volume.client(OWNER, &rights))?;
  let huge = vec![3; 65536];
  assert!(matches!(
    filesystem::save(SAVE, draft, &huge).run(&mut files),
    Err(PlatformError::SystemError {
      source: Error::Full,
      kind: SystemError::StorageFull,
      ..
    })
  ));
  assert_eq!(filesystem::receipt(draft, SAVE).run(&mut files), Ok(None));
  let saved = filesystem::save(SAVE, draft, b"fits").run(&mut files)?;
  let mut recovered = restart(volume)?;
  let mut reader = setup(recovered.client(OWNER, &rights))?;
  assert_eq!(
    filesystem::receipt(draft, SAVE).run(&mut reader),
    Ok(Some(saved))
  );
  Ok(())
}

#[test]
fn only_a_matching_intact_volume_can_reopen() -> Result<(), Failure> {
  assert!(matches!(
    Volume::open(Disk::default(), NAMESPACE, BLOCKS),
    Err(Error::Unformatted)
  ));
  let (volume, _, _) = initial()?;
  let Ok(mut disk) = volume.into_device();
  assert!(matches!(
    Volume::format(disk.clone(), NAMESPACE, BLOCKS),
    Err(Error::AlreadyFormatted)
  ));
  assert!(matches!(
    Volume::open(disk.clone(), 88, BLOCKS),
    Err(Error::WrongNamespace)
  ));
  assert!(matches!(
    Volume::open(disk.clone(), NAMESPACE, 64),
    Err(Error::Corrupt)
  ));
  let payload = disk
    .pending
    .get_mut(3)
    .ok_or_else(|| Failure::from(("Volume", "damage", Error::OutOfRange)))?;
  payload.fill(0);
  assert!(matches!(
    Volume::open(disk, NAMESPACE, BLOCKS),
    Err(Error::Corrupt)
  ));
  Ok(())
}

#[test]
fn the_editor_checks_an_uncertain_save_before_confirming_it() -> Result<(), Failure> {
  use console_core_effect::portable::SingleEffectMachine;
  use console_operating_system_consoleos_files::versioned::{dispatch, prepare_edit};
  use console_program_contract::save::{Action, Event, Notice, Save, State};

  let (original, edit, draft) = initial()?;
  let Ok(mut disk) = original.into_device();
  disk.lose_reply = Some(2);
  let mut volume = setup(Volume::open(disk, NAMESPACE, BLOCKS))?;
  let rights = [edit];
  let mut files = setup(volume.client(OWNER, &rights))?;
  let Ok(initial) = Save::initialize(&draft.version, None);
  let planned = setup(prepare_edit(SAVE, draft.version, b"final"))?;
  let Ok(pending) = Save::handle(initial.state, Event::Save(planned));
  let commit = setup(pending.effect.ok_or(Error::Corrupt))?;
  assert_eq!(commit, Action::Commit(planned));
  assert!(matches!(
    dispatch(draft, commit, b"changed").run(&mut files),
    Err(PlatformError::SystemError {
      source: Error::ReceiptMismatch,
      ..
    })
  ));
  let lost = dispatch(draft, commit, b"final").run(&mut files)?;
  assert_eq!(lost, Event::Lost(SAVE));
  let Ok(checking) = Save::handle(pending.state, lost);
  let lookup = setup(checking.effect.ok_or(Error::Corrupt))?;
  assert_eq!(lookup, Action::Lookup(SAVE));
  let mut recovered = restart(volume)?;
  let mut reader = setup(recovered.client(OWNER, &rights))?;
  let found = dispatch(draft, lookup, &[]).run(&mut reader)?;
  let Ok(settled) = Save::handle(checking.state, found);
  let head = Version {
    file: draft.version.file,
    revision: planned.revision,
  };
  assert_eq!(
    settled.state,
    State::Open {
      head,
      notice: Notice::Saved(head)
    }
  );
  assert_eq!(settled.effect, None);
  Ok(())
}

#[test]
fn mounting_a_volume_acquires_the_grant_only_when_run() -> Result<(), Error> {
  use console_core_effect::portable::Layer;
  use console_operating_system_consoleos_files::versioned::{Mount, layer};
  let acquire = |disk: &mut Option<Disk>| disk.take().ok_or(Error::Unavailable);
  let mut grant = Some(Disk::default());
  drop(layer(Mount::Initialize, NAMESPACE, BLOCKS, acquire));
  let volume = layer(Mount::Initialize, NAMESPACE, BLOCKS, acquire);
  let root = volume
    .provide(|files: &mut Volume<Disk>| files.root())
    .run(&mut grant)?;
  assert_eq!(root.namespace, NAMESPACE);
  assert!(matches!(grant, None));
  Ok(())
}

#[test]
fn measuring_an_opened_revision_rechecks_read_authority() -> Result<(), Failure> {
  let (mut volume, edit, draft) = initial()?;
  let rights = [edit];
  let mut files = setup(volume.client(OWNER, &rights))?;
  let version = filesystem::save(SAVE, draft, b"replaced").run(&mut files)?;
  let current = Opened {
    grant: edit.grant,
    version,
  };
  assert_eq!(filesystem::length(draft).run(&mut files), Ok(ByteCount(5)));
  assert_eq!(
    filesystem::length(current).run(&mut files),
    Ok(ByteCount(8))
  );
  let mut revoked = setup(volume.client(OWNER, &[]))?;

  for opened in [draft, current] {
    assert!(matches!(
      filesystem::length(opened).run(&mut revoked),
      Err(PlatformError::SystemError {
        source: Error::Denied,
        ..
      })
    ));
  }

  Ok(())
}
