//! Keep one unused Wayland connection ready for the next opening.

use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};

use console_concurrency::{Effect, Latest, WorkerStopped, Workers};
use console_core_never::Never;
use console_panel_user_interface::surface::{Connected, PreparedCard};

type Frames = Vec<(&'static str, PreparedCard)>;

pub struct Spare {
  ready: Receiver<Connected>,
  prepare: SyncSender<SyncSender<Frames>>,
  frames: Option<Receiver<Frames>>,
  worker: Latest,
}

fn prepare_connection<Failure>(
  mut connection: Connected,
  jobs: &Receiver<SyncSender<Frames>>,
  prepare: &mut impl FnMut(&mut Connected) -> Result<Frames, Failure>,
) -> Result<Connected, Failure> {
  let reply = match jobs.try_recv() {
    Ok(pending) => pending,
    Err(TryRecvError::Disconnected | TryRecvError::Empty) => return Ok(connection),
  };
  let frames = prepare(&mut connection)?;

  match reply.try_send(frames) {
    Ok(()) => {}
    Err(TrySendError::Full(old) | TrySendError::Disconnected(old)) => drop(old),
  }

  Ok(connection)
}

impl Spare {
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<Dependency: Workers, Failure: std::fmt::Display>(
    connect: impl FnMut() -> Result<Connected, Failure> + Send + 'static,
    prepare: impl FnMut(&mut Connected) -> Result<Frames, Failure> + Send + 'static,
  ) -> impl Effect<Self, Dependency::StartError, Dependency> {
    move |workers: &mut Dependency| Self::start_with(connect, prepare, workers)
  }

  fn start_with<Dependency: Workers, Failure: std::fmt::Display>(
    mut connect: impl FnMut() -> Result<Connected, Failure> + Send + 'static,
    mut prepare: impl FnMut(&mut Connected) -> Result<Frames, Failure> + Send + 'static,
    workers: &mut Dependency,
  ) -> Result<Self, Dependency::StartError> {
    let (publish, ready) = sync_channel(1);
    let (request, jobs) = sync_channel::<SyncSender<Frames>>(1);
    let worker = Latest::start("panel Wayland connection".to_owned(), move || {
      let result = match connect() {
        Ok(connection) => prepare_connection(connection, &jobs, &mut prepare),
        Err(fault) => Err(fault),
      };

      match result {
        Ok(connected) => match publish.try_send(connected) {
          Ok(()) => {}
          Err(TrySendError::Full(extra) | TrySendError::Disconnected(extra)) => drop(extra),
        },
        Err(fault) => console_core_logging::debug!("preparing a panel connection: {fault}"),
      }

      Ok(())
    })
    .run(workers)?;
    let mut spare = Self {
      ready,
      worker,
      prepare: request,
      frames: None,
    };
    let Ok(()) = spare.prepare();

    Ok(spare)
  }

  #[doc = "Coalesce queued refreshes and replace the reply channel when a new one is accepted."]
  pub fn prepare(&mut self) -> Result<(), Never> {
    let (send, receive) = sync_channel(1);

    match self.prepare.try_send(send) {
      Ok(()) => self.frames = Some(receive),
      Err(TrySendError::Full(redundant) | TrySendError::Disconnected(redundant)) => {
        drop(redundant)
      }
    }

    self.replenish()
  }

  pub fn prepared(&self) -> Result<Frames, Never> {
    Ok(match self.frames.as_ref().map(Receiver::try_recv) {
      Some(Ok(frames)) => frames,
      Some(Err(TryRecvError::Empty | TryRecvError::Disconnected)) | None => Vec::new(),
    })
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
