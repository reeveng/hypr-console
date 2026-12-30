//! A page's CPU override does not reach a worker or a frame in another process.
//! Keep each child paused until Chromium confirms its own policy. Handle these
//! replies on the pipe since navigation can itself be waiting on the child.

//! Chromium attaches shared and service workers to the browser itself.

use super::{DebuggingTransport, LocalDebuggingTransport, Message, Pipe, Reply, invalid};
use console_core_never::Never;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
  Limit,
  WatchChildren,
  Resume,
}

impl Step {
  fn command(self) -> Result<(&'static str, Value), Never> {
    Ok(match self {
      Self::Limit => (
        "Emulation.setHardwareConcurrencyOverride",
        json!({"hardwareConcurrency": 4}),
      ),
      Self::WatchChildren => (
        "Target.setAutoAttach",
        json!({
          "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true,
          "filter": [{"type": "iframe"}, {"type": "worker"}]
        }),
      ),
      Self::Resume => ("Runtime.runIfWaitingForDebugger", json!({})),
    })
  }
}

pub(super) fn watch_browser(pipe: &mut Pipe) -> io::Result<()> {
  LocalDebuggingTransport::run(pipe.call(
    None,
    "Target.setAutoAttach",
    json!({
      "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true,
      "filter": [{"type": "shared_worker"}, {"type": "service_worker"}]
    }),
  ))?;
  Ok(())
}

pub(super) fn install(pipe: &mut Pipe, session: &str) -> io::Result<()> {
  for step in [Step::Limit, Step::WatchChildren] {
    let Ok((method, params)) = step.command();
    LocalDebuggingTransport::run(pipe.call(Some(session), method, params))?;
  }

  Ok(())
}

#[derive(Default)]
pub(super) struct Children {
  pending: HashMap<String, (u64, Step)>,
}

impl Children {
  fn acknowledged(&mut self, session: &str, id: u64) -> Result<Option<Step>, Never> {
    let acknowledged = self
      .pending
      .get(session)
      .copied()
      .and_then(|(expected, step)| (expected == id).then_some(step));

    match acknowledged {
      Some(step) => {
        self.pending.remove(session);
        Ok(Some(step))
      }
      None => Ok(None),
    }
  }
}

impl Pipe {
  pub(super) fn child_target(
    &mut self,
    envelope: &Map<String, Value>,
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<Message> {
    let (params, child) = Self::child_target_params(envelope)?;

    match params.get("waitingForDebugger").and_then(Value::as_bool) {
      Some(true) => self.configure_child(child, Step::Limit, transport)?,
      Some(false) => {}
      None => {
        self.children.pending.remove(child);
      }
    }

    Ok(Message::Ignored)
  }

  fn child_target_params(envelope: &Map<String, Value>) -> io::Result<(&Value, &str)> {
    let params = envelope
      .get("params")
      .ok_or_else(|| invalid("Missing target details"))?;
    let child = params
      .get("sessionId")
      .and_then(Value::as_str)
      .ok_or_else(|| invalid("Missing target session"))?;
    Ok((params, child))
  }

  fn configure_child(
    &mut self,
    session: &str,
    step: Step,
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<()> {
    let Ok((method, params)) = step.command();
    let id = self.send_with(Some(session), method, params, transport)?;
    self.children.pending.insert(session.to_owned(), (id, step));
    Ok(())
  }

  pub(super) fn child_reply(
    &mut self,
    reply: Reply,
    transport: &mut impl DebuggingTransport,
  ) -> io::Result<Message> {
    let session = match reply.session.as_deref() {
      Some(session) => session,
      None => return Ok(Message::Reply(reply)),
    };
    let Ok(step) = self.children.acknowledged(session, reply.id);
    let next = match step {
      None => return Ok(Message::Reply(reply)),
      Some(Step::Limit) => Step::WatchChildren,
      Some(Step::WatchChildren) => Step::Resume,
      Some(Step::Resume) => return Ok(Message::Ignored),
    };

    match &reply.body {
      super::ReplyBody::Result(_) => self.configure_child(session, next, transport)?,
      super::ReplyBody::Error(_) | super::ReplyBody::Missing => console_core_logging::debug!("Chromium child privacy policy failed at {step:?}"),
    }

    Ok(Message::Ignored)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn stale_and_unrelated_replies_do_not_release_a_paused_worker() {
    let mut children = Children::default();
    children.pending.insert("one".to_owned(), (7, Step::Limit));
    children
      .pending
      .insert("two".to_owned(), (9, Step::WatchChildren));
    assert_eq!(children.acknowledged("two", 7), Ok(None));
    assert_eq!(children.acknowledged("one", 6), Ok(None));
    assert_eq!(children.acknowledged("one", 7), Ok(Some(Step::Limit)));
    assert_eq!(children.acknowledged("one", 7), Ok(None));
    assert_eq!(
      children.acknowledged("two", 9),
      Ok(Some(Step::WatchChildren))
    );
  }
}
