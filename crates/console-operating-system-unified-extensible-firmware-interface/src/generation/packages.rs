//! The launcher edits the installed slot. A live task owns a private code
//! page and doesn't read that slot again until the next launch.
use super::{
  Action, Never, Session, SessionFiles, line,
  shortcuts::{Mutation, PackageAction},
};
use crate::display::FirmwareDisplay;
use crate::userspace::scheduled::probe::{Change, Live, Package};
use console_application_native_launcher::{
  desktop::{Modal, Paint},
  output::{self, Output},
};

impl<S: SessionFiles> Session<'_, S> {
  #[cfg(feature = "test-program")]
  pub(super) fn run_test_program(&mut self) -> Result<Action, Never> {
    let Ok(()) = self.execute_test();
    Ok(Action::Continue)
  }

  #[cfg(feature = "test-program")]
  fn execute_test(&mut self) -> Result<(), Never> {
    let mut page = [0; 4096];
    let fixture = match self.runtime.configuration.test_program(&mut page) {
      Ok(program) => program,
      Err(_invalid) => {
        return line(format_args!(
          "Native test failed: missing or invalid program"
        ));
      }
    };
    let Ok((memory, stack)) = self.runtime.browser.execution();
    self_test(memory, stack, fixture)
  }

  pub(super) fn packages(&mut self, action: PackageAction) -> Result<Action, Never> {
    let Ok(()) = match action {
      PackageAction::List => self.list_packages(),
      PackageAction::Resume => self.probe(),
      PackageAction::Close => return self.close_probe(),
      PackageAction::Change(change) => self.mutate(change),
    };
    Ok(Action::Continue)
  }

  pub(super) fn close_probe(&mut self) -> Result<Action, Never> {
    let live = match self.probe.take() {
      Some(live) => live,
      None => return Ok(Action::Continue),
    };

    match live.close() {
      Ok(()) => {
        let Ok(()) = line(format_args!("Probe closed"));
        Ok(Action::Continue)
      }
      Err(_cleanup) => {
        let Ok(()) = line(format_args!("Probe cleanup failed"));
        Ok(Action::Exit)
      }
    }
  }

  fn mutate(&mut self, action: Mutation) -> Result<(), Never> {
    let change = match (action, &self.probe) {
      (Mutation::Install, _) => Change::Install,
      (Mutation::Update, _) => Change::Update,
      (Mutation::Uninstall, None) => Change::Uninstall,
      (Mutation::Uninstall, Some(_)) => {
        return line(format_args!("Close Probe before removing it"));
      }
    };
    self.publish(change)
  }

  fn publish(&mut self, mutation: Change) -> Result<(), Never> {
    match self.runtime.configuration.change(mutation) {
      Ok(_) => line(format_args!("Package change pending")),
      Err(_unconfirmed) => line(format_args!("Package change unconfirmed. Reopen the list")),
    }
  }

  pub(super) fn list_packages(&mut self) -> Result<(), Never> {
    let actions = match self.runtime.configuration.installed() {
      Ok(Package::Empty) => "I: Install Probe",
      Ok(Package::First) => "P: Probe v1 | U: Update | X: Close | R: Remove",
      Ok(Package::Second) => "P: Probe v2 | X: Close | R: Remove",
      Err(_unreadable) => "Package unavailable",
    };
    let Ok(shown) = FirmwareDisplay.paint(Paint::Modal(Modal::Packages(actions)));
    let Ok(()) = output::notice(
      &mut FirmwareDisplay,
      shown,
      format_args!("C: Calculator | L: Packages | Esc: Exit"),
    );
    output::notice(&mut FirmwareDisplay, shown, format_args!("{actions}"))
  }

  fn probe(&mut self) -> Result<(), Never> {
    let Ok((memory, stack)) = self.runtime.browser.execution();

    let live = match &mut self.probe {
      Some(running) => running,
      None => match launch(&mut self.runtime.configuration, memory) {
        Ok(started) => self.probe.insert(started),
        Err(failure) => return failure.report(),
      },
    };
    resume(live, stack)
  }
}

enum LaunchFailure {
  Unavailable,
  Empty,
  Failed,
}

impl LaunchFailure {
  fn report(self) -> Result<(), Never> {
    match self {
      Self::Unavailable => line(format_args!("Package unavailable")),
      Self::Empty => line(format_args!("Probe not installed")),
      Self::Failed => line(format_args!("Probe launch failed")),
    }
  }
}

fn launch(
  files: &mut impl SessionFiles,
  memory: &mut super::Reserved,
) -> Result<Live, LaunchFailure> {
  let package = files
    .installed()
    .map_err(|_unreadable| LaunchFailure::Unavailable)?;

  match package {
    Package::Empty => Err(LaunchFailure::Empty),
    Package::First | Package::Second => {
      Live::launch(memory, package).map_err(|_launch| LaunchFailure::Failed)
    }
  }
}

fn resume(live: &mut Live, stack: super::Address) -> Result<(), Never> {
  match live.resume(stack) {
    Ok(version) => line(format_args!("Probe running v{version}")),
    Err(_stopped) => line(format_args!("Probe stopped responding")),
  }
}

#[cfg(feature = "test-program")]
fn self_test(
  memory: &mut super::Reserved,
  stack: super::Address,
  fixture: crate::userspace::scheduled::probe::fixture::Program<'_>,
) -> Result<(), Never> {
  match Live::test(memory, stack, fixture) {
    Ok(status) => line(format_args!("Native test exit {status}")),
    Err(error) => line(format_args!("Native test failed: {error}")),
  }
}
