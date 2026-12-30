use super::{Claim, Delivery, IssueError, Randomness, Uuid};
use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;
use console_core_universally_unique_identifiers::Batch;
use console_operating_system_randomness::stream_owner;
use std::collections::{HashMap, hash_map::Entry};
use std::io;

pub struct SystemRandomness;

impl Randomness for SystemRandomness {
  type Error = std::io::Error;

  fn fill(&mut self, bytes: &mut [u8]) -> io::Result<()> {
    console_operating_system_randomness::fill(bytes)
  }
}

#[doc = "One namespace for all kinds in a session. Lend the same registry to"]
#[doc = "each service. Dropping the owner ends the session."]
#[derive(Default)]
pub struct SharedRegistry {
  issued: Mutex<HashMap<u128, ()>>,
}

impl SharedRegistry {
  fn reserve_local<Kind>(&self, candidate: &Uuid<Kind>) -> io::Result<Claim> {
    let Ok(bits) = candidate.bits();
    let mut issued = self.issued.lock();
    issued.try_reserve(1).map_err(io::Error::other)?;

    Ok(match issued.entry(bits) {
      Entry::Vacant(slot) => {
        slot.insert(());
        Claim::Reserved
      }
      Entry::Occupied(_) => Claim::Occupied,
    })
  }

  pub fn identifier<Kind>(&self) -> io::Result<Uuid<Kind>> {
    hosted(Uuid::reserve(
      |bytes| SystemRandomness.fill(bytes),
      move |id| self.reserve_local(id),
    ))
  }

  #[doc = "Pull up to count session-unique IDs. No work occurs before the first pull."]
  pub fn identifier_stream<Kind>(
    &self,
    count: u64,
    delivery: Delivery,
  ) -> Result<impl std::iter::FusedIterator<Item = io::Result<Uuid<Kind>>>, Never> {
    let Ok(owner) = stream_owner();
    let Ok(ids) = Uuid::stream(
      count,
      delivery,
      |bytes| SystemRandomness.fill(bytes),
      move |id| self.reserve_local(id),
    );
    let mut stream = ids.map(hosted);
    Ok(
      (0..count)
        .map_while(move |_| {
          let Ok(current) = stream_owner();

          match owner.cmp(&current) {
            std::cmp::Ordering::Equal => stream.next(),
            std::cmp::Ordering::Less | std::cmp::Ordering::Greater => None,
          }
        })
        .fuse(),
    )
  }

  pub fn reserve_identifier<Kind>(
    &self,
    source: &mut impl Randomness<Error = io::Error>,
    mut claim: impl FnMut(&Uuid<Kind>) -> io::Result<Claim>,
  ) -> io::Result<Uuid<Kind>> {
    hosted(Uuid::reserve(
      move |bytes| source.fill(bytes),
      move |candidate| {
        let local = self.reserve_local(candidate)?;

        match local {
          Claim::Reserved => claim(candidate),
          Claim::Occupied => Ok(Claim::Occupied),
        }
      },
    ))
  }

  pub fn identifiers<Kind, const N: usize>(&self) -> io::Result<Identifiers<Kind, N>> {
    let Ok(owner) = stream_owner();
    let batch = hosted(Batch::reserve(
      |bytes| SystemRandomness.fill(bytes),
      move |id| self.reserve_local(id),
    ))?;
    Ok(Identifiers { owner, batch })
  }
}

fn hosted<T>(result: Result<T, IssueError<io::Error, io::Error>>) -> io::Result<T> {
  result.map_err(|error| match error {
    IssueError::Storage(fault) | IssueError::Source(fault) => fault,
    IssueError::Collisions => {
      io::Error::new(io::ErrorKind::AlreadyExists, "repeated UUID collision")
    }
  })
}

#[doc = "Reserve in an external owner, such as a directory or a durable queue."]
pub fn reserve_identifier<Kind>(
  source: &mut impl Randomness<Error = io::Error>,
  claim: impl FnMut(&Uuid<Kind>) -> io::Result<Claim>,
) -> io::Result<Uuid<Kind>> {
  hosted(Uuid::reserve(move |bytes| source.fill(bytes), claim))
}

#[doc = "A process-owned batch. A child process cannot consume its parent's IDs."]
pub struct Identifiers<Kind, const N: usize> {
  owner: u32,
  batch: Batch<Kind, N>,
}

impl<Kind, const N: usize> Iterator for Identifiers<Kind, N> {
  type Item = Uuid<Kind>;

  fn next(&mut self) -> Option<Self::Item> {
    let Ok(current) = stream_owner();

    match self.owner.cmp(&current) {
      std::cmp::Ordering::Equal => self.batch.next(),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => None,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::HashSet;
  use std::sync::Barrier;

  #[test]
  fn streams_share_reservations_with_single_and_batch_callers() -> io::Result<()> {
    let registry = SharedRegistry::default();
    let single = registry.identifier::<()>()?;
    let mut ids = HashSet::from([single]);
    let batch = registry.identifiers::<(), 16>()?;
    ids.extend(batch);

    for delivery in [Delivery::Immediate, Delivery::Buffered] {
      let Ok(stream) = registry.identifier_stream::<()>(35, delivery);

      for id in stream {
        let next = id?;
        assert!(ids.insert(next));
      }
    }

    assert_eq!(ids.len(), 87);
    Ok(())
  }

  #[test]
  fn a_pool_never_delivers_an_inherited_id() -> io::Result<()> {
    let mut ids = SharedRegistry::default().identifiers::<(), 16>()?;
    let unique: HashSet<_> = ids.by_ref().take(15).collect();
    assert_eq!(unique.len(), 15);
    ids.owner = ids.owner.wrapping_add(1);
    assert_eq!(ids.next(), None);
    Ok(())
  }

  struct Repeating;

  impl Randomness for Repeating {
    type Error = std::io::Error;

    fn fill(&mut self, bytes: &mut [u8]) -> io::Result<()> {
      bytes.fill(73);
      Ok(())
    }
  }

  #[test]
  fn simultaneous_identical_draws_across_kinds_have_one_winner() -> io::Result<()> {
    enum Job {}

    enum Worker {}

    let registry = SharedRegistry::default();
    let shared = &registry;
    let ready = Barrier::new(2);
    let mut worker = None;
    let output = &mut worker;
    let barrier = &ready;
    let job = std::thread::scope(move |scope| {
      scope.spawn(move || {
        barrier.wait();
        *output =
          Some(shared.reserve_identifier::<Worker>(&mut Repeating, |_| Ok(Claim::Reserved)));
      });
      barrier.wait();
      shared.reserve_identifier::<Job>(&mut Repeating, |_| Ok(Claim::Reserved))
    });
    let outcome = worker.ok_or_else(|| io::Error::other("missing worker result"))?;

    match (job, outcome) {
      (Ok(_), Err(error)) | (Err(error), Ok(_)) => {
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        Ok(())
      }
      _ => Err(io::Error::other("exactly one UUID must be issued")),
    }
  }
}
