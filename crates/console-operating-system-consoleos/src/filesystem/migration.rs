//! Install a compact directory on a separate granted device. The owner
//! freezes the source for the migration and publishes a new mount only on
//! success. Keep the original until the mount change itself is durable.
//! A failed import reports the namespace for recovery on the same device.

use super::{BlockDevice, Effect, Error, Service, User, Volume};
use crate::files::{
  directory::Directory,
  versioned::{
    import,
    provision::{self, Namespaces},
  },
};

pub struct Mounted<'a, D> {
  pub service: Service<D>,
  pub identities: import::Imported<'a>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
  Mount(Error),
  Import {
    namespace: u128,
    source: import::Failure,
  },
}

fn copy<'a, D: BlockDevice>(
  user: User,
  directory: &'a Directory,
  mut volume: Volume<D>,
) -> Result<Mounted<'a, D>, Failure> {
  let root = volume.root().map_err(Failure::Mount)?;
  let identities = import::directory(user, directory)
    .run(&mut volume)
    .map_err(|source| Failure::Import {
      namespace: root.namespace,
      source,
    })?;
  let Ok(service) = Service::new(volume);
  Ok(Mounted {
    service,
    identities,
  })
}

#[must_use = "run once with the exclusive installation counter and a fresh destination"]
pub fn install<D: BlockDevice, Counter: BlockDevice>(
  user: User,
  directory: &Directory,
  device: D,
  blocks: u64,
) -> impl Effect<Mounted<'_, D>, Failure, Namespaces<Counter>> {
  move |issuer: &mut Namespaces<Counter>| {
    let volume = provision::format(device, blocks)
      .run(issuer)
      .map_err(Failure::Mount)?;
    copy(user, directory, volume)
  }
}

#[must_use = "recover a known destination without allocating another namespace"]
pub fn resume<D: BlockDevice>(
  user: User,
  directory: &Directory,
  device: D,
  blocks: u64,
  namespace: u128,
) -> impl Effect<Mounted<'_, D>, Failure, ()> {
  move |(): &mut ()| {
    let volume = Volume::open(device, namespace, blocks).map_err(Failure::Mount)?;
    copy(user, directory, volume)
  }
}
