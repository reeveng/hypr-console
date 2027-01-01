//! Own the selected tab's watch process on a worker that coalesces tab changes.

use std::io;
use std::path::PathBuf;

use console_operating_system_workers::{LatestValue, WorkerStopped};
use console_core_never::Never;
use console_operating_system::program_lifetime::BoundToParent;
use console_operating_system::program_runtime::commands::{Linux, Timing, alongside_process};
use console_program_runtime::Effect;
use console_program_runtime::commands::{Invocation, Streams};

use crate::page::Watch;

#[derive(Default)]
pub(crate) struct Watches {
  worker: Option<LatestValue<Option<Watch>>>,
}

impl Watches {
  fn start() -> io::Result<LatestValue<Option<Watch>>> {
    let mut running = Running::Idle;
    crate::background_work::PROCESS_JOBS.run(LatestValue::start(
      String::from("panel tab watch"),
      move |selected| running.select(selected),
    ))
  }

  pub(crate) fn select(&mut self, watch: Option<&Watch>) -> Result<(), Never> {
    match self.submit(watch) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-panel: could not queue a tab watch: {fault}")
      }
    }

    Ok(())
  }

  fn submit(&mut self, watch: Option<&Watch>) -> io::Result<()> {
    let worker = match (&mut self.worker, watch) {
      (Some(worker), _) => worker,
      (None, None) => return Ok(()),
      (empty @ None, Some(_)) => {
        let started = Self::start()?;
        empty.insert(started)
      }
    };

    let submitted = worker.submit(watch.cloned());
    self.check_submission(submitted)
  }

  fn check_submission(&mut self, submitted: Result<(), WorkerStopped>) -> io::Result<()> {
    match submitted {
      Ok(()) => Ok(()),
      Err(WorkerStopped) => {
        self.worker = None;
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
      }
    }
  }
}

impl Drop for Watches {
  fn drop(&mut self) {
    match self.worker.take() {
      Some(mut worker) => {
        let Ok(()) = worker.clear_pending();

        match worker.close() {
          Ok(()) => {}
          Err(fault) => {
            console_core_logging::warn!("console-panel: the tab watch worker stopped: {fault:?}")
          }
        }
      }
      None => {}
    }
  }
}

enum Running {
  Idle,
  Watching {
    watch: Watch,
    _process: BoundToParent,
  },
}

impl Running {
  fn arguments(&self) -> Result<Option<&[String]>, Never> {
    Ok(match self {
      Self::Idle => None,
      Self::Watching { watch, .. } => Some(watch.arguments.as_slice()),
    })
  }

  fn select(&mut self, selected: Option<Watch>) -> Result<(), Never> {
    let Ok(current) = self.arguments();

    match current.cmp(&selected.as_ref().map(|watch| watch.arguments.as_slice())) {
      std::cmp::Ordering::Equal => return Ok(()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
    }

    *self = Self::Idle;

    match selected {
      Some(watch) => {
        let Ok(next) = Self::start(watch);
        *self = next;
      }
      None => {}
    }

    Ok(())
  }

  fn start(watch: Watch) -> Result<Self, Never> {
    let (program, rest) = match watch.arguments.split_first() {
      Some(words) => words,
      None => return Ok(Self::Idle),
    };
    let invocation = Invocation {
      program: PathBuf::from(program),
      arguments: rest.to_vec(),
    };
    let Ok(mut platform) = Linux::new(Timing::Background);

    Ok(
      match alongside_process(&invocation, Streams::QUIET).run(&mut platform) {
        Ok(process) => Self::Watching {
          watch,
          _process: process,
        },
        Err(fault) => {
          console_core_logging::warn!("console-panel: {program}: {fault}");
          Self::Idle
        }
      },
    )
  }
}
