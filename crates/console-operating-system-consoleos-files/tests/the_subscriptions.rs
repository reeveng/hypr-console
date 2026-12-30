//! An observer carries only the cursor it has acknowledged across service turns.

#[doc = "Uses no services."]
mod support;

use console_core_effect::filesystem::{
  Access, FileNaming, FileOpening, FileWriting, ItemCreating, ItemKind, ItemMoving, ItemRemoving,
  Opened,
};
use console_core_state_machine::identity::{Grant, Operation, User};
use console_operating_system_consoleos_files::versioned::{
  Client, Error, Permit, Volume,
  watch::{Event, Poll, Sequence, Subscription},
};
use support::{BLOCKS, Disk};

const OWNER: User = User(9);
const SPACE: u128 = 700;

fn root(volume: &Volume<Disk>) -> Result<Permit, Error> {
  let file = volume.root()?;
  Ok(Permit {
    file,
    grant: Grant(1),
    access: Access::Edit,
  })
}

#[cfg(test)]
fn received(
  files: &Client<'_, Disk>,
  cursor: Subscription,
  event: Event,
) -> Result<Subscription, Error> {
  let sequence = cursor.after.0.checked_add(1).ok_or(Error::OutOfRange)?;
  let next = Subscription {
    after: Sequence(sequence),
    ..cursor
  };
  let first = files.poll(cursor)?;
  assert_eq!(first, Poll::Changed { event, next });
  assert_eq!(files.poll(cursor), Ok(first));
  Ok(next)
}

#[test]
fn moves_invalidate_both_direct_listings_and_follow_the_item_through_recovery()
-> Result<(), Error> {
  let mut volume = support::volume(SPACE)?;
  let home = root(&volume)?;
  let rights = [home];
  let mut creator = volume.client(OWNER, &rights)?;
  let folder = creator.open(home.grant, home.file, home.access)?;
  let archive = creator.create(folder, "archive", ItemKind::Directory, &[])?;
  let original = creator.create(folder, "letter", ItemKind::File, b"one")?;
  let target = Permit {
    file: archive.file,
    grant: Grant(2),
    access: Access::Edit,
  };
  let item = Permit {
    file: original.file,
    grant: Grant(3),
    access: Access::Transfer,
  };
  let moving = [home, target, item];
  let mut files = volume.client(OWNER, &moving)?;
  let destination = files.open(target.grant, target.file, target.access)?;
  let document = files.open(item.grant, item.file, item.access)?;
  let listing = files.subscribe(home.grant, home.file)?;
  let inside = files.subscribe(target.grant, target.file)?;
  let note = files.subscribe(item.grant, item.file)?;
  assert_eq!(files.rename(document, "archive"), Err(Error::NameTaken));
  files.rename(document, "letter")?;
  assert_eq!(files.poll(note), Ok(Poll::CaughtUp));
  assert_eq!(files.poll(listing), Ok(Poll::CaughtUp));
  files.rename(document, "ready")?;
  files.move_to(document, destination, "final")?;
  files.remove(document)?;
  let replacement = files.create(destination, "final", ItemKind::File, b"one")?;
  assert_ne!(replacement.file, item.file);
  let Ok(disk) = volume.into_device();
  let mut recovered = Volume::open(disk, SPACE, BLOCKS)?;
  let reader = recovered.client(OWNER, &moving)?;
  let renamed = received(&reader, note, Event::Renamed)?;
  let moved = received(&reader, renamed, Event::Moved)?;
  let removed = received(&reader, moved, Event::Removed)?;
  assert_eq!(reader.poll(removed), Ok(Poll::Closed));
  assert_eq!(reader.subscribe(item.grant, item.file), Err(Error::Deleted));
  let renamed_child = received(&reader, listing, Event::ChildrenChanged)?;
  let left = received(&reader, renamed_child, Event::ChildrenChanged)?;
  assert_eq!(reader.poll(left), Ok(Poll::CaughtUp));
  let arrived = received(&reader, inside, Event::ChildrenChanged)?;
  let retired = received(&reader, arrived, Event::ChildrenChanged)?;
  let recreated = received(&reader, retired, Event::ChildrenChanged)?;
  assert_eq!(reader.poll(recreated), Ok(Poll::CaughtUp));
  Ok(())
}

#[test]
fn a_cursor_cannot_replace_the_live_grant_or_cross_a_user_or_volume() -> Result<(), Error> {
  let mut volume = support::volume(SPACE)?;
  let home = root(&volume)?;
  let rights = [home];
  let mut files = volume.client(OWNER, &rights)?;
  let folder = files.open(home.grant, home.file, home.access)?;
  let cursor = files.subscribe(home.grant, home.file)?;
  let child = files.create(folder, "private", ItemKind::File, b"one")?;
  assert_eq!(files.subscribe(home.grant, child.file), Err(Error::Denied));
  assert_eq!(
    files.poll(Subscription {
      file: child.file,
      ..cursor
    }),
    Err(Error::Denied)
  );
  let future = Subscription {
    after: Sequence(u64::MAX),
    ..cursor
  };
  assert_eq!(files.poll(future), Err(Error::OutOfRange));
  let revoked = volume.client(OWNER, &[])?;
  assert_eq!(revoked.poll(cursor), Err(Error::Denied));
  assert_eq!(revoked.subscribe(home.grant, home.file), Err(Error::Denied));
  let other = volume.client(User(77), &rights)?;
  assert_eq!(other.poll(cursor), Err(Error::Denied));
  let mut foreign = support::volume(701)?;
  let stranger = foreign.client(OWNER, &rights)?;
  assert_eq!(stranger.poll(cursor), Err(Error::WrongNamespace));
  let restored = volume.client(OWNER, &rights)?;
  let next = received(&restored, cursor, Event::ChildrenChanged)?;
  assert_eq!(restored.subscribe(home.grant, home.file), Ok(next));
  Ok(())
}

#[test]
fn a_retry_or_stale_save_cannot_publish_an_extra_revision() -> Result<(), Error> {
  let mut volume = support::volume(SPACE)?;
  let home = root(&volume)?;
  let rights = [home];
  let mut creator = volume.client(OWNER, &rights)?;
  let folder = creator.open(home.grant, home.file, home.access)?;
  let version = creator.create(folder, "note", ItemKind::File, b"one")?;
  let edit = Permit {
    file: version.file,
    grant: Grant(2),
    access: Access::Edit,
  };
  let writing = [home, edit];
  let mut files = volume.client(OWNER, &writing)?;
  let listing = files.subscribe(home.grant, home.file)?;
  let note = files.subscribe(edit.grant, edit.file)?;
  let draft = Opened {
    grant: edit.grant,
    version,
  };
  let revised = files.save(Operation(5), draft, b"two")?;
  assert_eq!(files.save(Operation(5), draft, b"two"), Ok(revised));
  assert_eq!(files.save(Operation(6), draft, b"three"), Err(Error::Stale));
  let Ok(disk) = volume.into_device();
  let mut recovered = Volume::open(disk, SPACE, BLOCKS)?;
  let reader = recovered.client(OWNER, &writing)?;
  let next = received(&reader, note, Event::Revised(revised.revision))?;
  assert_eq!(reader.poll(next), Ok(Poll::CaughtUp));
  assert_eq!(reader.poll(listing), Ok(Poll::CaughtUp));
  Ok(())
}

#[test]
fn lost_flush_replies_hide_pending_events_until_recovery_confirms_them() -> Result<(), Error> {
  let original = support::volume(SPACE)?;
  let home = root(&original)?;
  let rights = [home];
  let Ok(disk) = original.into_device();

  for fail_after in [1, 2] {
    let mut device = disk.clone();
    device.lose_reply = Some(fail_after);
    let mut volume = Volume::open(device, SPACE, BLOCKS)?;
    let mut files = volume.client(OWNER, &rights)?;
    let cursor = files.subscribe(home.grant, home.file)?;
    let folder = files.open(home.grant, home.file, home.access)?;
    assert_eq!(
      files.create(folder, "test", ItemKind::File, b""),
      Err(Error::Uncertain)
    );
    assert_eq!(files.poll(cursor), Err(Error::Uncertain));
    assert_eq!(
      files.subscribe(home.grant, home.file),
      Err(Error::Uncertain)
    );
    let Ok(mut recovered_disk) = volume.into_device();
    recovered_disk.pending.clone_from(&recovered_disk.durable);
    let mut recovered = Volume::open(recovered_disk, SPACE, BLOCKS)?;
    let reader = recovered.client(OWNER, &rights)?;

    match fail_after {
      1 => assert_eq!(reader.poll(cursor), Ok(Poll::CaughtUp)),
      2 => {
        let next = received(&reader, cursor, Event::ChildrenChanged)?;
        assert_eq!(reader.poll(next), Ok(Poll::CaughtUp));
      }
      _ => return Err(Error::Corrupt),
    }
  }

  Ok(())
}
