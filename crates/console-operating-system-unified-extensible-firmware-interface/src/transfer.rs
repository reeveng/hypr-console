//! A transfer belongs to one source and one login. Consume the prefix before
//! the next read, so a failed read always restarts with the first part.
//! Only a complete pair may reach archive verification.

use console_core_state_machine::portable::Effect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
  First,
  Last,
}

#[derive(Default)]
pub(crate) struct Transfer(Option<[u8; 40]>);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Progress {
  Pending,
  Complete([[u8; 40]; 2]),
}

impl Transfer {
  #[must_use = "supply the source that owns this transfer"]
  pub(crate) fn advance<Source, Fault>(
    &mut self,
    read: impl FnOnce(&mut Source, Part) -> Result<[u8; 40], Fault>,
  ) -> impl Effect<Progress, Fault, Source> {
    move |source: &mut Source| match self.0.take() {
      None => {
        let first = read(source, Part::First)?;
        self.0 = Some(first);
        Ok(Progress::Pending)
      }
      Some(first) => {
        let last = read(source, Part::Last)?;
        Ok(Progress::Complete([first, last]))
      }
    }
  }
}
