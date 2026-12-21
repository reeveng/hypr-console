//! Document positions are the exact arguments needed to reopen them.

use console_core_places::session::{LocalSessions, publish};
use console_core_state_machine::checkpoint::{Checkpoint, Coverage, Record};
use console_core_state_machine::{Never, Service, portable::Effect};

pub struct Session {
  application: &'static str,
  position: Checkpoint<Arguments>,
}

struct Arguments(Vec<String>);

impl Record for Arguments {
  const SERVICES: &'static [Service] = &[Service::Session];

  fn covers(&self, candidate: &Self) -> Result<Coverage, Never> {
    Ok(Coverage::from(self.0 == candidate.0))
  }
}

impl Session {
  pub(super) fn new(application: &'static str) -> Result<Self, Never> {
    let Ok(position) = Checkpoint::empty();
    Ok(Self {
      application,
      position,
    })
  }

  pub fn report(&mut self, arguments: Vec<String>) -> Result<(), Never> {
    let application = self.application;
    let write = self
      .position
      .record(Arguments(arguments), |args, sessions| {
        let words: Vec<_> = args.0.iter().map(String::as_str).collect();
        publish(application, &words).run(sessions)
      });

    match LocalSessions::run(write) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("{application}: saving the session: {fault}"),
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_empty_position_is_distinct_from_an_open_document() {
    let empty = Arguments(Vec::new());
    let open = Arguments(vec!["--at".to_owned(), "2".to_owned()]);
    assert_eq!(empty.covers(&empty), Ok(Coverage::Current));
    assert_eq!(empty.covers(&open), Ok(Coverage::Different));
    assert_eq!(open.covers(&empty), Ok(Coverage::Different));
  }
}
