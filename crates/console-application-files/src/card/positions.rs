//! Files describes the safe launch arguments. The shared writer handles
//! coalescing, revision order, publication and lifecycle acknowledgments.

use console_operating_system_workers::HostWorkers;
use console_core_never::Never;
use console_device_locations::session::LocalSessions;
use console_operating_system::recovery::Listener;
use console_panel_user_interface::window::{
  Policy,
  session::{Arguments, Background, Submission},
};

pub(super) struct PositionWriter(Option<Background<String>>);

#[derive(Clone, Default)]
pub(super) struct Address(Option<Submission<String>>);

impl Address {
  pub(super) fn save(&self, revision: u64, view: String) -> Result<(), Never> {
    let offered = match &self.0 {
      Some(target) => target.offer(revision, (view.len() < 65_536).then_some(view)),
      None => Err(console_operating_system_workers::WorkerStopped),
    };

    match offered {
      Ok(()) => {}
      Err(console_operating_system_workers::WorkerStopped) => {
        console_core_logging::warn!("files: the position writer is unavailable")
      }
    }

    Ok(())
  }
}

impl PositionWriter {
  pub(super) fn start() -> Result<Self, Never> {
    let writer = Background::start(
      crate::COMMAND.name,
      LocalSessions,
      &mut HostWorkers::default(),
      |view: &String| {
        Ok((
          Arguments(vec![
            crate::session::RESUME.spelling.to_owned(),
            view.clone(),
          ]),
          Policy::Reopen,
        ))
      },
    );
    Ok(Self(match writer {
      Ok(owner) => Some(owner),
      Err(fault) => {
        console_core_logging::warn!("files: starting the position writer: {fault}");
        None
      }
    }))
  }

  pub(super) fn listen(&self) -> Result<Option<Listener>, Never> {
    Ok(match self.0.as_ref().map(Background::listen).transpose() {
      Ok(listener) => listener,
      Err(fault) => {
        console_core_logging::warn!("files: registering for checkpoints: {fault}");
        None
      }
    })
  }

  pub(super) fn address(&self) -> Result<Address, Never> {
    let Ok(endpoint) = self.0.as_ref().map(Background::submission).transpose();
    Ok(Address(endpoint))
  }

  pub(super) fn close(&self) -> Result<(), Never> {
    match &self.0 {
      Some(writer) => writer.close(),
      None => Ok(()),
    }
  }
}
