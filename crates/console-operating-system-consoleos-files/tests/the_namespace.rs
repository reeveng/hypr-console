mod support;

use console_core_effect::portable::Effect;
use console_operating_system_consoleos_files::versioned::{
  Error, Volume,
  provision::{Namespaces, format},
};
use core::num::NonZeroU64;
use support::{BLOCKS, Disk};

const INSTALLATION: NonZeroU64 = NonZeroU64::MIN;
const FIRST: u128 = (1_u128 << 64) | 1;
const SECOND: u128 = (1_u128 << 64) | 2;

fn issue(issuer: &mut Namespaces<Disk>) -> Result<u128, Error> {
  let volume = format(Disk::default(), BLOCKS).run(issuer)?;
  let root = volume.root()?;
  Ok(root.namespace)
}

#[test]
fn the_counter_survives_reopen_and_never_implicitly_initializes() -> Result<(), Error> {
  assert!(matches!(
    Namespaces::recover(Disk::default(), INSTALLATION),
    Err(Error::Unformatted)
  ));
  let mut issuer = Namespaces::initialize(Disk::default(), INSTALLATION)?;
  drop(format::<Disk, Disk>(Disk::default(), BLOCKS));
  assert!(matches!(
    format(Disk::default(), 1).run(&mut issuer),
    Err(Error::InvalidGeometry)
  ));
  assert_eq!(issuer.last_reserved(), Ok(None));
  let volume = format(Disk::default(), BLOCKS).run(&mut issuer)?;
  let Ok(target) = volume.into_device();
  let Ok(counter) = issuer.into_device();
  assert!(matches!(
    Namespaces::initialize(counter.clone(), INSTALLATION),
    Err(Error::AlreadyFormatted)
  ));
  assert!(matches!(
    Namespaces::recover(counter.clone(), NonZeroU64::MAX),
    Err(Error::WrongNamespace)
  ));
  let mut recovered = Namespaces::recover(counter, INSTALLATION)?;
  assert_eq!(recovered.last_reserved(), Ok(Some(FIRST)));
  let reopened = Volume::open(target, FIRST, BLOCKS)?;
  let root = reopened.root()?;
  assert_eq!(root.namespace, FIRST);
  assert_eq!(issue(&mut recovered), Ok(SECOND));
  Ok(())
}

#[test]
fn a_failed_format_spends_the_reservation_even_across_restart() -> Result<(), Error> {
  let mut issuer = Namespaces::initialize(Disk::default(), INSTALLATION)?;
  let existing = support::volume(FIRST)?;
  let Ok(target) = existing.into_device();
  assert!(matches!(
    format(target, BLOCKS).run(&mut issuer),
    Err(Error::AlreadyFormatted)
  ));
  let Ok(counter) = issuer.into_device();
  let mut recovered = Namespaces::recover(counter, INSTALLATION)?;
  assert_eq!(issue(&mut recovered), Ok(SECOND));
  Ok(())
}

#[test]
fn losing_a_reservation_reply_blocks_reuse_until_recovery() -> Result<(), Error> {
  for (flush, confirmed, next) in [(1, None, FIRST), (2, Some(FIRST), SECOND)] {
    let counter = Disk {
      lose_reply: Some(flush),
      ..Disk::default()
    };
    let mut issuer = Namespaces::initialize(counter, INSTALLATION)?;
    assert_eq!(issue(&mut issuer), Err(Error::Uncertain));
    assert_eq!(issuer.last_reserved(), Err(Error::Uncertain));
    assert_eq!(issue(&mut issuer), Err(Error::Uncertain));
    let Ok(mut disk) = issuer.into_device();
    disk.pending.clone_from(&disk.durable);
    let mut recovered = Namespaces::recover(disk, INSTALLATION)?;
    assert_eq!(recovered.last_reserved(), Ok(confirmed));
    assert_eq!(issue(&mut recovered), Ok(next));
  }

  Ok(())
}

#[test]
fn losing_the_volume_commit_reply_never_recycles_the_namespace() -> Result<(), Error> {
  let mut issuer = Namespaces::initialize(Disk::default(), INSTALLATION)?;
  let target = Disk {
    lose_reply: Some(2),
    ..Disk::default()
  };
  assert!(matches!(
    format(target, BLOCKS).run(&mut issuer),
    Err(Error::Uncertain)
  ));
  assert_eq!(issuer.last_reserved(), Ok(Some(FIRST)));
  assert_eq!(issue(&mut issuer), Ok(SECOND));
  Ok(())
}

fn issued_counter(prefix: NonZeroU64) -> Result<Disk, Error> {
  let mut issuer = Namespaces::initialize(Disk::default(), prefix)?;
  let _namespace = issue(&mut issuer)?;
  let Ok(counter) = issuer.into_device();
  Ok(counter)
}

#[test]
fn both_slots_must_be_present_intact_and_from_the_same_origin() -> Result<(), Error> {
  let mut disk = issued_counter(INSTALLATION)?;
  let other = issued_counter(NonZeroU64::MAX)?;
  let stale = other.pending.first().ok_or(Error::OutOfRange)?;
  let older = disk.pending.first_mut().ok_or(Error::OutOfRange)?;
  *older = *stale;
  assert!(matches!(
    Namespaces::recover(disk.clone(), INSTALLATION),
    Err(Error::WrongNamespace)
  ));
  let erased = disk.pending.first_mut().ok_or(Error::OutOfRange)?;
  erased.fill(0);
  assert!(matches!(
    Namespaces::recover(disk.clone(), INSTALLATION),
    Err(Error::Corrupt)
  ));
  let corrupted = disk.pending.first_mut().ok_or(Error::OutOfRange)?;
  corrupted.fill(7);
  assert!(matches!(
    Namespaces::recover(disk, INSTALLATION),
    Err(Error::Corrupt)
  ));
  Ok(())
}
