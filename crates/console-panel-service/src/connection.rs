//! Keep one unused Wayland connection ready for the next opening.

use std::sync::mpsc::{Receiver, TryRecvError, TrySendError, sync_channel};

use console_concurrency::{Effect, Latest, WorkerStopped, Workers};
use console_core_never::Never;
use console_panel_user_interface::surface::Connected;

pub struct Spare {
  ready: Receiver<Connected>,
  worker: Latest,
}

impl Spare {
  #[must_use]
  pub fn start<Dependency: Workers, Failure: std::fmt::Display>(
    connect: impl FnMut() -> Result<Connected, Failure> + Send + 'static,
  ) -> impl Effect<Self, Dependency::StartError, Dependency> {
    move |workers: &mut Dependency| Self::start_with(connect, workers)
  }

  fn start_with<Dependency: Workers, Failure: std::fmt::Display>(
    mut connect: impl FnMut() -> Result<Connected, Failure> + Send + 'static,
    workers: &mut Dependency,
  ) -> Result<Self, Dependency::StartError> {
    let (publish, ready) = sync_channel(1);
    let worker = Latest::start("panel Wayland connection".to_owned(), move || {
      match connect() {
        Ok(connected) => match publish.try_send(connected) {
          Ok(()) => {}
          Err(TrySendError::Full(extra) | TrySendError::Disconnected(extra)) => drop(extra),
        },
        Err(fault) => console_core_logging::debug!("preparing a panel connection: {fault}"),
      }

      Ok(())
    })
    .run(workers)?;
    let spare = Self { ready, worker };
    let Ok(()) = spare.replenish();

    Ok(spare)
  }

  pub fn take(&self) -> Result<Option<Connected>, Never> {
    Ok(match self.ready.try_recv() {
      Ok(ready) => Some(ready),
      Err(TryRecvError::Empty) => None,
      Err(TryRecvError::Disconnected) => {
        console_core_logging::trace!("the panel connection worker has stopped");

        None
      }
    })
  }

  pub fn replenish(&self) -> Result<(), Never> {
    match self.worker.schedule() {
      Ok(()) => {}
      Err(WorkerStopped) => {
        console_core_logging::trace!("no worker for the spare panel connection")
      }
    }

    Ok(())
  }
}
