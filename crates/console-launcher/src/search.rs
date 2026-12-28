//! Search sources that can finish independently of the installed-app list.

use std::cmp::Ordering;
use std::sync::OnceLock;

use console_actor::SendError;
use console_application_settings::SettingsTab;
use console_application_settings::search_sources::{self, Sources, State};
use console_concurrency::{HostWorkers, Latest, WorkerStopped};
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_panel_user_interface::frames::{Notice, tell};
use console_panel_user_interface::page::{Aside, Handler, Picture, Row};
use console_panel_user_interface::running::words_of;
use console_program_contract::Command;

use crate::{MenuActor, MenuEffect, Request};

mod paths;

use paths::{Kind, PathMatches};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
  Settings,
  Paths,
}

impl Source {
  pub(super) fn state(self, sources: Sources) -> Result<State, Never> {
    match self {
      Self::Settings => sources.state(search_sources::Source::Settings),
      Self::Paths => {
        let Ok(files) = sources.state(search_sources::Source::Files);
        let Ok(folders) = sources.state(search_sources::Source::Folders);

        Ok(match (files, folders) {
          (State::Excluded, State::Excluded) => State::Excluded,
          (State::Included, _) | (_, State::Included) => State::Included,
        })
      }
    }
  }
}

#[derive(Default)]
pub(super) struct Workers {
  settings: OnceLock<Option<Latest>>,
  paths: OnceLock<Option<Latest>>,
}

impl Workers {
  pub(super) fn read(&self, menu: &MenuActor, sources: Sources) -> Result<(), Never> {
    let Ok(path_search) = Source::Paths.state(sources);
    let Ok(path_revision) = Self::read_path_revision(path_search);
    let effects = match menu.send(Request::ReadSearch {
      path_revision,
      sources,
    }) {
      Ok(effects) => effects,
      Err(_closed_or_restarted) => return Ok(()),
    };

    for effect in effects {
      match effect {
        MenuEffect::Find(source) => {
          let Ok(()) = self.schedule(menu, source);
        }
        MenuEffect::FocusFirst | MenuEffect::RefreshRows => {}
      }
    }

    Ok(())
  }

  fn read_path_revision(path_search: State) -> Result<Option<u64>, Never> {
    Ok(match path_search {
      State::Included => {
        let Ok(revision) = paths::revision();

        Some(revision)
      }
      State::Excluded => None,
    })
  }

  fn schedule(&self, menu: &MenuActor, source: Source) -> Result<(), Never> {
    let worker = match source {
      Source::Settings => self.settings.get_or_init(|| {
        let Ok(started) = worker(menu, source, "launcher settings search", settings);

        started
      }),
      Source::Paths => self.paths.get_or_init(|| {
        let observation = OnceLock::new();
        let Ok(started) = worker(menu, source, "launcher file search", move |query| {
          let watching = observation.get_or_init(|| {
            let Ok(started_observation) = paths::Observation::begin();

            started_observation
          });
          Ok(Matches::Paths(watching.matching(query)))
        });

        started
      }),
    };

    let fault = match worker.as_ref().map(Latest::schedule) {
      Some(Ok(())) => return Ok(()),
      Some(Err(WorkerStopped)) => SearchFault::WorkerStopped,
      None => SearchFault::WorkerUnavailable,
    };

    failed(menu, source, fault)
  }
}

fn failed(menu: &MenuActor, source: Source, fault: SearchFault) -> Result<(), Never> {
  let view = match menu.get() {
    Ok(view) => view,
    Err(_closed) => return Ok(()),
  };
  let Ok(pending) = view.search.in_flight(source);
  let ticket = match pending {
    Some(ticket) => ticket,
    None => return Ok(()),
  };
  let Ok(matches) = failed_matches(source, fault);

  finished(menu, Answer { ticket, matches })
}

fn failed_matches(source: Source, fault: SearchFault) -> Result<Matches, Never> {
  Ok(match source {
    Source::Settings => Matches::Settings(Err(fault)),
    Source::Paths => Matches::Paths(Err(fault)),
  })
}

fn worker(
  menu: &MenuActor,
  source: Source,
  name: &'static str,
  find: impl Fn(&str) -> Result<Matches, Never> + Send + 'static,
) -> Result<Option<Latest>, Never> {
  let menu_actor = menu.clone();
  let started = HostWorkers::run(Latest::start(name.to_owned(), move || {
    let query = match menu_actor.get() {
      Ok(view) => view,
      Err(_closed) => return Ok(()),
    };
    let Ok(pending) = query.search.in_flight(source);
    let ticket = match pending {
      Some(ticket) => ticket,
      None => return Ok(()),
    };

    let Ok(matches) = find(&query.word);

    finished(&menu_actor, Answer { ticket, matches })
  }));

  worker_with_started(name, started)
}

fn worker_with_started(
  name: &'static str,
  started: core::result::Result<Latest, std::io::Error>,
) -> Result<Option<Latest>, Never> {
  Ok(match started {
    Ok(worker) => Some(worker),
    Err(fault) => {
      console_core_logging::warn!("{name}: {fault}");

      None
    }
  })
}

fn finished(menu: &MenuActor, answer: Answer) -> Result<(), Never> {
  match menu.send(Request::Found(answer)).as_deref() {
    Ok([MenuEffect::RefreshRows]) => tell(Notice::Rows),
    Ok(_) | Err(SendError::Closed) => Ok(()),
    Err(fault @ SendError::MachineDefect(_)) => {
      console_core_logging::warn!("launcher: could not apply search results: {fault}");

      Ok(())
    }
  }
}

#[derive(Clone, Default)]
pub(super) struct Results {
  sequence: u64,
  settings: Progress<Vec<Setting>>,
  paths: Progress<PathMatches>,
}

pub(super) struct Answer {
  ticket: Ticket,
  matches: Matches,
}

enum Matches {
  Settings(Result<Vec<Setting>, SearchFault>),
  Paths(Result<PathMatches, SearchFault>),
}

#[derive(Clone, Copy, Debug)]
enum SearchFault {
  WorkerUnavailable,
  WorkerStopped,
  IndexUnavailable,
  IndexRestarted,
  IndexReplyMissing,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Ticket {
  sequence: u64,
  revision: u64,
}

#[derive(Clone, Default)]
enum Progress<Value> {
  #[default]
  Idle,
  Pending {
    ticket: Ticket,
    previous: Option<Completed<Value>>,
  },
  Finished(Completed<Value>),
}

#[derive(Clone)]
struct Completed<Value> {
  revision: u64,
  outcome: Result<Value, SearchFault>,
}

pub(super) enum SearchWork {
  Find,
  Current,
}

pub(super) enum Task {
  Settings,
  Paths(u64),
}

pub(super) enum Reply {
  Applied,
  Stale,
}

enum Status {
  Idle,
  Pending,
  Ready,
  Unavailable,
}

impl<Value> Progress<Value> {
  fn request(&mut self, ticket: Ticket) -> Result<SearchWork, Never> {
    let current = match self {
      Self::Idle => return self.begin(ticket),
      Self::Pending { ticket: active, .. } => active.revision,
      Self::Finished(completed) => completed.revision,
    };

    match current.cmp(&ticket.revision) {
      Ordering::Equal => Ok(SearchWork::Current),
      Ordering::Less | Ordering::Greater => self.begin(ticket),
    }
  }

  fn begin(&mut self, ticket: Ticket) -> Result<SearchWork, Never> {
    let previous = match std::mem::take(self) {
      Self::Idle => None,
      Self::Pending { previous, .. } => previous,
      Self::Finished(completed) => Some(completed),
    };
    *self = Self::Pending { ticket, previous };

    Ok(SearchWork::Find)
  }

  fn in_flight(&self) -> Result<Option<Ticket>, Never> {
    Ok(match self {
      Self::Pending { ticket, .. } => Some(*ticket),
      Self::Idle | Self::Finished(_) => None,
    })
  }

  fn finish(&mut self, ticket: Ticket, completed: Completed<Value>) -> Result<Reply, Never> {
    match self {
      Self::Pending { ticket: active, .. } => match (*active).cmp(&ticket) {
        Ordering::Equal => {
          *self = Self::Finished(completed);

          Ok(Reply::Applied)
        }
        Ordering::Less | Ordering::Greater => Ok(Reply::Stale),
      },
      Self::Idle | Self::Finished(_) => Ok(Reply::Stale),
    }
  }

  fn results(&self) -> Result<Option<&Value>, Never> {
    let completed = match self {
      Self::Idle => return Ok(None),
      Self::Pending { previous, .. } => match previous {
        Some(completed) => completed,
        None => return Ok(None),
      },
      Self::Finished(completed) => completed,
    };

    Self::results_with_completed(completed)
  }

  fn results_with_completed(completed: &Completed<Value>) -> Result<Option<&Value>, Never> {
    Ok(match &completed.outcome {
      Ok(value) => Some(value),
      Err(_unavailable) => None,
    })
  }

  fn status(&self) -> Result<Status, Never> {
    Ok(match self {
      Self::Idle => Status::Idle,
      Self::Pending { .. } => Status::Pending,
      Self::Finished(Completed { outcome: Ok(_), .. }) => Status::Ready,
      Self::Finished(Completed {
        outcome:
          Err(
            SearchFault::WorkerUnavailable
            | SearchFault::WorkerStopped
            | SearchFault::IndexUnavailable
            | SearchFault::IndexRestarted
            | SearchFault::IndexReplyMissing,
          ),
        ..
      }) => Status::Unavailable,
    })
  }
}

impl Results {
  pub(super) fn clear(&mut self) -> Result<(), Never> {
    self.settings = Progress::Idle;
    self.paths = Progress::Idle;

    Ok(())
  }

  pub(super) fn request(&mut self, job: Task) -> Result<SearchWork, Never> {
    self.sequence = self.sequence.wrapping_add(1);
    let sequence = self.sequence;

    match job {
      Task::Settings => self.settings.request(Ticket {
        sequence,
        revision: 0,
      }),
      Task::Paths(revision) => self.paths.request(Ticket { sequence, revision }),
    }
  }

  fn in_flight(&self, source: Source) -> Result<Option<Ticket>, Never> {
    match source {
      Source::Settings => self.settings.in_flight(),
      Source::Paths => self.paths.in_flight(),
    }
  }

  pub(super) fn apply(&mut self, answer: Answer) -> Result<Reply, Never> {
    let ticket = answer.ticket;

    match answer.matches {
      Matches::Settings(outcome) => self.settings.finish(
        ticket,
        Completed {
          revision: ticket.revision,
          outcome,
        },
      ),
      Matches::Paths(outcome) => {
        let revision = match &outcome {
          Ok(paths) => paths.revision,
          Err(_unavailable) => ticket.revision,
        };

        self.paths.finish(ticket, Completed { revision, outcome })
      }
    }
  }

  pub(super) fn sections(
    &self,
    sources: Sources,
    apps: Vec<Row>,
    web: Option<Row>,
  ) -> Result<Vec<Row>, Never> {
    let mut rows = Vec::new();
    let Ok(()) = section(&mut rows, "Apps", apps);
    let Ok(setting_results) = self.settings.results();
    let settings = setting_results.into_iter().flatten().map(|one| {
      let Ok(row) = one.row();

      row
    });
    let Ok(()) = section(&mut rows, "Settings", settings);
    let Ok(files) = self.path_rows(sources, Kind::File);
    let Ok(()) = section(&mut rows, "Files", files);

    match (web, rows.as_slice()) {
      (Some(row), []) => rows.push(row),
      (Some(row), [_, ..]) => {
        let Ok(spaced) = row.with_space_above();
        rows.push(spaced);
      }
      (None, _) => {}
    }

    let Ok(folders) = self.path_rows(sources, Kind::Folder);
    let Ok(()) = section(&mut rows, "Folders", folders);

    match rows.as_slice() {
      [] => {
        let Ok(said) = self.sections_settings_status();
        let Ok(placeholder) = Row::placeholder(said);
        rows.push(placeholder);
      }
      [_, ..] => {}
    }

    Ok(rows)
  }

  fn sections_settings_status(&self) -> Result<&str, Never> {
    let Ok(settings_status) = self.settings.status();
    let Ok(path_status) = self.paths.status();
    Ok(match (settings_status, path_status) {
      (Status::Pending, _) | (_, Status::Pending) => "Searching…",
      (Status::Unavailable, _) | (_, Status::Unavailable) => {
        "Some search sources are unavailable"
      }
      (Status::Idle | Status::Ready, Status::Idle | Status::Ready) => "No results",
    })
  }

  fn path_rows(&self, sources: Sources, kind: Kind) -> Result<Vec<Row>, Never> {
    let source = match kind {
      Kind::File => search_sources::Source::Files,
      Kind::Folder => search_sources::Source::Folders,
    };
    let Ok(state) = sources.state(source);
    let Ok(results) = self.paths.results();

    match (state, results) {
      (State::Included, Some(paths)) => paths.rows(kind),
      (State::Excluded, _) | (_, None) => Ok(Vec::new()),
    }
  }
}

fn section(
  rows: &mut Vec<Row>,
  title: &str,
  results: impl IntoIterator<Item = Row>,
) -> Result<(), Never> {
  let mut remaining = results.into_iter();
  let first = match remaining.next() {
    Some(row) => row,
    None => return Ok(()),
  };
  let Ok(heading) = Row::naming(title, Aside(""));
  rows.push(heading);
  rows.push(first);
  rows.extend(remaining);

  Ok(())
}

#[derive(Clone)]
struct Setting {
  tab: SettingsTab,
  title: String,
}

impl Setting {
  fn row(&self) -> Result<Row, Never> {
    let Ok(command) = Command::internal(InternalProgram::SettingsPanel, &[&self.title]);
    let Ok(words) = words_of(&command);
    let Ok(row) = Row::new(&self.title, Aside(""), Handler::Run(words));
    let Ok(icon) = self.tab.icon();

    row.picturing(Picture::Named(icon))
  }
}

fn settings(word: &str) -> Result<Matches, Never> {
  let Ok(query) = Query::new(word);
  let ranked = SettingsTab::EVERY.into_iter().flat_map(|tab| {
    let Ok(title) = tab.title();
    let Ok(english) = tab.english_title();
    let Ok(terms) = keywords(tab);
    let rank = std::iter::once(title.as_str())
      .chain(std::iter::once(english))
      .chain(terms.iter().copied())
      .flat_map(|term| {
        let Ok(relevance) = query.rank(&term.to_lowercase());

        relevance
      })
      .min()?;

    Some((rank, Setting { tab, title }))
  });
  let mut found: Vec<_> = ranked.collect();
  found.sort_by_key(|(rank, _)| *rank);

  Ok(Matches::Settings(Ok(
    found.into_iter().map(|(_, setting)| setting).collect(),
  )))
}

fn keywords(tab: SettingsTab) -> Result<&'static [&'static str], Never> {
  Ok(match tab {
    SettingsTab::Sound => &["audio", "volume", "speakers", "microphone"],
    SettingsTab::Bluetooth => &["pair a device", "headphones", "controller"],
    SettingsTab::Wifi => &["wifi", "wireless", "network", "internet"],
    SettingsTab::Battery => &[
      "battery",
      "charge limit",
      "power mode",
      "suspend",
      "adaptive sleep",
      "hibernate",
      "shut down",
    ],
    SettingsTab::Notifications => &["do not disturb", "alerts"],
    SettingsTab::Display => &["screen", "brightness", "scale", "rotation", "night light"],
    SettingsTab::StatusBar => &["indicators", "panel icons"],
    SettingsTab::Theme => &["appearance", "colors", "dark mode", "light mode"],
    SettingsTab::Wallpaper => &["background"],
    SettingsTab::Language => &["locale", "keyboard", "dictation"],
    SettingsTab::General => &[
      "time zone",
      "clock",
      "default apps",
      "device name",
      "search engine",
    ],
    SettingsTab::Books => &["reading", "typeface"],
    SettingsTab::Security => &["lock screen", "login", "password"],
  })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
  Exact,
  Prefix,
  Contains,
}

struct Query(String);

impl Query {
  fn new(word: &str) -> Result<Self, Never> {
    Ok(Self(word.to_lowercase()))
  }

  fn rank(&self, name: &str) -> Result<Option<Rank>, Never> {
    Ok(match name.strip_prefix(&self.0) {
      Some("") => Some(Rank::Exact),
      Some(_) => Some(Rank::Prefix),
      None => name.find(&self.0).map(|_| Rank::Contains),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Debug)]
  struct MissingTicket;

  #[test]
  fn a_late_result_cannot_return_to_a_cleared_query() -> Result<(), MissingTicket> {
    let mut results = Results::default();
    assert!(matches!(
      results.request(Task::Settings),
      Ok(SearchWork::Find)
    ));
    let Ok(pending) = results.in_flight(Source::Settings);
    let ticket = pending.ok_or(MissingTicket)?;
    let Ok(matches) = settings("brightness");
    let answer = Answer { ticket, matches };

    let Ok(()) = results.clear();
    assert!(matches!(results.apply(answer), Ok(Reply::Stale)));
    assert!(matches!(results.settings, Progress::Idle));

    Ok(())
  }

  #[test]
  fn a_failure_is_applied_only_to_the_request_that_produced_it() -> Result<(), MissingTicket> {
    let mut results = Results::default();
    assert!(matches!(
      results.request(Task::Paths(1)),
      Ok(SearchWork::Find)
    ));
    let Ok(first) = results.in_flight(Source::Paths);
    let old = first.ok_or(MissingTicket)?;
    assert!(matches!(
      results.request(Task::Paths(2)),
      Ok(SearchWork::Find)
    ));
    let Ok(replacement) = results.in_flight(Source::Paths);
    let active = replacement.ok_or(MissingTicket)?;
    let stale = Answer {
      ticket: old,
      matches: Matches::Paths(Err(SearchFault::IndexUnavailable)),
    };
    let failed = Answer {
      ticket: active,
      matches: Matches::Paths(Err(SearchFault::IndexRestarted)),
    };

    assert!(matches!(results.apply(stale), Ok(Reply::Stale)));
    assert!(matches!(results.apply(failed), Ok(Reply::Applied)));
    assert!(matches!(
      results.request(Task::Paths(2)),
      Ok(SearchWork::Current)
    ));
    assert!(matches!(
      results.paths,
      Progress::Finished(Completed {
        outcome: Err(SearchFault::IndexRestarted),
        ..
      })
    ));

    Ok(())
  }
}
