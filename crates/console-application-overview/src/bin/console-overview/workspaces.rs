//! One latest-value slot per overview. The relay owns capture and reconnect.
use console_core_never::Never;
use console_device_events_client::ipc::{
  DesktopState, DesktopUpdate, Effect, Error, ScopeStatus, SubscriptionService, Trace, Watch,
};
use console_operating_system::latch;
use std::os::fd::OwnedFd;

pub(super) struct Workspaces {
  changes: OwnedFd,
  watch: Watch,
  availability: Availability,
}

#[derive(Clone, Copy)]
enum Availability {
  Offline,
  Following,
}

impl Workspaces {
  pub(super) fn start(relay: &mut impl SubscriptionService) -> Result<Self, Error> {
    let wake = latch::LocalWakeups::run(latch::pipe())?;
    let watch = Watch::session(wake.saying, Trace::Disabled).run(relay)?;
    Ok(Self {
      changes: wake.waiting,
      watch,
      availability: Availability::Offline,
    })
  }

  pub(super) fn wake(&self) -> Result<Option<&OwnedFd>, Never> {
    Ok(match self.watch.status() {
      Ok(ScopeStatus::Finished) => None,
      Ok(ScopeStatus::Running) => Some(&self.changes),
    })
  }

  pub(super) fn take(&mut self) -> Result<Option<DesktopUpdate>, Never> {
    let Ok(()) = latch::LocalWakeups::run(latch::drain(&self.changes));
    let Ok(update) = match self.watch.status() {
      Ok(ScopeStatus::Finished) => Ok(Some(DesktopUpdate::Stale)),
      Ok(ScopeStatus::Running) => self.watch.take_desktop(),
    };
    Ok(match update {
      Some(DesktopUpdate::Fresh(observation)) => {
        self.availability = Availability::Following;
        Some(DesktopUpdate::Fresh(observation))
      }
      Some(DesktopUpdate::Stale) => {
        self.availability = Availability::Offline;
        Some(DesktopUpdate::Stale)
      }
      None => match self.availability {
        Availability::Offline => Some(DesktopUpdate::Stale),
        Availability::Following => None,
      },
    })
  }

  pub(super) fn latest(&mut self) -> Result<Option<DesktopState>, Never> {
    Ok(match self.take() {
      Ok(Some(DesktopUpdate::Fresh(observation))) => Some(observation.state),
      Ok(Some(DesktopUpdate::Stale) | None) => None,
    })
  }
}
