//! Replay a direct web download in a fresh, script-disabled Chromium context.
//! Do not save the browser profile, cookies, credentials, or a request body.
//! Accept only a download with the original name and publish under its old ID.
use super::{
  Chromium, DebuggingTransport, DevtoolsEvent, Diagnostics, DownloadEnd, DownloadEvent,
  LocalDebuggingTransport, Message, Pipe, completion_time, create_context, invalid,
  open_target_in_context,
};
use console_browser_downloads::{
  Id, LocalDownloads, Name, Staging, folder, publish, source_site, stored,
};
use console_browser_renderer::Effect;
use console_browser_renderer::privacy::{self, Retention};
use console_operating_system_atomic_writes::{LocalFiles, rename_without_overwriting};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;
use console_operating_system::program_runtime::background_job::queue;
use console_operating_system::wall_clock::SystemWallClock;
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
    let Ok(retention) = privacy::retention(link);

    match retention {
      Retention::Omit => None,
      Retention::Restore => match authority {
        "" => None,
        _ => (!link.contains(['\\', '\n', '\r', '\0'])).then_some(link),
      },
    }
  });
  Ok(link)
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn run(token: &str) -> impl Effect<(), io::Error, LocalDownloads> {
  move |downloads: &mut LocalDownloads| {
    let entry = queue::worker(token)?;
    let retry = Retry::for_work(entry.work)?;
    let root = folder().run(downloads)?;

    retry.resume(&root, downloads)
  }
}

struct Retry {
  id: Id,
  url: String,
  name: Name,
}

impl Retry {
  fn for_work(work: Work) -> io::Result<Self> {
    let (original, link, filename) = match work {
      Work::Download(console_program_contract::background_job::DownloadJob::Browser {
        id,
        address,
        filename,
      }) => (id, address, filename),
      Work::Artwork { .. }
      | Work::File { .. }
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::AnalyzeMusic)
      | Work::Download(console_program_contract::background_job::DownloadJob::Media { .. })
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::ConvertMusic)
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationModel)
      | Work::BuiltIn(console_program_contract::background_job::BuiltInJob::DictationEngine)
      | Work::Install { .. } => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
    };
    let id = Id::parse(&original).map_err(io::Error::other)?;
    let Ok(direct) = address(&link);
    let url = direct.ok_or(io::ErrorKind::InvalidInput)?;
    let Ok(name) = Name::suggested(&filename);

    Ok(Self {
      id,
      url: url.to_owned(),
      name,
    })
  }

  fn resume(&self, root: &Path, downloads: &mut LocalDownloads) -> io::Result<()> {
    match stored(root, &self.id).run(downloads) {
      Ok(Some(_saved)) => return Ok(()),
      Ok(None) => return Err(io::Error::from(io::ErrorKind::AlreadyExists)),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => {}
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
      },
    }

    self.download(root, downloads)
  }

  fn download(&self, root: &Path, downloads: &mut LocalDownloads) -> io::Result<()> {
    let profile = Staging::new(root).run(downloads)?;
    let (stage, new) = self.retrieve(profile.as_ref())?;
    self.save(stage.as_ref(), new, downloads)
  }

  fn retrieve(&self, profile: &Path) -> io::Result<(Staging, Id)> {
    LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_private_directory(&profile.join("selected")),
    )?;
    let mut pipe =
      LocalDebuggingTransport::run(Pipe::start(profile.to_owned(), Diagnostics::Disabled))?;
    let result = self.fetch(&mut pipe);

    match LocalDebuggingTransport::run(pipe.close()) {
      Ok(()) => {}
      Err(fault) => console_core_logging::debug!("closing download browser: {fault}"),
    }

    result
  }

  fn save(&self, directory: &Path, new: Id, downloads: &mut LocalDownloads) -> io::Result<()> {
    LocalFiles::run(rename_without_overwriting(
      &directory.join(new),
      &directory.join(&self.id),
    ))?;
    let Ok(site) = source_site(&self.url);
    let time = completion_time().run(&mut &SystemWallClock)?;
    publish(directory, &self.id, &self.name, site, time).run(downloads)
  }

  fn fetch(&self, pipe: &mut Pipe) -> io::Result<(Staging, Id)> {
    let stage = pipe
      .staging
      .take()
      .ok_or_else(|| io::Error::other("download staging is unavailable"))?;
    let context = create_context(pipe)?;
    let (_target, session) = open_target_in_context(pipe, &context, super::Browsing::Standard)?;
    Chromium::configure_downloads(pipe, &context, Some(stage.as_ref()))?;
    self.navigate(pipe, &session)?;

    Transfer::receive(pipe, &self.name).map(|id| (stage, id))
  }

  fn navigate(&self, pipe: &mut Pipe, session: &str) -> io::Result<()> {
    LocalDebuggingTransport::run(pipe.call(
      Some(session),
      "Emulation.setScriptExecutionDisabled",
      json!({"value":true}),
    ))?;
    let reply = LocalDebuggingTransport::run(pipe.call(
      Some(session),
      "Page.navigate",
      json!({"url":self.url}),
    ))?;

    match reply.get("isDownload").and_then(Value::as_bool) {
      Some(false) => Err(invalid("the address no longer starts a download")),
      Some(true) | None => Ok(()),
    }
  }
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

#[doc = "Owner = download recovery driver"]
#[doc = "Lifetime = 1 transfer through termination"]
#[doc = "Cost = 1 publication or rejection per turn"]
#[doc = "Failure = Reject a mismatched name or cancellation"]
#[doc = "Recovery = Begin a new transfer with fresh staging"]
#[doc = "Late events = Ignore unrelated ids and terminal replies"]
#[doc = "Authorize Initialize by download owner -> none"]
#[doc = "Authorize Ended by matching transfer -> Publish, Reject"]
#[doc = "Authorize Progress by browser download stream -> none"]
#[doc = "Authorize Started by browser download stream -> Reject"]
impl SingleEffectMachine for Transfer {
  type State = State;
  type Input = Name;
  type Request = DownloadEvent;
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
    event: DownloadEvent,
  ) -> Result<SingleTransition<State, Finish>, Never> {
    let (next, effect) = match (state, event) {
      (State::Starting(name), DownloadEvent::Started(id, download)) => {
        let Ok(found) = download.name.as_str();

        match found.cmp(&name) {
          std::cmp::Ordering::Equal => (State::Receiving(id), None),
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
            (State::Ended, Some(Finish::Reject))
          }
        }
      }
      (State::Receiving(current), DownloadEvent::Ended(id, outcome)) => {
        return Self::finish(current, id, outcome);
      }
      (unchanged, _) => (unchanged, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

impl Transfer {
  fn finish(
    current: Id,
    id: Id,
    outcome: DownloadEnd,
  ) -> Result<SingleTransition<State, Finish>, Never> {
    let (state, effect) = match current.cmp(&id) {
      std::cmp::Ordering::Equal => {
        let finish = match outcome {
          DownloadEnd::Completed => Finish::Publish(id),
          DownloadEnd::Canceled => Finish::Reject,
        };
        (State::Ended, Some(finish))
      }
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => (State::Receiving(current), None),
    };

    Ok(SingleTransition { state, effect })
  }

  fn receive(pipe: &mut Pipe, name: &Name) -> io::Result<Id> {
    let Ok(initial) = Self::initialize(name, None);
    iterate((initial.state, pipe), |(state, transport)| {
      let message = match Self::next_message(transport) {
        Ok(message) => message,
        Err(fault) => return Ok(Step::Halt(Err(fault))),
      };
      let Ok(turn) = Self::advance(state, message);

      Ok(match turn {
        Step::Halt(result) => Step::Halt(result),
        Step::Again(next) => Step::Again((next, transport)),
      })
    })
    .map_err(io::Error::other)?
  }

  fn next_message(pipe: &mut Pipe) -> io::Result<Message> {
    match pipe.pending.pop_front() {
      Some(message) => return Ok(message),
      None => {}
    }

    let mut host = LocalDebuggingTransport;
    let Ok(start) = host.now();
    let deadline = start
      .checked_add(Duration::from_secs(120))
      .ok_or(io::ErrorKind::TimedOut)?;
    pipe.read(deadline).run(&mut host)
  }

  fn advance(state: State, message: Message) -> Result<Step<State, io::Result<Id>>, Never> {
    let event = match message {
      Message::Event(_, DevtoolsEvent::Download(event)) => event,
      Message::Event(_, DevtoolsEvent::Target(_) | DevtoolsEvent::Page(_))
      | Message::Ignored
      | Message::Reply(_) => return Ok(Step::Again(state)),
    };
    let Ok(next) = Self::handle(state, event);

    Ok(match next.effect {
      Some(Finish::Publish(id)) => Step::Halt(Ok(id)),
      Some(Finish::Reject) => Step::Halt(Err(invalid("browser download changed or failed"))),
      None => Step::Again(next.state),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const GUID: &str = "12345678-9abc-4def-8901-23456789abcd";

  fn begin(filename: &str) -> io::Result<SingleTransition<State, Finish>> {
    let Ok(expected) = Name::suggested("report.pdf");
    let Ok(initial) = Transfer::initialize(&expected, None);
    let id = Id::parse(GUID).map_err(io::Error::other)?;
    let Ok(name) = Name::suggested(filename);
    let pending = super::super::PendingDownload {
      name,
      address: None,
      transfer: None,
      site: None,
    };
    let Ok(started) = Transfer::handle(initial.state, DownloadEvent::Started(id, pending));

    Ok(started)
  }

  #[test]
  fn retry_rejects_a_changed_filename() -> io::Result<()> {
    let started = begin("other.pdf")?;
    assert!(matches!(started.effect, Some(Finish::Reject)));
    assert!(matches!(started.state, State::Ended));
    Ok(())
  }

  #[test]
  fn retry_rejects_a_cancelled_transfer() -> io::Result<()> {
    let started = begin("report.pdf")?;
    let id = Id::parse(GUID).map_err(io::Error::other)?;
    let event = DownloadEvent::Ended(id, DownloadEnd::Canceled);
    let Ok(finished) = Transfer::handle(started.state, event);
    assert!(matches!(finished.effect, Some(Finish::Reject)));
    assert!(matches!(finished.state, State::Ended));
    Ok(())
  }

  #[test]
  fn only_the_original_transfer_can_complete_a_retry() -> io::Result<()> {
    let started = begin("report.pdf")?;
    let other = Id::parse("87654321-9abc-4def-8901-23456789abcd").map_err(io::Error::other)?;
    let unrelated = DownloadEvent::Ended(other, DownloadEnd::Completed);
    let Ok(waiting) = Transfer::handle(started.state, unrelated);
    assert!(waiting.effect.is_none());
    let id = Id::parse(GUID).map_err(io::Error::other)?;
    let ours = DownloadEvent::Ended(id.clone(), DownloadEnd::Completed);
    let Ok(finished) = Transfer::handle(waiting.state, ours);
    assert!(matches!(finished.effect, Some(Finish::Publish(saved)) if saved == id));
    Ok(())
  }

  #[test]
  fn credentials_local_data_and_temporary_browser_handles_are_never_saved() {
    for link in [
      "file:///etc/hosts",
      "data:,text",
      "blob:https://example.org/a",
      "https://me:password@example.org/test",
      "https://example.org/get?X-Amz-Signature=private",
      "https://example.org/get?file=custom&%74oken=private",
      "https://example.org/get?access_token=secret",
      "javascript:alert(1)",
    ] {
      assert_eq!(address(link), Ok(None));
    }

    assert_eq!(
      address("https://example.org/a#private"),
      Ok(Some("https://example.org/a"))
    );
    assert_eq!(
      address("https://example.org/a?copy=two#skip"),
      Ok(Some("https://example.org/a?copy=two"))
    );
  }
}
