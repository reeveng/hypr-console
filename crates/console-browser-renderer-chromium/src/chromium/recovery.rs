//! Replay a direct web download in a fresh, script-disabled Chromium context.
//! Do not save the browser profile, cookies, credentials, or a request body.
//! Accept only a download with the original name and publish under its old ID.
use super::{
  DebuggingTransport, DevtoolsEvent, Diagnostics, DownloadEnd, LocalDebuggingTransport, Message,
  Pipe, completion_time, invalid, open_target_in_context,
};
use console_browser_downloads::{
  Id, LocalDownloads, Name, Staging, folder, publish, source_site, stored,
};
use console_browser_renderer::Effect;
use console_core_atomic_writes::{LocalFiles, rename_without_overwriting};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;
use console_operating_system_linux::program_runtime::background_job::queue;
use console_operating_system_wall_clock_local::SystemWallClock;
use console_program_contract::background_job::Work;
use serde_json::{Value, json};
use std::io;
use std::path::Path;

#[must_use]
pub(super) fn address(url: &str) -> Result<Option<&str>, Never> {
  let link = url.split('#').next().and_then(|link| {
    let rest = link
      .strip_prefix("https://")
      .or_else(|| link.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?']).next()?;
    (!authority.is_empty()
      && !authority.contains('@')
      && !link.contains(['\\', '\n', '\r', '\0']))
    .then_some(link)
  });
  Ok(link)
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn run(token: &str) -> impl Effect<(), io::Error, LocalDownloads> {
  move |downloads: &mut LocalDownloads| {
    let entry = queue::worker(token)?;
    let (original, link, filename) = match entry.work {
      Work::BrowserDownload {
        id,
        address,
        filename,
      } => (id, address, filename),
      Work::Artwork { .. }
      | Work::File { .. }
      | Work::AnalyzeMusic
      | Work::Download { .. }
      | Work::ConvertMusic
      | Work::DictationModel
      | Work::DictationEngine
      | Work::Install { .. } => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
    };
    let id = Id::parse(&original).map_err(io::Error::other)?;
    let Ok(direct) = address(&link);
    let url = direct.ok_or(io::ErrorKind::InvalidInput)?;
    let root = folder().run(downloads)?;

    match stored(&root, &id).run(downloads) {
      Ok(Some(_)) => return Ok(()),
      Ok(None) => return Err(io::Error::from(io::ErrorKind::AlreadyExists)),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => {}
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
      },
    }

    let stage = Staging::new(&root).run(downloads)?;
    let profile = Staging::new(&root).run(downloads)?;
    let mut pipe = LocalDebuggingTransport::run(Pipe::start(
      profile.as_ref().to_owned(),
      Diagnostics::Disabled,
    ))?;
    let Ok(name) = Name::suggested(&filename);
    let result = fetch(&mut pipe, stage.as_ref(), url, &name);

    match LocalDebuggingTransport::run(pipe.close()) {
      Ok(()) => {}
      Err(fault) => console_core_logging::debug!("closing download browser: {fault}"),
    }

    let new = result?;
    let directory = stage.as_ref();
    LocalFiles::run(rename_without_overwriting(
      &directory.join(new),
      &directory.join(&id),
    ))?;
    let Ok(site) = source_site(url);
    let time = completion_time().run(&mut &SystemWallClock)?;
    publish(directory, &id, &name, site, time).run(downloads)
  }
}

fn fetch(pipe: &mut Pipe, directory: &Path, url: &str, name: &Name) -> io::Result<Id> {
  let mut host = LocalDebuggingTransport;
  let created = pipe
    .call(
      None,
      "Target.createBrowserContext",
      json!({"disposeOnDetach":true}),
    )
    .run(&mut host)?;
  let context = created
    .get("browserContextId")
    .and_then(Value::as_str)
    .ok_or_else(|| invalid("missing download context"))?;
  let (_target, session) = open_target_in_context(pipe, context)?;
  pipe
    .call(
      Some(&session),
      "Emulation.setScriptExecutionDisabled",
      json!({"value":true}),
    )
    .run(&mut host)?;
  let path = directory.to_str().ok_or(io::ErrorKind::InvalidInput)?;
  pipe.call(None,"Browser.setDownloadBehavior",json!({"behavior":"allowAndName","downloadPath":path,"eventsEnabled":true,"browserContextId":context})).run(&mut host)?;
  let reply = pipe
    .call(Some(&session), "Page.navigate", json!({"url":url}))
    .run(&mut host)?;

  match reply.get("isDownload").and_then(Value::as_bool) {
    Some(false) => return Err(invalid("the address no longer starts a download")),
    Some(true) | None => {}
  }

  let Ok(initial) = Transfer::initialize(name, None);

  iterate(
    (initial.state, pipe, &mut host),
    |(state, pipe_2, host_2)| {
      let message = match pipe_2.pending.pop_front() {
        Some(message) => message,
        None => {
          let Ok(start) = host_2.now();
          let deadline = match start.checked_add(Duration::from_secs(120)) {
            Some(deadline) => deadline,
            None => return Ok(Step::Halt(Err(io::Error::from(io::ErrorKind::TimedOut)))),
          };

          match pipe_2.read(deadline).run(host_2) {
            Ok(message) => message,
            Err(fault) => return Ok(Step::Halt(Err(fault))),
          }
        }
      };
      let event = match message {
        Message::PageEvent(_, event) | Message::Event(event) => event,
        Message::Ignored | Message::Reply(_) => return Ok(Step::Again((state, pipe_2, host_2))),
      };
      let Ok(next) = Transfer::handle(state, event);
      Ok(match next.effect {
        Some(Finish::Publish(id)) => Step::Halt(Ok(id)),
        Some(Finish::Reject) => Step::Halt(Err(invalid("browser download changed or failed"))),
        None => Step::Again((next.state, pipe_2, host_2)),
      })
    },
  )
  .map_err(io::Error::other)?
}

struct Transfer;

enum State {
  Starting(String),
  Receiving(Id),
  Ended,
}

enum Finish {
  Publish(Id),
  Reject,
}

impl EffectDependencies for Finish {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem])
  }
}

impl SingleEffectMachine for Transfer {
  type State = State;
  type Input = Name;
  type Request = DevtoolsEvent;
  type Effect = Finish;

  fn initialize(
    name: &Name,
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Finish>, Never> {
    let Ok(filename) = name.as_str();
    Ok(SingleTransition {
      state: State::Starting(filename.to_owned()),
      effect: None,
    })
  }

  fn handle(
    state: State,
    event: DevtoolsEvent,
  ) -> Result<SingleTransition<State, Finish>, Never> {
    let (state_2, effect) = match (state, event) {
      (State::Starting(name), DevtoolsEvent::DownloadStarted(id, download)) => {
        let Ok(found) = download.name.as_str();

        match found.cmp(&name) {
          std::cmp::Ordering::Equal => (State::Receiving(id), None),
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
            (State::Ended, Some(Finish::Reject))
          }
        }
      }
      (State::Receiving(current), DevtoolsEvent::DownloadEnded(id, outcome)) => {
        match current.cmp(&id) {
          std::cmp::Ordering::Equal => {
            let finish = match outcome {
              DownloadEnd::Completed => Finish::Publish(id),
              DownloadEnd::Canceled => Finish::Reject,
            };
            (State::Ended, Some(finish))
          }
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
            (State::Receiving(current), None)
          }
        }
      }
      (unchanged, _) => (unchanged, None),
    };
    Ok(SingleTransition {
      state: state_2,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn credentials_local_data_and_temporary_browser_handles_are_never_saved() {
    for link in [
      "file:///etc/hosts",
      "data:,text",
      "blob:https://example.org/a",
      "https://me:password@example.org/test",
      "javascript:alert(1)",
    ] {
      assert_eq!(address(link), Ok(None));
    }

    assert_eq!(
      address("https://example.org/a#private"),
      Ok(Some("https://example.org/a"))
    );
  }
}
