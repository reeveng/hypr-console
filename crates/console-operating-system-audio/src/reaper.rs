//! Reap a cue child without blocking playback requests.

use console_core_state_machine::Never;
use console_program_lifetime::Detached;

#[cfg(not(target_os = "linux"))]
use console_program_lifetime::LocalChildren;

#[cfg(target_os = "linux")]
pub fn reap_cue_background(child: Detached) -> Result<(), Never> {
  console_operating_system_linux::program_runtime::commands::reap_in_background(child)
}

#[cfg(not(target_os = "linux"))]
pub fn reap_cue_background(child: Detached) -> Result<(), Never> {
  use console_core_time::Duration;
  use std::sync::OnceLock;
  use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};

  use console_program_lifetime::Still;
  use console_program_lifetime::threads::{LocalThreads, let_go, spawn};

  static REAPER: OnceLock<Option<SyncSender<Detached>>> = OnceLock::new();
  let worker = REAPER.get_or_init(|| {
    let (send, receive) = sync_channel::<Detached>(64);
    let started = LocalThreads::run(spawn(std::thread::Builder::new(), move || {
      let mut children = Vec::new();

      loop {
        let arrival = match children.is_empty() {
          true => receive.recv().map_err(|_| RecvTimeoutError::Disconnected),
          false => receive.recv_timeout(Duration::from_millis(100)),
        };
        match arrival {
          Ok(child) => children.push(child),
          Err(RecvTimeoutError::Timeout) => {}
          Err(RecvTimeoutError::Disconnected) => return,
        }
        children.retain_mut(|child| {
          let Ok(still) = LocalChildren::run(child.still());
          still == Still::Running
        });
      }
    }));

    match started {
      Ok(worker) => {
        let Ok(()) = let_go(worker);
        Some(send)
      }
      Err(fault) => {
        console_core_logging::warn!("could not start cue reaper: {fault}");
        None
      }
    }
  });
  let mut remaining = match worker {
    Some(worker) => match worker.send(child) {
      Ok(()) => return Ok(()),
      Err(stopped) => stopped.0,
    },
    None => child,
  };
  match LocalChildren::run(remaining.wait()) {
    Ok(_) => {}
    Err(fault) => console_core_logging::warn!("could not reap cue playback: {fault}"),
  }

  Ok(())
}
