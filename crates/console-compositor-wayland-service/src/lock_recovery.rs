//! Only the lock screen launched on this private connection may recover a lock.

use crate::desktop::Desktop;
use console_core_computer_concepts::Equality;
use console_core_external_programs::command_for;
use console_core_internal_programs::LOCK_RECOVER;
use console_core_never::Never;
use console_core_state_machine::{SingleEffectMachine, SingleTransition};
use console_core_time::Duration;
use console_operating_system::Effect;
use console_operating_system::program_lifetime::{BoundToParent, LocalSignals, alongside};
use console_operating_system::wayland::server::DisplayHandle;
use console_operating_system::wayland::server::backend::{
  ClientData, ClientId, DisconnectReason,
};
use console_program_lifetime::LocalChildren;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;

mod policy;
use policy::{ChildStatus, Launch, Observation, Request, StopReason, Supervisor, Work, Worker};

pub enum Need {
  Unneeded,
  Replacement,
  OwnedBy(ClientId),
}

pub struct RecoveryClient;

impl ClientData for RecoveryClient {}

pub struct Recovery {
  program: PathBuf,
  worker: Worker<RecoveryProcess>,
}

struct RecoveryProcess {
  process: BoundToParent,
  exit: OwnedFd,
  client: ClientId,
}

impl Recovery {
  pub const fn new(program: PathBuf) -> Result<Self, Never> {
    Ok(Self {
      program,
      worker: Worker::Idle,
    })
  }

  pub fn exit_descriptor(&self) -> Result<Option<BorrowedFd<'_>>, Never> {
    let Ok(child) = self.worker.child();

    Ok(child.map(|running| running.exit.as_fd()))
  }

  pub fn advance(
    &mut self,
    now: Duration,
    desktop: &mut Desktop,
    display: &mut DisplayHandle,
    socket: &Path,
  ) -> Result<Option<Duration>, Never> {
    let Ok(need) = desktop.lock_recovery();
    let Ok(observation) = self.observe(now, need);
    let previous = core::mem::take(&mut self.worker);
    let Ok(SingleTransition { state, effect }) =
      Supervisor::handle(previous, Request::Observe(observation));
    self.worker = state;

    match effect {
      Some(Work::Launch) => {
        let Ok(()) = self.advance_for_launch(desktop, display, socket);
      }
      Some(Work::Revoke(child)) => {
        let Ok(()) = child.revoke(desktop, display);
      }
      Some(Work::Stop(reason)) => {
        let Ok(()) = self.stop(reason, desktop, display);
      }
      Some(Work::Signal) => {
        let Ok(()) = self.advance_for_signal();
      }
      None => {}
    }

    self.worker.wake_after(now)
  }

  fn advance_for_launch(
    &mut self,
    desktop: &mut Desktop,
    display: &mut DisplayHandle,
    socket: &Path,
  ) -> Result<(), Never> {
    let launched = match self.launch(display, socket) {
      Ok(child) => {
        let Ok(()) = desktop.allow_lock_recovery(child.client.clone());

        Launch::Started(child)
      }
      Err(fault) => {
        console_core_logging::warn!("could not start the lock recovery screen: {fault}");
        Launch::Failed
      }
    };
    let starting = core::mem::take(&mut self.worker);
    let Ok(next) = Supervisor::handle(starting, Request::Launched(launched));
    self.worker = next.state;

    match next.effect {
      Some(Work::Revoke(child)) => {
        let Ok(()) = child.revoke(desktop, display);
      }
      Some(Work::Launch | Work::Stop(_) | Work::Signal) | None => {}
    }

    Ok(())
  }

  fn advance_for_signal(&mut self) -> Result<(), Never> {
    let Ok(child) = self.worker.child();

    match child {
      Some(stopping) => {
        let Ok(()) = stopping.signal();
      }
      None => {}
    }

    Ok(())
  }

  fn observe(&mut self, now: Duration, need: Need) -> Result<Observation, Never> {
    let Ok(child) = self.worker.child_mut();
    let wanted = match (&need, child.as_ref()) {
      (Need::Replacement, _) => policy::Need::Replacement,
      (Need::OwnedBy(owner), Some(running)) => match Equality::from(running.client == *owner) {
        Equality::Equal => policy::Need::Claimed,
        Equality::Unequal => policy::Need::Unneeded,
      },
      (Need::Unneeded, _) | (Need::OwnedBy(_), None) => policy::Need::Unneeded,
    };
    let Ok(status) = Self::observe_child(child);

    Ok(Observation {
      now,
      need: wanted,
      status,
    })
  }

  fn observe_child(child: Option<&mut RecoveryProcess>) -> Result<ChildStatus, Never> {
    Ok(match child {
      Some(running) => {
        let Ok(status) = running.observe();

        status
      }
      None => ChildStatus::Absent,
    })
  }

  fn stop(
    &self,
    reason: StopReason,
    desktop: &mut Desktop,
    display: &DisplayHandle,
  ) -> Result<(), Never> {
    match reason {
      StopReason::ClaimExpired => {
        console_core_logging::warn!(
          "lock recovery screen did not claim the lock before its startup deadline"
        );
      }
      StopReason::LockAbandoned => {
        console_core_logging::debug!(
          "the recovery screen relinquished the lock before unlocking"
        );
      }
      StopReason::Unobservable => {}
    }

    let Ok(child) = self.worker.child();

    match child {
      Some(stopping) => {
        let Ok(()) = stopping.revoke(desktop, display);
        stopping.signal()
      }
      None => Ok(()),
    }
  }

  fn launch(&self, display: &mut DisplayHandle, socket: &Path) -> io::Result<RecoveryProcess> {
    let (server, peer) = UnixStream::pair()?;
    let Ok(mut command) = command_for(&self.program);
    command
      .arg(LOCK_RECOVER.spelling)
      .stdin(Stdio::from(OwnedFd::from(peer)))
      .env("WAYLAND_SOCKET", "0")
      .env("WAYLAND_DISPLAY", socket)
      .env_remove("NOTIFY_SOCKET");
    let process = alongside().run(&mut command)?;
    let exit = LocalSignals::run(process.exit_descriptor())?;
    let metadata: Box<dyn ClientData> = Box::new(RecoveryClient);
    let client = display.insert_client(server, From::from(metadata))?;

    Ok(RecoveryProcess {
      process,
      exit,
      client: client.id(),
    })
  }
}

impl RecoveryProcess {
  fn observe(&mut self) -> Result<ChildStatus, Never> {
    Ok(match LocalChildren::run(self.process.try_wait()) {
      Ok(None) => ChildStatus::Running,
      Ok(Some(status)) => {
        console_core_logging::debug!("lock recovery screen exited ({status})");
        ChildStatus::Exited
      }
      Err(fault) => match Equality::from(fault.kind() == io::ErrorKind::Interrupted) {
        Equality::Equal => ChildStatus::Running,
        Equality::Unequal => {
          console_core_logging::warn!("could not observe the lock recovery screen: {fault}");
          ChildStatus::Unavailable
        }
      },
    })
  }

  fn signal(&self) -> Result<(), Never> {
    match LocalSignals.kill_if_present(self.exit.as_fd()) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("could not stop lock recovery screen: {fault}"),
    }

    Ok(())
  }

  fn revoke(&self, desktop: &mut Desktop, display: &DisplayHandle) -> Result<(), Never> {
    let Ok(()) = desktop.cancel_lock_recovery(&self.client);
    display
      .backend_handle()
      .kill_client(self.client.clone(), DisconnectReason::ConnectionClosed);

    Ok(())
  }
}
