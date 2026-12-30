//! The scheduler receives a mounted storage session only when its caller
//! supplies one. A caller without a mount can exercise the volatile store.
//! Mount errors are terminal. An installed session always checks authority.

use super::{
  AddressSpace, Commit, CreatedProcess, Document, Error, Kernel, Never, ProcessId, Turn,
};
use console_operating_system_consoleos::{
  interprocess_communication::storage::Request,
  programs::{Exit, Fault},
};

pub(super) use console_operating_system_consoleos::interprocess_communication::storage::Admission;

impl From<Fault> for Error {
  fn from(error: Fault) -> Self {
    Error::Experiment(super::ExperimentError::Admission(error))
  }
}

pub(super) trait Permissions {
  fn authorize(&mut self, request: Request) -> Result<Admission, Fault>;
  fn queued_read(&mut self) -> Result<Admission, Fault>;
  fn check_client(&mut self) -> Result<(), Fault>;
  fn end_client(&mut self) -> Result<(), Fault>;
}

pub(super) trait Storage {
  fn permissions(&mut self) -> &mut dyn Permissions;
  fn initial(&self) -> Result<Option<Document>, Never>;
  fn load(
    &self,
    kernel: &mut Kernel,
    root: ProcessId,
    process: CreatedProcess,
    space: &mut AddressSpace,
  ) -> Result<u64, Error>;
  fn replace(&mut self, exit: Exit) -> Result<(), Error>;
  fn verify_record(&mut self, kernel: &mut Kernel, turn: Turn<'_>) -> Result<(), Error>;
  fn publish(
    &mut self,
    kernel: &mut Kernel,
    turn: Turn<'_>,
    request: Document,
    destination: &mut [u8; 16],
  ) -> Result<Commit, Error>;
  fn offer_transfer(&mut self, kernel: &mut Kernel, turn: Turn<'_>) -> Result<(), Error>;
  fn finish(&mut self, kernel: &mut Kernel, root: ProcessId) -> Result<(), Error>;
}
