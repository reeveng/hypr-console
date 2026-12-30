//! The host owns the reviewed revision. Neither client can substitute
//! another number or payload. Once storage starts a file operation it must
//! receive its completion even on failure. Only then can it accept another.
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::files::document::{Receipt, Revision};
use console_program_contract::configuration::Error;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Submission {
  Pending,
  Ready(Receipt),
}

pub(crate) use console_operating_system_consoleos::files::document::DocumentReading;

pub(crate) trait DocumentWriting {
  fn save(&mut self, edit: Revision) -> Result<Submission, Error>;
}

pub(super) trait WriteSession {
  fn editor(&mut self, number: u64) -> Result<Revision, Error>;

  fn stage(&mut self, edit: Revision) -> Result<Revision, Error>;

  fn publish(&mut self, edit: Revision) -> Result<Submission, Error>;

  fn acknowledge(&mut self, number: u64) -> Result<(), Error>;
}

pub(super) trait ReadSession {
  fn request_read(&mut self) -> Result<(), Error>;

  fn load(&mut self) -> Result<Option<Revision>, Error>;

  fn deliver(&mut self, text: [u8; 64]) -> Result<[u8; 64], Error>;
}

#[must_use = "supply the editor, storage process and document capability"]
pub(super) fn write<S: WriteSession>(reviewed: Revision) -> impl Effect<Submission, Error, S> {
  move |service: &mut S| {
    let staged = stage_reviewed(service, reviewed)?;
    let result = service.publish(staged);

    match result {
      Ok(Submission::Pending) => {}
      Ok(Submission::Ready(_)) | Err(_) => service.acknowledge(reviewed.number)?,
    }

    result
  }
}

fn stage_reviewed(
  service: &mut impl WriteSession,
  reviewed: Revision,
) -> Result<Revision, Error> {
  let offered = service.editor(reviewed.number)?;
  let () = (offered == reviewed)
    .then_some(())
    .ok_or(Error::InvalidData)?;
  let staged = service.stage(offered)?;
  (staged == reviewed)
    .then_some(staged)
    .ok_or(Error::InvalidData)
}

#[must_use = "supply the storage process and document capability"]
pub(super) fn read<S: ReadSession>() -> impl Effect<Option<Revision>, Error, S> {
  |service: &mut S| {
    service.request_read()?;
    let result = service.load();
    let Ok(input) = reader_input(result);
    let output = service.deliver(input)?;
    let saved = result?;
    saved.map(|revision| verified(revision, output)).transpose()
  }
}

fn reader_input(
  result: Result<Option<Revision>, Error>,
) -> Result<[u8; 64], console_core_state_machine::Never> {
  Ok(match result {
    Ok(Some(saved)) => saved.text,
    Ok(None) => [0; 64],
    Err(_storage_failure) => [0; 64],
  })
}

fn verified(saved: Revision, output: [u8; 64]) -> Result<Revision, Error> {
  (saved.text == output)
    .then_some(saved)
    .ok_or(Error::InvalidData)
}
