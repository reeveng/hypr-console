//! Only observe native workspace changes while the swipe edge is active.
//! Each refresh owns a fresh reply channel. Dropping its receiver cancels
//! publication even if the worker has already started the old request.
use std::io;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use console_compositor::LocalCompositor;
use console_compositor::native::{self, WorkspaceUpdate};
use console_compositor::workspace_snapshot::{self, QueryPlan, Snapshot};
use console_concurrency::{HostWorkers, LatestValue, WorkerStopped};
use console_core_never::Never;
use console_operating_system_linux::unix_stream::LocalSocket;

pub(super) struct Workspaces {
  pub(super) changes: UnixStream,
  worker: LatestValue<SyncSender<Snapshot>>,
  reply: Option<Receiver<Snapshot>>,
}

impl Workspaces {
  pub(super) fn start(control: &Path) -> io::Result<Self> {
    let changes = native::Effect::run(native::subscribe(control), &mut LocalSocket)?;
    let worker = HostWorkers::run(LatestValue::start(
      "overview workspaces".to_owned(),
      move |reply: SyncSender<Snapshot>| {
        match LocalCompositor::run(workspace_snapshot::capture_with(QueryPlan::Batch)) {
          Ok(snapshot) => {
            let _delivered = reply.try_send(snapshot);
          }
          Err(fault) => console_core_logging::debug!("preparing overview workspaces: {fault}"),
        }

        Ok(())
      },
    ))?;

    Ok(Self {
      changes,
      worker,
      reply: None,
    })
  }

  pub(super) fn update(&mut self) -> io::Result<()> {
    let update = native::run_shared(native::read_update(), &self.changes)?;

    match update {
      WorkspaceUpdate::Modified => {
        let (send, receive) = sync_channel(1);
        self
          .worker
          .submit(send)
          .map_err(|WorkerStopped| io::Error::other("workspace worker stopped"))?;
        self.reply = Some(receive);
      }
      WorkspaceUpdate::Pending => {}
      WorkspaceUpdate::Disconnected => return Err(io::Error::from(io::ErrorKind::BrokenPipe)),
    }

    Ok(())
  }

  pub(super) fn take(&mut self) -> Result<Option<Snapshot>, Never> {
    let Ok(()) = self.worker.clear_pending();
    let reply = self.reply.take();
    let update = match native::run_shared(native::read_update(), &self.changes) {
      Ok(update) => update,
      Err(_lost_subscription) => return Ok(None),
    };

    current(reply, update)
  }
}

fn current(
  reply: Option<Receiver<Snapshot>>,
  update: WorkspaceUpdate,
) -> Result<Option<Snapshot>, Never> {
  let receiver = match (update, reply) {
    (WorkspaceUpdate::Pending, Some(receiver)) => receiver,
    (WorkspaceUpdate::Modified | WorkspaceUpdate::Disconnected, _) | (_, None) => {
      return Ok(None);
    }
  };

  match receiver.try_recv() {
    Ok(snapshot) => Ok(Some(snapshot)),
    Err(TryRecvError::Disconnected | TryRecvError::Empty) => Ok(None),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn empty() -> Result<Snapshot, Never> {
    Ok(Snapshot {
      front: None,
      workspaces: Vec::new(),
      clients: Vec::new(),
      monitors: Vec::new(),
    })
  }

  #[test]
  fn opening_never_waits_for_or_accepts_a_late_reply() {
    let (send, receive) = sync_channel(1);
    let Ok(pending) = current(Some(receive), WorkspaceUpdate::Pending);
    assert!(pending.is_none());
    let Ok(snapshot) = empty();
    assert!(matches!(
      send.try_send(snapshot),
      Err(std::sync::mpsc::TrySendError::Disconnected(_))
    ));
  }

  #[test]
  fn a_change_or_a_lost_subscription_invalidates_even_a_finished_read() {
    for update in [
      WorkspaceUpdate::Modified,
      WorkspaceUpdate::Disconnected,
      WorkspaceUpdate::Pending,
    ] {
      let expected = matches!(update, WorkspaceUpdate::Pending);
      let (send, receive) = sync_channel(1);
      let Ok(snapshot) = empty();
      assert_eq!(send.try_send(snapshot), Ok(()));
      let Ok(answer) = current(Some(receive), update);
      assert_eq!(answer.is_some(), expected);
    }
  }
}
