//! One serial publisher per window. Applications describe safe launch data and
//! when two positions are equivalent. Storage binds each record to this process.

use std::io;

mod background;
pub use background::{Background, Submission};

use console_device_locations::session::{LocalSessions, Sessions, publish_verified, verify};
use console_core_state_machine::checkpoint::{Checkpoint, Coverage, Record};
use console_core_state_machine::{Never, Service, portable::Effect};

#[doc = "Describe the complete launch arguments for a safe, independently restorable view."]
pub trait Schema: Record {
  fn arguments(&self) -> io::Result<Vec<String>>;
}

pub struct Launch<T> {
  application: &'static str,
  position: Checkpoint<T>,
}

enum Check {
  Changed,
  Prepare,
}

struct Publication<'a, S> {
  application: &'static str,
  expected: Option<Vec<String>>,
  sessions: &'a mut S,
}

impl<S: Sessions> Publication<'_, S> {
  fn publish(&mut self, candidate: &impl Schema) -> io::Result<()> {
    let arguments = match self.expected.take() {
      Some(expected) => expected,
      None => candidate.arguments()?,
    };
    let words: Vec<_> = arguments.iter().map(String::as_str).collect();
    publish_verified(self.application, &words).run(self.sessions)
  }

  fn confirm(self) -> io::Result<()> {
    let expected = match self.expected {
      None => return Ok(()),
      Some(arguments) => arguments,
    };
    let words: Vec<_> = expected.iter().map(String::as_str).collect();
    verify(self.application, &words).run(self.sessions)
  }
}

impl<T: Schema> Launch<T> {
  pub fn new(application: &'static str) -> Result<Self, Never> {
    let Ok(position) = Checkpoint::empty();
    Ok(Self {
      application,
      position,
    })
  }

  #[doc = "Publish only when the schema says the previous position no longer covers this one."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn save<S: Sessions>(&mut self, value: T) -> impl Effect<(), io::Error, S> {
    self.record(value, Check::Changed)
  }

  #[doc = "Confirm the current process record even when the candidate needs no replacement."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn prepare<S: Sessions>(&mut self, value: T) -> impl Effect<(), io::Error, S> {
    self.record(value, Check::Prepare)
  }

  fn record<S: Sessions>(&mut self, value: T, check: Check) -> impl Effect<(), io::Error, S> {
    move |sessions: &mut S| {
      let expected = match check {
        Check::Changed => None,
        Check::Prepare => {
          let arguments = value.arguments()?;
          Some(arguments)
        }
      };
      let mut publication = Publication {
        application: self.application,
        expected,
        sessions,
      };
      let write = self
        .position
        .record(value, |candidate, service: &mut Publication<'_, S>| {
          service.publish(candidate)
        });
      let written = write.run(&mut publication);
      let verified = written.and_then(|()| publication.confirm());

      match verified {
        Ok(()) => Ok(()),
        Err(fault) => {
          let Ok(empty) = Checkpoint::empty();
          self.position = empty;
          Err(fault)
        }
      }
    }
  }
}

pub struct Arguments(pub Vec<String>);

impl Schema for Arguments {
  fn arguments(&self) -> io::Result<Vec<String>> {
    Ok(self.0.clone())
  }
}

impl Record for Arguments {
  const SERVICES: &'static [Service] = &[Service::Session];

  fn covers(&self, candidate: &Self) -> Result<Coverage, Never> {
    Coverage::between(&self.0, &candidate.0)
  }
}

pub type Session = Launch<Arguments>;

impl Session {
  pub fn report(&mut self, arguments: Vec<String>) -> Result<(), Never> {
    match LocalSessions::run(self.save(Arguments(arguments))) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("{}: saving the session: {fault}", self.application)
      }
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Default)]
  struct Records {
    published: Vec<Vec<String>>,
    readback: Option<Vec<String>>,
  }

  impl Sessions for Records {
    fn publish(
      &mut self,
      _: &str,
      arguments: &[&str],
    ) -> Result<(), console_operating_system_atomic_writes::Unwritten> {
      self
        .published
        .push(arguments.iter().map(|word| (*word).to_owned()).collect());
      Ok(())
    }

    fn arguments(&mut self, _: u32, _: &str) -> Result<Option<Vec<String>>, Never> {
      Ok(self.readback.clone())
    }

    fn forget(&mut self) -> Result<(), Never> {
      self.readback = None;
      Ok(())
    }
  }

  #[test]
  fn an_unconfirmed_write_invalidates_the_cache_without_replaying_clean_positions()
  -> io::Result<()> {
    let Ok(mut positions) = Session::new("notes");
    let page = || Arguments(vec!["draft".to_owned()]);
    let mut store = Records {
      published: Vec::new(),
      readback: Some(page().0),
    };
    positions.save(page()).run(&mut store)?;
    positions.save(page()).run(&mut store)?;
    positions.prepare(page()).run(&mut store)?;
    assert_eq!(store.published.len(), 1);
    let different = Arguments(vec!["other".to_owned()]);
    let uncertain = positions.save(different).run(&mut store);
    assert!(matches!(uncertain, Err(_unconfirmed)));
    positions.save(page()).run(&mut store)?;
    assert_eq!(store.published.len(), 3);
    let Ok(()) = store.forget();
    let stale = positions.prepare(page()).run(&mut store);
    assert!(matches!(stale, Err(_missing_record)));
    assert_eq!(store.published.len(), 3);
    Ok(())
  }

  #[test]
  fn an_empty_position_is_distinct_from_an_open_document() {
    let empty = Arguments(Vec::new());
    let open = Arguments(vec!["--at".to_owned(), "2".to_owned()]);
    assert_eq!(empty.covers(&empty), Ok(Coverage::Current));
    assert_eq!(empty.covers(&open), Ok(Coverage::Different));
    assert_eq!(open.covers(&empty), Ok(Coverage::Different));
  }
}
