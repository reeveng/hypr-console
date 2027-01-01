//! Keep one unused Wayland connection ready for the next opening.
//! A connection and its prepared cards arrive together on a private port.
//! Replacing the port revokes an old worker's right to supply either one.

mod reservation;

use std::os::fd::OwnedFd;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};

use console_operating_system_workers::{Effect, LatestValue, WorkerStopped, Workers};
use console_core_state_machine::identity::{Operation, Tagged};
use console_core_state_machine::{Never, SingleEffectMachine};
use console_core_time::Duration;
use console_panel_user_interface::surface::{Connected, PreparedCard};

use super::closing::{Budget, Decision, Finish};
use super::{DrawingLifetime, Host, wait_for_close};
use reservation::{Request, Reservation, Task, Work};

type Frames = Vec<(&'static str, PreparedCard)>;

struct Job<T> {
  task: Task,
  reply: SyncSender<T>,
}

enum Command<T> {
  Run(Job<T>),
  Stop(OwnedFd),
}

pub(super) struct Spare<T = (Connected, Frames)> {
  reservation: Reservation,
  pending: Option<Tagged<Operation, Receiver<T>>>,
  worker: LatestValue<Command<T>>,
}

impl Spare {
  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn start<Dependency: Workers, Failure: std::fmt::Display>(
    mut connect: impl FnMut() -> Result<Connected, Failure> + Send + 'static,
    mut prepare: impl FnMut(&mut Connected) -> Result<Frames, Failure> + Send + 'static,
  ) -> impl Effect<Self, Dependency::StartError, Dependency> {
    let mut open = move |task| {
      let mut connection = connect()?;
      let frames = match task {
        Task::Prepare => prepare(&mut connection),
        Task::Connect => Ok(Vec::new()),
      }?;

      Ok::<_, Failure>((connection, frames))
    };
    Self::start_worker(move |job| publish(open(job.task), job.reply))
  }
}

impl<T: Send + 'static> Spare<T> {
  #[must_use = "this effect does nothing until it is run"]
  fn start_worker<Dependency: Workers>(
    mut perform: impl FnMut(Job<T>) -> Result<(), Never> + Send + 'static,
  ) -> impl Effect<Self, Dependency::StartError, Dependency> {
    move |workers: &mut Dependency| {
      let worker =
        LatestValue::start(
          "panel Wayland connection".to_owned(),
          move |command| match command {
            Command::Run(job) => perform(job),
            Command::Stop(lifetime) => {
              drop(lifetime);
              Ok(())
            }
          },
        )
        .run(workers)?;
      let Ok(initial) = Reservation::initialize(&(), None);
      let mut spare = Self {
        reservation: initial.state,
        pending: None,
        worker,
      };
      let Ok(()) = spare.prepare();

      Ok(spare)
    }
  }

  pub(super) fn prepare(&mut self) -> Result<(), Never> {
    self.request(Request::Refresh)
  }

  pub(super) fn replenish(&mut self) -> Result<(), Never> {
    self.request(Request::Replenish)
  }

  fn request(&mut self, request: Request) -> Result<(), Never> {
    let Ok(work) = self.reservation.observe(request);

    match work {
      Some(Work::Submit(job)) => self.submit(job),
      Some(Work::Revoke) => {
        self.pending = None;
        self.worker.clear_pending()
      }
      Some(Work::Deliver) | None => Ok(()),
    }
  }

  fn submit(&mut self, Tagged { id, value: task }: Tagged<Operation, Task>) -> Result<(), Never> {
    let (reply, receive) = sync_channel(1);
    self.pending = None;

    match self.worker.submit(Command::Run(Job { task, reply })) {
      Ok(()) => self.pending = Some(Tagged { id, value: receive }),
      Err(WorkerStopped) => {
        let Ok(_released) = self.reservation.observe(Request::Failed(id));
        console_core_logging::trace!("no worker for the spare panel connection");
      }
    }

    Ok(())
  }

  pub(super) fn take(&mut self) -> Result<Option<T>, Never> {
    let pending = match self.pending.take() {
      Some(port) => port,
      None => return Ok(None),
    };

    match pending.value.try_recv() {
      Ok(value) => self.deliver(pending.id, value),
      Err(TryRecvError::Empty) => {
        self.pending = Some(pending);
        Ok(None)
      }
      Err(TryRecvError::Disconnected) => {
        let Ok(()) = self.request(Request::Failed(pending.id));
        Ok(None)
      }
    }
  }

  fn deliver(&mut self, id: Operation, value: T) -> Result<Option<T>, Never> {
    let Ok(work) = self.reservation.observe(Request::Ready(id));

    Ok(match work {
      Some(Work::Deliver) => Some(value),
      Some(Work::Submit(_) | Work::Revoke) | None => None,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn close<Dependency: Host>(
    mut self,
    patience: Duration,
  ) -> impl Effect<(), Never, Dependency> {
    move |host: &mut Dependency| {
      let Ok(()) = self.request(Request::Stop);
      let Ok(decision) = self.stop_worker(host, patience);

      match decision {
        Decision::Finalize(_) => self.join(host.workers()),
        Decision::Abandon(_) => {
          console_core_logging::warn!("the spare panel worker did not stop before its deadline");
          Ok(())
        }
      }
    }
  }

  #[doc = "The last marker cannot be reached until all earlier Wayland work has returned."]
  fn stop_worker(&mut self, host: &mut impl Host, patience: Duration) -> Result<Decision, Never> {
    let DrawingLifetime { monitor, drawing } = match host.drawing_lifetime() {
      Ok(pair) => pair,
      Err(fault) => {
        console_core_logging::warn!("monitoring the spare panel worker: {fault}");
        return Finish::Spare.expired();
      }
    };

    match self.worker.submit(Command::Stop(drawing)) {
      Ok(()) => {}
      Err(WorkerStopped) => {
        console_core_logging::trace!("the spare panel worker already stopped")
      }
    }

    let budget = Budget {
      finished: Finish::Spare,
      patience,
    };
    wait_for_close(&monitor, budget).run(host)
  }

  fn join(self, workers: &mut impl Workers) -> Result<(), Never> {
    match self.worker.drain().run(workers) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("closing the spare panel connection: {fault:?}"),
    }

    Ok(())
  }
}

fn publish<T, Failure: std::fmt::Display>(
  result: Result<T, Failure>,
  reply: SyncSender<T>,
) -> Result<(), Never> {
  match result {
    Ok(value) => match reply.try_send(value) {
      Ok(()) => {}
      Err(TrySendError::Full(stale) | TrySendError::Disconnected(stale)) => drop(stale),
    },
    Err(fault) => console_core_logging::debug!("preparing a panel connection: {fault}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests;
