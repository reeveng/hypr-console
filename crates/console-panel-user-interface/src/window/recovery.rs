//! Adapt a document's event loop to the typed recovery service.

use super::{Document, Session, Surface, SurfaceError, Wake, session::Arguments, wait_for_input};
use console_core_never::Never;
use console_device_locations::session::LocalSessions;
use console_core_time::Duration;
use console_notifications_client::{Application, LocalNotifications, notify};
use console_operating_system::recovery::Participant;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};

pub(super) struct Driver(Option<Participant>);

pub(super) fn failed<App: Document>(
  _: &App,
  message: &str,
  fault: io::Error,
) -> Result<(), Never> {
  console_core_logging::warn!("{}: {message}: {fault}", App::TITLE);
  LocalNotifications::run(notify(Application(App::TITLE), message, None))
}

impl Driver {
  pub(super) fn open() -> Result<Self, Never> {
    Ok(Self(match Participant::register() {
      Ok(endpoint) => Some(endpoint),
      Err(fault) => {
        console_core_logging::warn!("registering for session checkpoints: {fault}");
        None
      }
    }))
  }

  pub(super) fn wait(
    &self,
    drawing: &mut Surface,
    clipboard: Option<BorrowedFd<'_>>,
    timeout: Option<Duration>,
  ) -> Result<Wake, SurfaceError> {
    match (&self.0, clipboard) {
      (Some(endpoint), Some(fd)) => wait_for_input(drawing, &[fd, endpoint.as_fd()], timeout),
      (Some(endpoint), None) => wait_for_input(drawing, &[endpoint.as_fd()], timeout),
      (None, fd) => wait_for_input(drawing, fd.as_slice(), timeout),
    }
  }

  pub(super) fn turn(
    &self,
    app: &mut impl Document,
    session: &mut Session,
  ) -> Result<Option<Duration>, Never> {
    let Ok(position) = app.position();
    let Ok(()) = session.report(position.clone());
    let Ok(value) = app.snapshot();
    let item = app.recovery();

    let result = match item.update(value) {
      Ok(()) => {
        let confirmation = session.prepare(Arguments(position));
        item.turn_with(self.0.as_ref(), move || LocalSessions::run(confirmation))
      }
      Err(fault) => Err(fault),
    };

    match result {
      Ok(()) => {}
      Err(fault) => {
        let Ok(()) = failed(app, "Recovery copy out of date", fault);
      }
    }

    app.recovery().delay()
  }

  pub(super) fn finish(&self, app: &mut impl Document) -> Result<(), Never> {
    match app.recovery().flush() {
      Ok(_) => Ok(()),
      Err(fault) => failed(app, "Recovery copy out of date", fault),
    }
  }
}
