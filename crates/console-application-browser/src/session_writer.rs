//! A single writer publishes the newest pending browser session checkpoint.

use std::io;

use console_operating_system_waiting::clock::Instant;

use console_operating_system_workers::{WorkerStopped, Workers};
use console_operating_system_atomic_writes::Effect;
use console_core_never::Never;
use console_device_locations::session::Sessions;
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_time::MonotonicClock;
use console_operating_system::recovery;
use console_panel_user_interface::window::Policy;
use console_panel_user_interface::window::session::{Arguments, Background};

use crate::renderer::Renderer;
use crate::session;

use super::{
  Browser, Browsing, CHROMIUM_WORKER, PRIVATE, RESUME, RendererPrograms, SERVO_WORKER,
  WEBKIT_WORKER,
};

type Tab = (u32, Renderer, String);

#[derive(Clone, PartialEq, Eq)]
struct Checkpoint {
  default_engine: Renderer,
  active: u32,
  tabs: Vec<Tab>,
}

#[derive(Debug, PartialEq, Eq)]
enum Restore {
  Window(String),
  Private,
}

impl Checkpoint {
  fn from_tabs(
    default_engine: Renderer,
    active: &super::Tab,
    background: &[super::Tab],
  ) -> Result<Self, Never> {
    let Ok(visible) = tabs(active, background);
    let tabs: Vec<_> = visible
      .map(|(id, renderer, current)| {
        let Ok(address) = session::session_address(current);
        (id, renderer, address)
      })
      .collect();
    let active_id = tabs.first().map_or(0, |(id, _, _)| *id);

    Ok(Self {
      default_engine,
      active: active_id,
      tabs,
    })
  }

  fn matches(&self, window: &Browser) -> Result<Equivalence, Never> {
    let Ok(mut current) = tabs(&window.active, &window.background);

    for tab in &self.tabs {
      let Ok(change) = tab_change(tab, current.next());

      match change {
        Equivalence::Different => return Ok(Equivalence::Different),
        Equivalence::Equal => {}
      }
    }

    match current.next() {
      Some(_) => Ok(Equivalence::Different),
      None => Identity::SCHEMA.equivalent(&self.default_engine, &window.default_engine),
    }
  }

  fn encode(&self) -> io::Result<Restore> {
    match self.tabs.as_slice() {
      [_, ..] => {}
      [] => return Ok(Restore::Private),
    }

    let Ok(encoded) = session::encode(
      self.default_engine,
      self.active,
      self
        .tabs
        .iter()
        .map(|(id, renderer, address)| (*id, *renderer, address.as_str()))
        .collect(),
    );
    encoded
      .map(Restore::Window)
      .ok_or_else(|| io::Error::other("browser checkpoint exceeds session limits"))
  }
}

fn tab_change(saved: &Tab, current: Option<(u32, Renderer, &str)>) -> Result<Equivalence, Never> {
  let (id, renderer, address) = saved;
  let (next, engine, location) = match current {
    Some(tab) => tab,
    None => return Ok(Equivalence::Different),
  };
  let Ok(identity) = Identity::SCHEMA.equivalent(&(*id, *renderer), &(next, engine));

  match identity {
    Equivalence::Different => return Ok(Equivalence::Different),
    Equivalence::Equal => {}
  }

  let Ok(raw) = Identity::SCHEMA.equivalent(&address.as_str(), &location);

  match raw {
    Equivalence::Equal => Ok(Equivalence::Equal),
    Equivalence::Different => {
      let Ok(cleaned) = session::session_address(location);
      Identity::SCHEMA.equivalent(address, &cleaned)
    }
  }
}

fn tabs<'a>(
  active: &'a super::Tab,
  background: &'a [super::Tab],
) -> Result<impl Iterator<Item = (u32, Renderer, &'a str)>, Never> {
  Ok(std::iter::once(active).chain(background).flat_map(|tab| {
    match tab.mode {
      Browsing::Private => return None,
      Browsing::Standard => {}
    }

    let current = match tab.opener.as_deref() {
      Some(opener) => opener,
      None => tab.address.as_str(),
    };
    let Ok(address) = session::address(current);

    Some((tab.id, tab.renderer, address))
  }))
}

pub(super) struct SessionWriter {
  offered: Option<(u64, Checkpoint)>,
  worker: Background<Checkpoint>,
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
      .flat_map(|(flag, path)| {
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
    sessions: impl Sessions + Send + 'static,
    workers: &mut impl Workers<StartError = io::Error>,
  ) -> io::Result<Self> {
    let worker = Background::start(
      env!("CARGO_PKG_NAME"),
      sessions,
      workers,
      move |checkpoint: &Checkpoint| {
        let policy = match checkpoint.tabs.as_slice() {
          [] => Policy::Ephemeral,
          _ => Policy::Reopen,
        };
        let arguments = checkpoint.arguments(&overrides)?;
        Ok((arguments, policy))
      },
    )?;
    Ok(Self {
      offered: None,
      worker,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn remember(window: &Browser) -> impl Effect<(), WorkerStopped, Self> {
    move |writer: &mut Self| {
      let change = match &mut writer.offered {
        Some((_, checkpoint)) => {
          let Ok(change) = checkpoint.matches(window);
          change
        }
        None => Equivalence::Different,
      };

      match change {
        Equivalence::Equal => Ok(()),
        Equivalence::Different => {
          let Ok(newest) =
            Checkpoint::from_tabs(window.default_engine, &window.active, &window.background);
          writer.offer(newest)
        }
      }
    }
  }

  fn offer(&mut self, checkpoint: Checkpoint) -> Result<(), WorkerStopped> {
    let revision = match &self.offered {
      Some((prior, _)) => prior.checked_add(1).ok_or(WorkerStopped)?,
      None => 1,
    };
    self.worker.offer(revision, Some(checkpoint.clone()))?;
    self.offered = Some((revision, checkpoint));
    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn prepare(
    deadline: Instant,
    clock: &dyn MonotonicClock<Instant = Instant>,
  ) -> impl Effect<recovery::Outcome, Never, Self> {
    move |writer: &mut Self| {
      writer.offered.as_ref().map_or_else(
        || Ok(recovery::Outcome::AtRisk),
        |_| writer.worker.prepare(deadline, clock),
      )
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(super) fn close<Executor: Workers>(self) -> impl Effect<(), Never, Executor> {
    move |workers: &mut Executor| self.worker.drain(workers)
  }
}

impl Checkpoint {
  fn arguments(&self, overrides: &[String]) -> io::Result<Arguments> {
    let encoded = self.encode()?;
    let mut words = match encoded {
      Restore::Window(window) => vec![RESUME.spelling.to_owned(), window],
      Restore::Private => vec![PRIVATE.spelling.to_owned()],
    };
    words.extend(overrides.iter().cloned());
    Ok(Arguments(words))
  }
}

#[cfg(test)]
mod tests {
  use console_core_time::Duration;
  use console_panel_user_interface::window::session::Launch;
  use std::error::Error;
  use std::path::PathBuf;
  use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

  use console_operating_system_atomic_writes::Unwritten;
  use console_operating_system_waiting::clock::SystemMonotonicClock;

  use super::*;

  enum NextWrite {
    Fail,
    Skip,
    Hold(SyncSender<()>, Receiver<()>),
    Publish,
  }

  struct TestSessions {
    next: NextWrite,
    written: SyncSender<Vec<String>>,
    held: Option<Vec<String>>,
  }

  impl Sessions for TestSessions {
    fn publish(&mut self, application: &str, arguments: &[&str]) -> Result<(), Unwritten> {
      assert_eq!(application, "console-application-browser");

      match std::mem::replace(&mut self.next, NextWrite::Publish) {
        NextWrite::Fail => {
          return Err(Unwritten::Naming(
            PathBuf::from("browser-session"),
            io::Error::other("could not sync the directory"),
          ));
        }
        NextWrite::Skip => return Ok(()),
        NextWrite::Hold(started, release) => {
          let _test_may_have_ended = started.try_send(());
          let _released = release.recv_timeout(Duration::from_secs(2));
        }
        NextWrite::Publish => {}
      }

      let saved: Vec<_> = arguments.iter().map(|arg| (*arg).to_owned()).collect();
      self.held = Some(saved.clone());
      let _test_may_have_ended = self.written.try_send(saved);
      Ok(())
    }

    fn arguments(&mut self, pid: u32, application: &str) -> Result<Option<Vec<String>>, Never> {
      assert_eq!(application, "console-browser-window");
      assert_eq!(pid, std::process::id());
      Ok(self.held.clone())
    }

    fn forget(&mut self) -> Result<(), Never> {
      Ok(())
    }
  }

  fn check_regular_window(arguments: &[String]) -> Result<(), Box<dyn Error>> {
    let encoded = match arguments {
      [_, encoded] => encoded,
      _ => return Err(Box::from("expected a regular window")),
    };
    assert!(!encoded.contains("private.example"));
    let Ok(parsed) = session::Window::parse(encoded);
    let window = parsed.ok_or("could not restore the regular tab")?;
    assert_eq!(window.active, 0);
    let tab = window.tabs.first().ok_or("missing regular tab")?;
    assert_eq!(tab.address, "https://example.org/read");
    Ok(())
  }

  #[test]
  fn private_tabs_never_enter_a_checkpoint_and_replace_a_closed_window()
  -> Result<(), Box<dyn Error>> {
    let engine = Renderer::Chromium;
    let Ok(regular) = super::super::Tab::new(
      1,
      Browsing::Standard,
      engine,
      "https://example.org/read".to_owned(),
    );
    let Ok(mut private) = super::super::Tab::new(
      2,
      Browsing::Private,
      engine,
      "https://private.example/article".to_owned(),
    );
    private.opener = Some("https://private.example/opener".to_owned());
    private.title = "Private article title".to_owned();
    assert_eq!(private.desktop_title(), Ok("Private — Console Browser"));
    let Ok(label) = private.label();
    assert_eq!(label.title, "Private popup — Private article title");

    let Ok(mixed) = Checkpoint::from_tabs(engine, &private, &[regular]);
    assert_eq!(mixed.tabs.len(), 1);
    assert_eq!(mixed.active, 1);
    let (written, records) = sync_channel(2);
    let mut store = TestSessions {
      next: NextWrite::Publish,
      written,
      held: None,
    };
    let Ok(mut writer) = Launch::new(env!("CARGO_PKG_NAME"));
    let first = saved_arguments(&mut writer, &mut store, &records, mixed)?;
    check_regular_window(&first)?;

    let Ok(only_private) = Checkpoint::from_tabs(engine, &private, &[]);
    assert!(only_private.tabs.is_empty());
    assert_eq!(only_private.active, 0);
    let remaining = saved_arguments(&mut writer, &mut store, &records, only_private)?;
    assert_eq!(remaining, ["--private"]);
    Ok(())
  }

  fn saved_arguments(
    writer: &mut Launch<Arguments>,
    store: &mut TestSessions,
    records: &Receiver<Vec<String>>,
    checkpoint: Checkpoint,
  ) -> Result<Vec<String>, Box<dyn Error>> {
    let arguments = checkpoint.arguments(&[])?;
    writer.prepare(arguments).run(store)?;
    let saved = records.try_recv()?;
    Ok(saved)
  }

  #[test]
  fn checkpoint_comparison_uses_the_tab_identity_and_only_the_saved_address() {
    let saved = (7, Renderer::Chromium, "about:blank".to_owned());
    let private = "https://example.org/callback?code=secret";

    for location in ["about:blank", private, "file:///private/report"] {
      let Ok(change) = tab_change(&saved, Some((7, Renderer::Chromium, location)));
      assert!(matches!(change, Equivalence::Equal));
    }

    for current in [
      None,
      Some((8, Renderer::Chromium, private)),
      Some((7, Renderer::WebKit, private)),
      Some((7, Renderer::Chromium, "https://example.org/read")),
    ] {
      let Ok(change) = tab_change(&saved, current);
      assert!(matches!(change, Equivalence::Different));
    }
  }

  #[test]
  fn sensitive_addresses_are_removed_before_staging_or_submitting_work() {
    let engine = Renderer::Chromium;

    for location in [
      "https://example.org/callback?code=secret",
      "file:///private/report",
    ] {
      let Ok(tab) = super::super::Tab::new(1, Browsing::Standard, engine, location.to_owned());
      let Ok(checkpoint) = Checkpoint::from_tabs(engine, &tab, &[]);
      assert_eq!(checkpoint.tabs, [(1, engine, "about:blank".to_owned())]);
    }
  }

  fn deadline() -> Result<Instant, Box<dyn Error>> {
    let Ok(now) = SystemMonotonicClock::observe();
    now
      .checked_add(Duration::from_secs(2))
      .ok_or_else(|| Box::from("invalid deadline"))
  }

  fn offer_page(writer: &mut SessionWriter, path: &str) -> io::Result<()> {
    let engine = Renderer::WebKit;
    writer
      .offer(Checkpoint {
        default_engine: engine,
        active: 1,
        tabs: vec![(1, engine, format!("https://example.org/{path}"))],
      })
      .map_err(|WorkerStopped| io::Error::other("writer stopped"))
  }

  #[test]
  fn preparing_confirms_only_the_latest_revision_and_never_replays_a_clean_write()
  -> Result<(), Box<dyn Error>> {
    let (written, records) = sync_channel(3);
    let (started, active) = sync_channel(1);
    let (resume, release) = sync_channel(1);
    let mut writer = SessionWriter::with_sessions(
      Vec::new(),
      TestSessions {
        next: NextWrite::Hold(started, release),
        written,
        held: None,
      },
      &mut console_operating_system_workers::HostWorkers::default(),
    )?;
    offer_while_busy(&mut writer, active)?;
    confirm_latest(writer, resume)?;
    check_records(records)
  }

  fn offer_while_busy(
    writer: &mut SessionWriter,
    active: Receiver<()>,
  ) -> Result<(), Box<dyn Error>> {
    offer_page(writer, "old")?;
    active.recv_timeout(Duration::from_secs(2))?;
    offer_page(writer, "skipped")?;
    offer_page(writer, "newest")?;
    Ok(())
  }

  fn confirm_latest(
    mut writer: SessionWriter,
    resume: SyncSender<()>,
  ) -> Result<(), Box<dyn Error>> {
    let Ok(expired) = SystemMonotonicClock::observe();
    let Ok(late) = SessionWriter::prepare(expired, &SystemMonotonicClock).run(&mut writer);
    assert_eq!(late, recovery::Outcome::AtRisk);
    let Ok(now) = SystemMonotonicClock::observe();
    let soon = now
      .checked_add(Duration::from_millis(5))
      .ok_or("invalid deadline")?;
    let Ok(unconfirmed) = SessionWriter::prepare(soon, &SystemMonotonicClock).run(&mut writer);
    assert_eq!(unconfirmed, recovery::Outcome::AtRisk);
    resume.try_send(())?;
    let until = deadline()?;
    let Ok(confirmed) = SessionWriter::prepare(until, &SystemMonotonicClock).run(&mut writer);
    assert_eq!(confirmed, recovery::Outcome::Committed(3));
    let Ok(current) = SessionWriter::prepare(until, &SystemMonotonicClock).run(&mut writer);
    assert_eq!(current, recovery::Outcome::Current);
    let Ok(()) = console_operating_system_workers::HostWorkers::run(writer.close());
    Ok(())
  }

  fn check_records(records: Receiver<Vec<String>>) -> Result<(), Box<dyn Error>> {
    let first = records.try_recv()?;
    let last = records.try_recv()?;
    assert!(first.iter().find_map(|arg| arg.find("/old")).is_some());
    assert!(last.iter().find_map(|arg| arg.find("/newest")).is_some());
    assert_eq!(records.try_recv(), Err(TryRecvError::Disconnected));
    Ok(())
  }

  #[test]
  fn a_missing_private_marker_is_at_risk_until_read_back() -> Result<(), Box<dyn Error>> {
    let (written, records) = sync_channel(1);
    let mut writer = SessionWriter::with_sessions(
      Vec::new(),
      TestSessions {
        next: NextWrite::Skip,
        written,
        held: None,
      },
      &mut console_operating_system_workers::HostWorkers::default(),
    )?;
    writer
      .offer(Checkpoint {
        default_engine: Renderer::WebKit,
        active: 0,
        tabs: Vec::new(),
      })
      .map_err(|WorkerStopped| io::Error::other("writer stopped"))?;
    let until = deadline()?;
    let Ok(first) = SessionWriter::prepare(until, &SystemMonotonicClock).run(&mut writer);
    assert_eq!(first, recovery::Outcome::AtRisk);
    let Ok(retry) = SessionWriter::prepare(until, &SystemMonotonicClock).run(&mut writer);
    assert_eq!(retry, recovery::Outcome::Ephemeral);
    let arguments = records.try_recv()?;
    assert_eq!(arguments, ["--private"]);
    let Ok(()) = console_operating_system_workers::HostWorkers::run(writer.close());
    Ok(())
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
        held: None,
      },
      &mut console_operating_system_workers::HostWorkers::default(),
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
    retry_after_failure(&mut writer, checkpoint, bound)?;
    let Ok(()) = console_operating_system_workers::HostWorkers::run(writer.close());

    let arguments = records.recv_timeout(bound)?;
    verify_saved(&arguments)
  }

  fn retry_after_failure(
    writer: &mut SessionWriter,
    checkpoint: Checkpoint,
    bound: Duration,
  ) -> Result<(), Box<dyn Error>> {
    let stopped = |WorkerStopped| io::Error::other("session writer stopped");

    writer.offer(checkpoint.clone()).map_err(stopped)?;
    let Ok(now) = SystemMonotonicClock::observe();
    let until = now.checked_add(bound).ok_or("invalid deadline")?;
    let Ok(outcome) = SessionWriter::prepare(until, &SystemMonotonicClock).run(writer);
    assert_eq!(outcome, recovery::Outcome::AtRisk);
    writer.offer(checkpoint).map_err(stopped)?;
    Ok(())
  }

  fn verify_saved(arguments: &[String]) -> Result<(), Box<dyn Error>> {
    let (flag, encoded, worker, path) = match arguments {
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
