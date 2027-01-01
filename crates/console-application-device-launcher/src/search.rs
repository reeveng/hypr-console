//! Search sources that can finish independently of the installed-app list.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use console_core_concurrency_actors::{ReadError, SendError};
use console_application_settings::search::Settings;
use console_application_settings::search_sources::{Sources, State};
use console_operating_system_workers::{HostWorkers, Latest, WorkerStopped};
use console_core_effect::portable::Effect;
use console_core_effect::sink::Demand;
use console_core_effect::stream::{self, Failure, Stop};
use console_core_never::Never;
use console_core_operation_slots::{InsertError, LatestOperation};
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_state_machine::Service;
use console_core_state_machine::distinct::Distinct;
use console_device_launcher_search::{Batch, Entry, Matches, Provider, Source};
use console_panel_user_interface::frames::{Notice, tell};
use console_panel_user_interface::page::{Aside, Handler, Row};

use crate::{MenuActor, MenuEffect, Request};

mod paths;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ProviderId {
  Settings,
  Paths,
}

impl ProviderId {
  pub(super) const ALL: [Self; 2] = [Self::Settings, Self::Paths];

  fn registration(self) -> Result<Registration, Never> {
    match self {
      Self::Settings => Registration::of::<Settings>(),
      Self::Paths => Registration::of::<paths::Observation>(),
    }
  }

  pub(super) fn services(self) -> Result<&'static [Service], Never> {
    let Ok(registration) = self.registration();
    Ok(registration.services)
  }
}

struct Registration {
  sections: &'static [Source],
  services: &'static [Service],
  revision: fn() -> Result<u64, Never>,
  start: fn(&MenuActor, ProviderId) -> Result<Option<Latest>, Never>,
}

impl Registration {
  fn of<P: Provider>() -> Result<Self, Never>
  where
    SearchFault: From<P::Error>,
  {
    Ok(Self {
      sections: P::SOURCES,
      services: P::SERVICES,
      revision: P::revision,
      start: worker::<P>,
    })
  }

  fn enabled(&self, sources: Sources) -> Result<State, Never> {
    for section in self.sections {
      let Ok(state) = sources.state(*section);

      match state {
        State::Included => return Ok(State::Included),
        State::Excluded => {}
      }
    }

    Ok(State::Excluded)
  }
}

pub(super) type Revisions = BTreeMap<ProviderId, u64>;

pub(super) struct Workers {
  workers: BTreeMap<ProviderId, OnceLock<Option<Latest>>>,
}

impl Default for Workers {
  fn default() -> Self {
    Self {
      workers: ProviderId::ALL
        .into_iter()
        .map(|source| (source, OnceLock::new()))
        .collect(),
    }
  }
}

impl Workers {
  pub(super) fn read(&self, menu: &MenuActor, sources: Sources) -> Result<(), Never> {
    let Ok(revisions) = Self::revisions(sources);
    let effects = match menu.send(Request::ReadSearch { revisions, sources }) {
      Ok(effects) => effects,
      Err(_closed_or_restarted) => return Ok(()),
    };

    for effect in effects {
      match effect {
        MenuEffect::Find(ticket) => {
          let Ok(()) = self.schedule(menu, ticket);
        }
        MenuEffect::FocusFirst | MenuEffect::RefreshRows => {}
      }
    }

    Ok(())
  }

  fn revisions(sources: Sources) -> Result<Revisions, Never> {
    let mut revisions = Revisions::new();

    for source in ProviderId::ALL {
      let Ok(registration) = source.registration();
      let Ok(enabled) = registration.enabled(sources);

      match enabled {
        State::Included => {
          let Ok(revision) = (registration.revision)();
          let _previous = revisions.insert(source, revision);
        }
        State::Excluded => {}
      }
    }

    Ok(revisions)
  }

  fn schedule(&self, menu: &MenuActor, ticket: Ticket) -> Result<(), Never> {
    let source = ticket.source;
    let slot = match self.workers.get(&source) {
      Some(slot) => slot,
      None => return failed(menu, ticket, SearchFault::WorkerUnavailable),
    };
    let worker = slot.get_or_init(|| {
      let Ok(registration) = source.registration();
      let Ok(started) = (registration.start)(menu, source);
      started
    });
    let fault = match worker.as_ref().map(Latest::schedule) {
      Some(Ok(())) => return Ok(()),
      Some(Err(WorkerStopped)) => SearchFault::WorkerStopped,
      None => SearchFault::WorkerUnavailable,
    };

    failed(menu, ticket, fault)
  }
}

fn failed(menu: &MenuActor, ticket: Ticket, fault: SearchFault) -> Result<(), Never> {
  finished(
    menu,
    Answer {
      ticket,
      outcome: Err(fault),
    },
  )
}

impl From<Never> for SearchFault {
  fn from(never: Never) -> Self {
    match never {}
  }
}

fn worker<P: Provider>(menu: &MenuActor, source: ProviderId) -> Result<Option<Latest>, Never>
where
  SearchFault: From<P::Error>,
{
  let provider = OnceLock::new();
  let name = P::WORKER;
  let menu_actor = menu.clone();
  let started = HostWorkers::run(Latest::start(name.to_owned(), move || {
    let (ticket, word, sources) = match menu_actor.project(move |view| {
      let Ok(pending) = view.search.in_flight(source);
      Ok(pending.map(|ticket| (ticket, view.word.clone(), view.sources)))
    }) {
      Ok(Some(query)) => query,
      Ok(None) | Err(ReadError::Closed | ReadError::TimedOut) => return Ok(()),
    };

    let index = provider.get_or_init(|| {
      let Ok(opened) = P::open();
      opened
    });
    drive(&menu_actor, ticket, index, &word, sources)
  }));

  worker_with_started(name, started)
}

fn drive<P: Provider>(
  menu: &MenuActor,
  ticket: Ticket,
  provider: &P,
  word: &str,
  sources: Sources,
) -> Result<(), Never>
where
  SearchFault: From<P::Error>,
{
  let Ok(mut source) = provider.stream(word);
  let mut publish = |batch, _: &mut ()| publish_batch::<P>(menu, ticket, sources, batch);
  let fault = match stream::pump(&mut source, &mut publish, u32::from(P::PULLS)).run(&mut ()) {
    Ok(Stop::Sink) => return Ok(()),
    Ok(Stop::Budget | Stop::Pending | Stop::End) => SearchFault::IndexReplyMissing,
    Err(Failure::Read(error)) => SearchFault::from(error),
    Err(Failure::Write(never)) => match never {},
  };
  failed(menu, ticket, fault)
}

fn publish_batch<P: Provider>(
  menu: &MenuActor,
  ticket: Ticket,
  sources: Sources,
  batch: Batch,
) -> Result<Demand, Never> {
  match batch {
    Batch::Checkpoint => current(menu, ticket),
    Batch::Preview(found) => {
      let Ok(matches) = registered::<P>(found, sources);
      preview(menu, ticket, matches)
    }
    Batch::Finished(found) => {
      let Ok(outcome) = registered::<P>(found, sources);
      let Ok(()) = finished(
        menu,
        Answer {
          ticket,
          outcome: Ok(outcome),
        },
      );
      Ok(Demand::Stop)
    }
  }
}

fn current(menu: &MenuActor, ticket: Ticket) -> Result<Demand, Never> {
  Ok(match menu.project(move |view| view.search.demand(ticket)) {
    Ok(demand) => demand,
    Err(ReadError::Closed | ReadError::TimedOut) => Demand::Stop,
  })
}

fn preview(menu: &MenuActor, ticket: Ticket, matches: Matches) -> Result<Demand, Never> {
  match menu
    .send(Request::Preview(Preview { ticket, matches }))
    .as_deref()
  {
    Ok([MenuEffect::RefreshRows]) => {
      let Ok(()) = tell(Notice::Rows);
      Ok(Demand::More)
    }
    Ok([]) => current(menu, ticket),
    Ok(_)
    | Err(
      SendError::Closed
      | SendError::Stopped(_)
      | SendError::TimedOut
      | SendError::MachineDefect(_),
    ) => Ok(Demand::Stop),
  }
}

fn registered<P: Provider>(mut matches: Matches, sources: Sources) -> Result<Matches, Never> {
  let mut sections = BTreeMap::new();

  for source in P::SOURCES {
    let Ok(state) = sources.state(*source);

    match (state, matches.sections.remove(source)) {
      (State::Included, Some(entries)) => {
        let _previous = sections.insert(*source, entries);
      }
      (State::Included, None) | (State::Excluded, _) => {}
    }
  }

  Ok(Matches {
    revision: matches.revision,
    sections,
  })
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
    Err(fault @ (SendError::MachineDefect(_) | SendError::Stopped(_) | SendError::TimedOut)) => {
      console_core_logging::warn!("launcher: could not apply search results: {fault}");

      Ok(())
    }
  }
}

#[derive(Clone, Default)]
pub(super) struct Results {
  providers: BTreeMap<ProviderId, Progress>,
}

pub(super) struct Preview {
  ticket: Ticket,
  matches: Matches,
}

pub(super) struct Answer {
  ticket: Ticket,
  outcome: Result<Matches, SearchFault>,
}

#[derive(Clone, Copy, Debug)]
enum SearchFault {
  WorkerUnavailable,
  WorkerStopped,
  IndexUnavailable,
  IndexRestarted,
  IndexChanged,
  IndexReplyMissing,
  RequestUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Ticket {
  pub(super) source: ProviderId,
  sequence: u64,
  revision: u64,
}

#[derive(Clone, Default)]
struct Progress {
  operation: LatestOperation<Pending>,
  completed: Option<Completed>,
}

#[derive(Clone)]
struct Pending {
  ticket: Ticket,
  preview: Distinct<Matches>,
}

#[derive(Clone)]
struct Completed {
  revision: u64,
  outcome: Result<Matches, SearchFault>,
}

pub(super) enum SearchWork {
  Find(Ticket),
  Current,
  Skipped,
}

pub(super) enum Reply {
  Applied,
  Unchanged,
  Stale,
}

enum Status {
  Idle,
  Pending,
  Ready,
  Unavailable,
}

impl Pending {
  fn delivery(&self, outcome: &Result<Matches, SearchFault>) -> Result<Reply, Never> {
    let (shown, done) = match (&self.preview, outcome) {
      (Distinct::Current(shown), Ok(done)) => (shown, done),
      (Distinct::Unknown, _) => return Ok(Reply::Applied),
      (Distinct::Current(_), Err(_failed_search)) => return Ok(Reply::Applied),
    };
    let Ok(same) = Identity::SCHEMA.equivalent(shown, done);

    match same {
      Equivalence::Different => Ok(Reply::Applied),
      Equivalence::Equal => {
        let visible = done.sections.values().find_map(|rows| rows.first());
        Ok(visible.map_or(Reply::Applied, |_| Reply::Unchanged))
      }
    }
  }

  fn show(&mut self, matches: Matches) -> Result<Reply, Never> {
    let Ok(changed) = self.preview.changed(matches);
    Ok(changed.map_or(Reply::Unchanged, |_| Reply::Applied))
  }
}

impl Progress {
  fn revision(&self) -> Result<Option<u64>, Never> {
    let Ok(pending) = self.operation.pending();
    Ok(match (pending, &self.completed) {
      (Some(request), _) => Some(request.ticket.revision),
      (None, Some(previous)) => Some(previous.revision),
      (None, None) => None,
    })
  }

  fn request(&mut self, source: ProviderId, revision: u64) -> Result<SearchWork, Never> {
    let Ok(current) = self.revision();

    let Ok(order) = Identity::SCHEMA.compare(&current, &Some(revision));

    match order {
      std::cmp::Ordering::Equal => return Ok(SearchWork::Current),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
    }

    let ticket = |sequence| Ticket {
      source,
      sequence,
      revision,
    };

    match self.operation.begin_with(|sequence| Pending {
      ticket: ticket(sequence),
      preview: Distinct::Unknown,
    }) {
      Ok(sequence) => Ok(SearchWork::Find(ticket(sequence))),
      Err(InsertError::Exhausted | InsertError::Occupied) => {
        self.completed = Some(Completed {
          revision,
          outcome: Err(SearchFault::RequestUnavailable),
        });
        Ok(SearchWork::Skipped)
      }
    }
  }

  fn clear(&mut self) -> Result<(), Never> {
    let Ok(()) = self.operation.cancel();
    self.completed = None;
    Ok(())
  }

  fn finish(&mut self, answer: Answer) -> Result<Reply, Never> {
    let Ok(active) = self.operation.take(answer.ticket.sequence);
    let pending = match active {
      Some(pending) => pending,
      None => return Ok(Reply::Stale),
    };
    let revision = match &answer.outcome {
      Ok(matches) => matches.revision,
      Err(_unavailable) => pending.ticket.revision,
    };
    let Ok(delivery) = pending.delivery(&answer.outcome);
    self.completed = Some(Completed {
      revision,
      outcome: answer.outcome,
    });
    Ok(delivery)
  }

  fn results(&self) -> Result<Option<&Matches>, Never> {
    let Ok(active) = self.operation.pending();

    match active.map(|pending| &pending.preview) {
      Some(Distinct::Current(found)) => return Ok(Some(found)),
      Some(Distinct::Unknown) | None => {}
    }

    Ok(match self.completed.as_ref().map(|done| &done.outcome) {
      Some(Ok(matches)) => Some(matches),
      Some(Err(_unavailable)) => None,
      None => None,
    })
  }

  fn status(&self) -> Result<Status, Never> {
    let Ok(pending) = self.operation.pending();
    Ok(
      match (pending, self.completed.as_ref().map(|done| &done.outcome)) {
        (Some(_), _) => Status::Pending,
        (None, None) => Status::Idle,
        (None, Some(Ok(_))) => Status::Ready,
        (None, Some(Err(_unavailable))) => Status::Unavailable,
      },
    )
  }
}

impl Results {
  #[doc = "Keep each provider's generation across edits, including a return to the same word."]
  pub(super) fn clear(&mut self) -> Result<(), Never> {
    for progress in self.providers.values_mut() {
      let Ok(()) = progress.clear();
    }

    Ok(())
  }

  pub(super) fn schedule(
    &mut self,
    source: ProviderId,
    sources: Sources,
    revision: u64,
  ) -> Result<SearchWork, Never> {
    let Ok(registration) = source.registration();
    let Ok(enabled) = registration.enabled(sources);

    match enabled {
      State::Excluded => Ok(SearchWork::Skipped),
      State::Included => self.request(source, revision),
    }
  }

  fn request(&mut self, source: ProviderId, revision: u64) -> Result<SearchWork, Never> {
    self
      .providers
      .entry(source)
      .or_default()
      .request(source, revision)
  }

  fn in_flight(&self, source: ProviderId) -> Result<Option<Ticket>, Never> {
    match self.providers.get(&source) {
      Some(progress) => {
        let Ok(ticket) = progress.operation.pending();
        Ok(ticket.map(|pending| pending.ticket))
      }
      None => Ok(None),
    }
  }

  fn demand(&self, ticket: Ticket) -> Result<Demand, Never> {
    let Ok(pending) = self.in_flight(ticket.source);
    let Ok(matched) = Identity::SCHEMA.equivalent(&pending, &Some(ticket));

    Ok(match matched {
      Equivalence::Equal => Demand::More,
      Equivalence::Different => Demand::Stop,
    })
  }

  fn active(&mut self, ticket: Ticket) -> Result<Option<&mut Progress>, Never> {
    let Ok(demand) = self.demand(ticket);

    Ok(match demand {
      Demand::More => self.providers.get_mut(&ticket.source),
      Demand::Stop => None,
    })
  }

  pub(super) fn preview(&mut self, update: Preview) -> Result<Reply, Never> {
    let Ok(current) = self.active(update.ticket);
    let progress = match current {
      Some(progress) => progress,
      None => return Ok(Reply::Stale),
    };
    let Ok(active) = progress.operation.progress(update.ticket.sequence);

    match active {
      Some(pending) => pending.show(update.matches),
      None => Ok(Reply::Stale),
    }
  }

  pub(super) fn apply(&mut self, answer: Answer) -> Result<Reply, Never> {
    let Ok(current) = self.active(answer.ticket);

    match current {
      Some(progress) => progress.finish(answer),
      None => Ok(Reply::Stale),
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
    let Ok(()) = self.append(&mut rows, sources, Source::Settings);
    let Ok(()) = self.append(&mut rows, sources, Source::Files);

    match (web, rows.as_slice()) {
      (Some(row), []) => rows.push(row),
      (Some(row), [_, ..]) => {
        let Ok(spaced) = row.with_space_above();
        rows.push(spaced);
      }
      (None, _) => {}
    }

    let Ok(()) = self.append(&mut rows, sources, Source::Folders);

    match rows.as_slice() {
      [] => {
        let Ok(said) = self.status();
        let Ok(placeholder) = Row::placeholder(said);
        rows.push(placeholder);
      }
      [_, ..] => {}
    }

    Ok(rows)
  }

  fn status(&self) -> Result<&'static str, Never> {
    let mut message = "No results";

    for progress in self.providers.values() {
      let Ok(status) = progress.status();

      match status {
        Status::Pending => return Ok("Searching…"),
        Status::Unavailable => message = "Some search sources are unavailable",
        Status::Idle | Status::Ready => {}
      }
    }

    Ok(message)
  }

  fn append(&self, rows: &mut Vec<Row>, sources: Sources, source: Source) -> Result<(), Never> {
    let Ok(state) = sources.state(source);

    match state {
      State::Excluded => return Ok(()),
      State::Included => {}
    }

    let Ok((_, title)) = source.preference();
    let hits = self
      .providers
      .values()
      .flat_map(|progress| {
        let Ok(matches) = progress.results();
        matches.and_then(|found| found.sections.get(&source))
      })
      .flatten()
      .map(|entry| {
        let Ok(row) = entry_row(entry);
        row
      });
    section(rows, title, hits)
  }
}

fn entry_row(entry: &Entry) -> Result<Row, Never> {
  let Ok(row) = Row::new(
    &entry.title,
    Aside(&entry.aside),
    Handler::Run(entry.words.clone()),
  );
  row.picturing(entry.picture.clone())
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

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{For, Menu, View};
  use console_application_settings::SettingsTab;
  use console_device_internal_programs::InternalProgram;
  use console_core_search::Search;
  use console_core_state_machine::MultiEffectMachine;
  use console_panel_user_interface::running::words_of;
  use console_program_contract::Command;

  fn search(provider: &Settings, text: &str) -> Result<Matches, SearchFault> {
    let Ok(results) = provider.search(text);
    let Ok(found) = Settings::present(results);
    let Ok(matches) = registered::<Settings>(found, Sources::default());
    Ok(matches)
  }

  #[derive(Debug)]
  struct MissingTicket;

  fn ticket(view: &View, source: ProviderId) -> Result<Ticket, MissingTicket> {
    let Ok(pending) = view.search.in_flight(source);
    pending.ok_or(MissingTicket)
  }

  fn path_completion(view: &View) -> Result<Option<&Completed>, MissingTicket> {
    let paths = view
      .search
      .providers
      .get(&ProviderId::Paths)
      .ok_or(MissingTicket)?;
    Ok(paths.completed.as_ref())
  }

  fn read(revision: u64) -> Result<Request, Never> {
    Ok(Request::ReadSearch {
      revisions: BTreeMap::from([(ProviderId::Settings, 0), (ProviderId::Paths, revision)]),
      sources: Sources::default(),
    })
  }

  #[test]
  fn a_late_scheduling_failure_cannot_settle_a_new_search()
  -> Result<(), Box<dyn std::error::Error>> {
    let menu = HostWorkers::run(console_core_concurrency_actors::boot::<Menu, _>(For::Opening))?;
    let result = replaced_worker(&menu.actor);
    let Ok(()) = HostWorkers::run(menu.scope.close());
    result
  }

  fn replaced_worker(menu: &MenuActor) -> Result<(), Box<dyn std::error::Error>> {
    let (settings, old) = initial_work(menu)?;
    verify_replacement(menu, settings, old)
  }

  fn initial_work(menu: &MenuActor) -> Result<(Ticket, Ticket), Box<dyn std::error::Error>> {
    let _focus = menu.send(Request::Typed("brightness".to_owned()))?;
    let Ok(first) = read(1);
    let issued = menu.send(first)?;
    let (settings, old) = match issued.as_slice() {
      [MenuEffect::Find(settings), MenuEffect::Find(paths)] => (*settings, *paths),
      _ => {
        return Err(Box::<dyn std::error::Error>::from(
          "missing initial search effects",
        ));
      }
    };
    Ok((settings, old))
  }

  fn verify_replacement(
    menu: &MenuActor,
    settings: Ticket,
    old: Ticket,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(second) = read(2);
    let replacement = menu.send(second)?;
    let active = match replacement.as_slice() {
      [MenuEffect::Find(ticket)] => *ticket,
      _ => return Err(Box::<dyn std::error::Error>::from("missing replacement")),
    };
    let unavailable = Workers {
      workers: BTreeMap::new(),
    };
    let Ok(()) = unavailable.schedule(menu, old);
    assert_eq!(current(menu, active), Ok(Demand::More));
    let Ok(index) = Settings::open();
    let Ok(()) = drive(menu, settings, &index, "brightness", Sources::default());
    assert_eq!(current(menu, settings), Ok(Demand::Stop));
    let view = menu.get()?;
    let Ok(rows) = view.search.sections(Sources::default(), Vec::new(), None);
    assert!(matches!(rows.as_slice(), [heading, _, ..] if heading.says == "Settings"));
    assert_eq!(current(menu, active), Ok(Demand::More));
    Ok(())
  }

  fn sound_preview(ticket: Ticket) -> Result<Request, Never> {
    let file = Entry {
      title: "sound.wav".to_owned(),
      aside: String::new(),
      picture: console_panel_user_interface::page::Picture::Space,
      words: Vec::new(),
    };
    Ok(Request::Preview(Preview {
      ticket,
      matches: Matches {
        revision: 1,
        sections: BTreeMap::from([(Source::Files, vec![file])]),
      },
    }))
  }

  #[test]
  fn previews_supply_rows_without_settling_or_reviving_a_search() -> Result<(), MissingTicket> {
    let Ok(initial) = Menu::initial_transition(&For::Opening, None);
    let Ok(typed) = Menu::transition(initial.state, Request::Typed("sound".to_owned()));
    let Ok(first) = read(1);
    let Ok(started) = Menu::transition(typed.state, first);
    let active = ticket(&started.state, ProviderId::Paths)?;
    let preview = || {
      let Ok(request) = sound_preview(active);
      request
    };
    let Ok(shown) = Menu::transition(started.state, preview());
    assert!(matches!(
      shown.effects.as_slice(),
      [MenuEffect::RefreshRows]
    ));
    let Ok(duplicate) = Menu::transition(shown.state.clone(), preview());
    assert!(duplicate.effects.is_empty());
    let Ok(rows) = shown
      .state
      .search
      .sections(Sources::default(), Vec::new(), None);
    assert!(matches!(rows.as_slice(), [_, item] if item.says == "sound.wav"));
    let pending = ticket(&shown.state, ProviderId::Paths)?;
    assert_eq!(pending, active);
    let completion = path_completion(&shown.state)?;
    assert!(completion.is_none());
    let Ok(revision) = read(2);
    let Ok(next) = Menu::transition(shown.state.clone(), revision);
    let Ok(stale) = Menu::transition(next.state, preview());
    assert!(stale.effects.is_empty());
    let failed = Request::Found(Answer {
      ticket: active,
      outcome: Err(SearchFault::IndexChanged),
    });
    let Ok(done) = Menu::transition(shown.state, failed);
    let Ok(late) = Menu::transition(done.state, preview());
    assert!(late.effects.is_empty());
    let Ok(after) = late
      .state
      .search
      .sections(Sources::default(), Vec::new(), None);
    assert!(matches!(after.as_slice(), [row] if row.says == "Searching…"));
    Ok(())
  }

  #[test]
  fn only_the_replacement_refreshes_rows_once_for_the_same_word() -> Result<(), MissingTicket> {
    let Ok(initial) = Menu::initial_transition(&For::Opening, None);
    let Ok(typed) = Menu::transition(initial.state, Request::Typed("sound".to_owned()));
    let Ok(first) = read(1);
    let Ok(started) = Menu::transition(typed.state, first);
    let old = ticket(&started.state, ProviderId::Paths)?;
    let other = ticket(&started.state, ProviderId::Settings)?;
    assert_eq!(other.sequence, old.sequence);
    let Ok(second) = read(2);
    let Ok(replaced) = Menu::transition(started.state, second);
    let active = ticket(&replaced.state, ProviderId::Paths)?;
    assert_ne!(old.sequence, active.sequence);
    assert!(matches!(
      replaced.effects.as_slice(),
      [MenuEffect::Find(issued)] if *issued == active
    ));

    let found = Matches {
      revision: active.revision,
      ..Matches::default()
    };

    for outcome in [Ok(found), Err(SearchFault::IndexUnavailable)] {
      let stale = Answer {
        ticket: old,
        outcome,
      };
      check_replacement(replaced.state.clone(), active, other, stale)?;
    }

    Ok(())
  }

  fn check_replacement(
    state: View,
    active: Ticket,
    other: Ticket,
    stale: Answer,
  ) -> Result<(), MissingTicket> {
    let old = stale.ticket;
    let outcome = stale.outcome.clone();
    let Ok(late) = Menu::transition(state, Request::Found(stale));
    assert!(late.effects.is_empty());
    let still_pending = ticket(&late.state, ProviderId::Paths)?;
    assert!(still_pending == active);
    let ignored = path_completion(&late.state)?;
    assert!(ignored.is_none());
    let answer = || {
      Request::Found(Answer {
        ticket: active,
        outcome: outcome.clone(),
      })
    };
    let Ok(done) = Menu::transition(late.state, answer());
    assert!(matches!(done.effects.as_slice(), [MenuEffect::RefreshRows]));
    let Ok(again) = Menu::transition(done.state, answer());
    assert!(again.effects.is_empty());
    let failure = Request::Found(Answer {
      ticket: old,
      outcome: Err(SearchFault::IndexRestarted),
    });
    let Ok(after) = Menu::transition(again.state, failure);
    assert!(after.effects.is_empty());
    let unaffected = ticket(&after.state, ProviderId::Settings)?;
    assert!(unaffected == other);
    let stored = path_completion(&after.state)?;
    let completed = stored.ok_or(MissingTicket)?;
    assert_eq!(completed.revision, active.revision);
    assert!(matches!(
      (&outcome, &completed.outcome),
      (Ok(_), Ok(_))
        | (
          Err(SearchFault::IndexUnavailable),
          Err(SearchFault::IndexUnavailable)
        )
    ));
    assert!(matches!(
      after.state.search.in_flight(ProviderId::Paths),
      Ok(None)
    ));

    Ok(())
  }

  #[test]
  fn clearing_and_retyping_the_same_word_cannot_revive_old_replies() -> Result<(), MissingTicket>
  {
    let Ok(initial) = Menu::initial_transition(&For::Opening, None);
    let word = || Request::Typed("sound".to_owned());
    let Ok(typed) = Menu::transition(initial.state, word());
    let Ok(first) = read(1);
    let Ok(started) = Menu::transition(typed.state, first);
    let old = ticket(&started.state, ProviderId::Paths)?;
    let Ok(second) = read(2);
    let Ok(replaced) = Menu::transition(started.state, second);
    let active = ticket(&replaced.state, ProviderId::Paths)?;
    let Ok(cleared) = Menu::transition(replaced.state, Request::Typed(String::new()));
    let Ok(retyped) = Menu::transition(cleared.state, word());
    let Ok(retry) = read(1);
    let Ok(restarted) = Menu::transition(retyped.state, retry);
    let current = ticket(&restarted.state, ProviderId::Paths)?;
    let mut view = restarted.state;

    for cancelled in [old, active] {
      let stale = Request::Found(Answer {
        ticket: cancelled,
        outcome: Ok(Matches::default()),
      });
      let Ok(late) = Menu::transition(view, stale);
      assert!(late.effects.is_empty());
      let still_pending = ticket(&late.state, ProviderId::Paths)?;
      assert!(still_pending == current);
      view = late.state;
    }

    Ok(())
  }

  #[test]
  fn a_provider_runs_when_any_of_its_sections_is_enabled() {
    let Ok(no_files) = Sources::default().with(Source::Files, State::Excluded);
    let Ok(no_paths) = no_files.with(Source::Folders, State::Excluded);
    let Ok(no_search) = no_paths.with(Source::Settings, State::Excluded);
    let Ok(paths) = ProviderId::Paths.registration();
    assert_eq!(paths.enabled(no_files), Ok(State::Included));
    assert_eq!(paths.enabled(no_paths), Ok(State::Excluded));
    let Ok(revisions) = Workers::revisions(no_search);
    assert!(revisions.is_empty());
  }

  #[test]
  fn a_wrong_revision_cannot_finish_the_pending_sequence() -> Result<(), MissingTicket> {
    let mut results = Results::default();
    let Ok(_) = results.request(ProviderId::Paths, 5);
    let Ok(pending) = results.in_flight(ProviderId::Paths);
    let current = pending.ok_or(MissingTicket)?;
    let wrong = Ticket {
      revision: 4,
      ..current
    };
    let Ok(reply) = results.apply(Answer {
      ticket: wrong,
      outcome: Err(SearchFault::IndexChanged),
    });
    assert!(matches!(reply, Reply::Stale));
    assert_eq!(results.in_flight(ProviderId::Paths), Ok(Some(current)));
    assert_eq!(results.demand(wrong), Ok(Demand::Stop));
    assert_eq!(results.demand(current), Ok(Demand::More));
    Ok(())
  }

  #[test]
  fn provider_replies_keep_their_own_revisions_and_respect_visibility()
  -> Result<(), MissingTicket> {
    let mut results = Results::default();
    let Ok(_) = results.request(ProviderId::Settings, 0);
    let Ok(_) = results.request(ProviderId::Paths, 5);
    let Ok(pending) = results.in_flight(ProviderId::Paths);
    let ticket = pending.ok_or(MissingTicket)?;
    let entry = |name: &str| Entry {
      title: name.to_owned(),
      aside: String::new(),
      picture: console_panel_user_interface::page::Picture::Space,
      words: Vec::new(),
    };
    let found = Matches {
      revision: 6,
      sections: BTreeMap::from([
        (Source::Files, vec![entry("notes.txt")]),
        (Source::Folders, vec![entry("notes")]),
      ]),
    };
    let Ok(reply) = results.apply(Answer {
      ticket,
      outcome: Ok(found),
    });
    assert!(matches!(reply, Reply::Applied));
    assert!(matches!(
      results.request(ProviderId::Paths, 6),
      Ok(SearchWork::Current)
    ));
    let Ok(settings) = results.in_flight(ProviderId::Settings);
    assert!(settings.is_some());
    let Ok(sources) = Sources::default().with(Source::Files, State::Excluded);
    let Ok(rows) = results.sections(sources, Vec::new(), None);
    let names: Vec<_> = rows.iter().map(|row| row.says.as_str()).collect();
    assert_eq!(names, ["Folders", "notes"]);
    Ok(())
  }

  #[test]
  fn restart_opens_power_and_sleep_without_requesting_a_restart() -> Result<(), MissingTicket> {
    let mut results = Results::default();
    let Ok(_) = results.request(ProviderId::Settings, 0);
    let Ok(pending) = results.in_flight(ProviderId::Settings);
    let ticket = pending.ok_or(MissingTicket)?;
    let Ok(index) = Settings::open();
    let outcome = search(&index, "restart");
    let Ok(_) = results.apply(Answer { ticket, outcome });
    let Ok(rows) = results.sections(Sources::default(), Vec::new(), None);
    let Ok(title) = SettingsTab::Battery.title();
    let Ok(panel) = Command::internal(InternalProgram::SettingsPanel, &[&title]);
    let Ok(expected) = words_of(&panel);
    assert!(matches!(rows.as_slice(), [heading, _] if heading.says == "Settings"));
    assert!(matches!(rows.as_slice(), [_, result] if result.says == title));
    assert!(
      matches!(rows.as_slice(), [_, Row { does: Some(Handler::Run(words)), .. }]
      if words == &expected)
    );
    Ok(())
  }

  #[test]
  fn a_late_result_cannot_return_to_a_cleared_query() -> Result<(), MissingTicket> {
    let mut results = Results::default();
    assert!(matches!(
      results.request(ProviderId::Settings, 0),
      Ok(SearchWork::Find(_))
    ));
    let Ok(pending) = results.in_flight(ProviderId::Settings);
    let ticket = pending.ok_or(MissingTicket)?;
    let Ok(index) = Settings::open();
    let outcome = search(&index, "brightness");
    let answer = Answer { ticket, outcome };

    let Ok(()) = results.clear();
    assert!(matches!(results.apply(answer), Ok(Reply::Stale)));
    assert_eq!(results.status(), Ok("No results"));

    Ok(())
  }

  #[test]
  fn a_failure_is_applied_only_to_the_request_that_produced_it() -> Result<(), MissingTicket> {
    let mut results = Results::default();
    assert!(matches!(
      results.request(ProviderId::Paths, 1),
      Ok(SearchWork::Find(_))
    ));
    let Ok(first) = results.in_flight(ProviderId::Paths);
    let old = first.ok_or(MissingTicket)?;
    assert!(matches!(
      results.request(ProviderId::Paths, 2),
      Ok(SearchWork::Find(_))
    ));
    let Ok(replacement) = results.in_flight(ProviderId::Paths);
    let active = replacement.ok_or(MissingTicket)?;
    let stale = Answer {
      ticket: old,
      outcome: Err(SearchFault::IndexUnavailable),
    };
    let failed = Answer {
      ticket: active,
      outcome: Err(SearchFault::IndexRestarted),
    };

    assert!(matches!(results.apply(stale), Ok(Reply::Stale)));
    assert!(matches!(results.apply(failed), Ok(Reply::Applied)));
    assert!(matches!(
      results.request(ProviderId::Paths, 2),
      Ok(SearchWork::Current)
    ));
    assert!(matches!(
      results
        .providers
        .get(&ProviderId::Paths)
        .and_then(|progress| progress.completed.as_ref()),
      Some(Completed {
        outcome: Err(SearchFault::IndexRestarted),
        ..
      })
    ));

    Ok(())
  }
}
