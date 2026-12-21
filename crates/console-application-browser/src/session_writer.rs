//! A single writer publishes the newest pending browser session checkpoint.

use std::io;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

use console_concurrency::{LatestValue, WorkerStopped, Workers};
use console_core_atomic_writes::{Effect, Unwritten};
use console_core_never::Never;
use console_core_places::session::{Sessions, publish};

use crate::renderer::Renderer;
use crate::session;

use super::{Browser, CHROMIUM_WORKER, RESUME, RendererPrograms, SERVO_WORKER, WEBKIT_WORKER};

type Tab = (u32, Renderer, String);

#[derive(Clone, PartialEq, Eq)]
struct Checkpoint {
  default_engine: Renderer,
  active: u32,
  tabs: Vec<Tab>,
}

impl Checkpoint {
  fn from_window(window: &Browser) -> Result<Self, Never> {
    let Ok(tabs) = tabs(window);

    Ok(Self {
      default_engine: window.default_engine,
      active: window.active.id,
      tabs: tabs
        .map(|(id, renderer, address)| (id, renderer, address.to_owned()))
        .collect(),
    })
  }

  fn matches(&self, window: &Browser) -> Result<Change, Never> {
    let Ok(current) = tabs(window);
    let prior = self
      .tabs
      .iter()
      .map(|(id, renderer, address)| (*id, *renderer, address.as_str()));

    Ok(Change::from(
      self.default_engine != window.default_engine
        || self.active != window.active.id
        || !prior.eq(current),
    ))
  }

  fn encode(&self) -> Result<Option<String>, Never> {
    session::encode(
      self.default_engine,
      self.active,
      self
        .tabs
        .iter()
        .map(|(id, renderer, address)| (*id, *renderer, address.as_str()))
        .collect(),
    )
  }
}

fn tabs(window: &Browser) -> Result<impl Iterator<Item = (u32, Renderer, &str)>, Never> {
  Ok(
    std::iter::once(&window.active)
      .chain(&window.background)
      .map(|tab| {
        let current = match tab.opener.as_deref() {
          Some(opener) => opener,
          None => tab.address.as_str(),
        };
        let Ok(address) = session::address(current);

        (tab.id, tab.renderer, address)
      }),
  )
}

enum Change {
  Same,
  Different,
}

impl From<bool> for Change {
  fn from(changed: bool) -> Self {
    match changed {
      true => Self::Different,
      false => Self::Same,
    }
  }
}

struct Write {
  checkpoint: Checkpoint,
  completion: std::sync::mpsc::SyncSender<Outcome>,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
  Published,
  Failed,
}

struct Offered {
  checkpoint: Checkpoint,
  pending: Option<Receiver<Outcome>>,
}

impl Offered {
  fn change(&mut self, window: &Browser) -> Result<Change, WorkerStopped> {
    match self.pending.as_ref().map(Receiver::try_recv) {
      Some(Ok(Outcome::Failed)) => return Ok(Change::Different),
      Some(Err(TryRecvError::Disconnected)) => return Err(WorkerStopped),
      Some(Ok(Outcome::Published)) => self.pending = None,
      Some(Err(TryRecvError::Empty)) | None => {}
    }

    let Ok(difference) = self.checkpoint.matches(window);

    Ok(difference)
  }
}

pub(super) struct SessionWriter {
  offered: Option<Offered>,
  worker: LatestValue<Write>,
}

impl SessionWriter {
  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn start<Pool: Workers<StartError = io::Error>>(
    programs: &RendererPrograms,
    sessions: impl Sessions + Send + 'static,
  ) -> impl Effect<Self, io::Error, Pool> {
    move |workers: &mut Pool| {
      let overrides = [
        (CHROMIUM_WORKER, &programs.chromium),
        (SERVO_WORKER, &programs.servo),
        (WEBKIT_WORKER, &programs.webkit),
      ]
      .into_iter()
      .filter_map(|(flag, path)| {
        let file = path.as_deref()?;

        file
          .to_str()
          .map(|text| [flag.spelling.to_owned(), text.to_owned()])
      })
      .flatten()
      .collect();

      Self::with_sessions(overrides, sessions, workers)
    }
  }

  fn with_sessions(
    overrides: Vec<String>,
    mut sessions: impl Sessions + Send + 'static,
    workers: &mut impl Workers<StartError = io::Error>,
  ) -> io::Result<Self> {
    let mut writer = Saved {
      encoded: None,
      overrides,
    };
    let worker = LatestValue::start(
      "browser session writer".to_owned(),
      move |Write {
              checkpoint,
              completion,
            }| {
        let outcome = match writer.publish(&checkpoint, &mut sessions) {
          Ok(()) => Outcome::Published,
          Err(fault) => {
            console_core_logging::warn!(
              "console-application-browser: saving the open tabs: {fault}"
            );
            Outcome::Failed
          }
        };
        let _superseded_or_closed = completion.try_send(outcome);

        Ok(())
      },
    )
    .run(workers)?;

    Ok(Self {
      offered: None,
      worker,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn remember(window: &Browser) -> impl Effect<(), WorkerStopped, Self> {
    move |writer: &mut Self| {
      let change = match &mut writer.offered {
        Some(prior) => prior.change(window)?,
        None => Change::Different,
      };

      match change {
        Change::Same => Ok(()),
        Change::Different => {
          let Ok(newest) = Checkpoint::from_window(window);
          writer.offer(newest)
        }
      }
    }
  }

  fn offer(&mut self, checkpoint: Checkpoint) -> Result<(), WorkerStopped> {
    let (completion, pending) = sync_channel(1);
    self.worker.submit(Write {
      checkpoint: checkpoint.clone(),
      completion,
    })?;
    self.offered = Some(Offered {
      checkpoint,
      pending: Some(pending),
    });
    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn close<Executor: Workers>(self) -> impl Effect<(), Never, Executor> {
    move |workers: &mut Executor| {
      match self.worker.drain().run(workers) {
        Ok(()) => {}
        Err(_defect) => {
          console_core_logging::warn!("console-application-browser: session writer failed")
        }
      }

      Ok(())
    }
  }
}

struct Saved {
  encoded: Option<String>,
  overrides: Vec<String>,
}

impl Saved {
  fn publish(
    &mut self,
    checkpoint: &Checkpoint,
    sessions: &mut impl Sessions,
  ) -> Result<(), Unwritten> {
    let Ok(text) = checkpoint.encode();
    let encoded = match text {
      Some(serialized) => serialized,
      None => return Ok(()),
    };

    match self.encoded.as_deref() {
      Some(prior) => match Change::from(prior != encoded) {
        Change::Same => return Ok(()),
        Change::Different => {}
      },
      None => {}
    }

    let mut arguments = vec![RESUME.spelling, encoded.as_str()];
    arguments.extend(self.overrides.iter().map(String::as_str));
    self.encoded = None;
    publish(env!("CARGO_PKG_NAME"), &arguments).run(sessions)?;
    self.encoded = Some(encoded);

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use std::error::Error;
  use std::path::PathBuf;
  use std::sync::mpsc::SyncSender;

  use console_core_time::Duration;

  use super::*;

  enum NextWrite {
    Fail,
    Publish,
  }

  struct TestSessions {
    next: NextWrite,
    written: SyncSender<Vec<String>>,
  }

  impl Sessions for TestSessions {
    fn publish(&mut self, application: &str, arguments: &[&str]) -> Result<(), Unwritten> {
      assert_eq!(application, "console-application-browser");

      match std::mem::replace(&mut self.next, NextWrite::Publish) {
        NextWrite::Fail => Err(Unwritten::Naming(
          PathBuf::from("browser-session"),
          io::Error::other("could not sync the directory"),
        )),
        NextWrite::Publish => {
          let _test_may_have_ended = self
            .written
            .try_send(arguments.iter().map(|arg| (*arg).to_owned()).collect());

          Ok(())
        }
      }
    }

    fn arguments(&mut self, _pid: u32, _application: &str) -> Result<Option<Vec<String>>, Never> {
      Ok(None)
    }

    fn forget(&mut self) -> Result<(), Never> {
      Ok(())
    }
  }

  #[test]
  fn a_failed_write_can_be_retried_and_the_pending_checkpoint_drains_on_close()
  -> Result<(), Box<dyn Error>> {
    let (written, records) = sync_channel(1);
    let mut writer = SessionWriter::with_sessions(
      vec![CHROMIUM_WORKER.spelling.to_owned(), "/renderer".to_owned()],
      TestSessions {
        next: NextWrite::Fail,
        written,
      },
      &mut console_concurrency::HostWorkers,
    )?;
    let checkpoint = Checkpoint {
      default_engine: Renderer::Chromium,
      active: 2,
      tabs: vec![
        (
          2,
          Renderer::Chromium,
          "https://example.org/active".to_owned(),
        ),
        (1, Renderer::WebKit, "https://example.org/first".to_owned()),
      ],
    };
    let bound = Duration::from_secs(2);
    let stopped = |WorkerStopped| io::Error::other("session writer stopped");

    writer.offer(checkpoint.clone()).map_err(stopped)?;
    let receiver = writer
      .offered
      .as_ref()
      .and_then(|offer| offer.pending.as_ref())
      .ok_or("missing checkpoint")?;
    let outcome = receiver.recv_timeout(bound)?;
    assert_eq!(outcome, Outcome::Failed);
    writer.offer(checkpoint).map_err(stopped)?;
    let Ok(()) = console_concurrency::HostWorkers::run(writer.close());

    let arguments = records.recv_timeout(bound)?;
    let (flag, encoded, worker, path) = match arguments.as_slice() {
      [flag, encoded, worker, path] => (flag, encoded, worker, path),
      _unexpected => return Err(Box::from("unexpected resume arguments")),
    };
    assert_eq!(flag, RESUME.spelling);
    assert_eq!(worker, CHROMIUM_WORKER.spelling);
    assert_eq!(path, "/renderer");
    let Ok(decoded) = session::Window::parse(encoded);
    let restored = decoded.ok_or("could not restore the saved tab list")?;
    assert_eq!(restored.active, 1);
    assert_eq!(restored.default_engine, Renderer::Chromium);

    Ok(())
  }
}
