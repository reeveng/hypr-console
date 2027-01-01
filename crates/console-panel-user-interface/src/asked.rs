//! Being asked to stop, as a descriptor a panel loop can watch.

use std::os::fd::OwnedFd;

use console_core_never::Never;

pub fn signal_pipe() -> Result<Option<OwnedFd>, Never> {
  Ok(match console_operating_system_signals::stop_pipe() {
    Ok(reading) => Some(OwnedFd::from(reading)),
    Err(fault) => {
      console_core_logging::warn!("console-panel: could not watch for stop signals: {fault}");
      None
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_signal_pipe_is_not_handed_to_the_programs_a_panel_starts()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(heard) = signal_pipe();
    let hear = heard.ok_or("no pipe to hear a signal on")?;
    let closed_on_exec = console_operating_system_descriptors::inheritance(&hear)?;

    assert!(
      closed_on_exec == console_operating_system_descriptors::Inheritance::CloseOnExec,
      "every app a panel starts would keep this pipe open for its whole life"
    );

    Ok(())
  }
}
