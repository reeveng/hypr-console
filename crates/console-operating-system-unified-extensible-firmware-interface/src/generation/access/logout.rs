//! Cover the old session before stopping any of its programs. Only reset
//! shared memory after all three owners have released it. A failure at any
//! stage ends the session without offering a new login.

use console_core_state_machine::{Never, portable::Effect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Program {
  Worker,
  Terminal,
  Probe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Failure {
  Stop(Program),
  Clients,
  Seat,
  Browser,
}

pub(super) trait SessionCleanup {
  fn cover(&mut self) -> Result<(), Never>;

  fn stop(&mut self, program: Program) -> Result<(), Failure>;

  fn reset_clients(&mut self) -> Result<(), Failure>;

  fn release_seat(&mut self) -> Result<(), Failure>;

  fn scrub_browser(&mut self) -> Result<(), Failure>;

  fn prompt(&mut self) -> Result<(), Never>;
}

#[must_use = "run on the session that owns these programs"]
pub(super) fn logout<Provider: SessionCleanup>() -> impl Effect<(), Failure, Provider> {
  |session: &mut Provider| {
    let Ok(()) = session.cover();

    for program in [Program::Worker, Program::Terminal, Program::Probe] {
      session.stop(program)?;
    }

    session.reset_clients()?;
    session.release_seat()?;
    session.scrub_browser()?;
    let Ok(()) = session.prompt();
    Ok(())
  }
}
