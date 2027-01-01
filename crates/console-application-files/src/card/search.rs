//! Each page owns one lazily started reader. Its wake only asks the actor
//! for current work on that mount, and every publication checks the ticket.

use std::sync::OnceLock;

use console_core_concurrency_actors::Actor;
use console_operating_system_workers::{HostWorkers, Latest, WorkerStopped};
use console_operating_system_atomic_writes::LocalFiles;
use console_core_effect::sink::Demand;
use console_core_iteration::RejectSome;
use console_core_never::Never;
use console_panel_user_interface::frames::{Notice, tell};
use console_program_contract::{Effect, Event};

use super::{Files, FilesEffect, FilesEvent, looking, search_notes, timing};
use crate::standing::search::{PageId, Request, Snapshot, Ticket, View, Work};

type RecordTiming = fn(console_program_response_times::Waiting) -> Result<(), Never>;

pub(super) struct Reader {
  actor: Actor<Files>,
  page: PageId,
  record: RecordTiming,
  worker: OnceLock<Latest>,
}

impl Reader {
  pub(super) fn new(
    actor: Actor<Files>,
    page: PageId,
    record: RecordTiming,
  ) -> Result<Self, Never> {
    Ok(Self {
      actor,
      page,
      record,
      worker: OnceLock::new(),
    })
  }

  pub(super) fn rows(&self) -> Result<Option<Snapshot>, Never> {
    let Ok(snapshot) = self.snapshot();

    match snapshot {
      Some(Snapshot::Search(_, _, View::Idle)) => {}
      Some(
        Snapshot::Browse(_, _)
        | Snapshot::Search(_, _, View::Searching(_) | View::Ready(_) | View::Unavailable),
      )
      | None => return Ok(snapshot),
    }

    let read = Event::Custom(FilesEvent::Search(Request::Read(self.page)));

    match self.actor.send(read).as_deref() {
      Ok([Effect::Custom(FilesEffect::Find(ticket))]) => {
        let Ok(()) = self.schedule(*ticket);
      }
      Ok(_) => {}
      Err(_closed_or_restarted) => return Ok(None),
    }

    self.snapshot()
  }

  fn snapshot(&self) -> Result<Option<Snapshot>, Never> {
    let page = self.page;
    Ok(
      match self.actor.project(move |state| state.snapshot(page)) {
        Ok(rows) => rows,
        Err(_closed) => None,
      },
    )
  }

  fn schedule(&self, ticket: Ticket) -> Result<(), Never> {
    let Ok(worker) = self.worker();

    match worker.map(Latest::schedule) {
      Some(Ok(())) => Ok(()),
      None | Some(Err(WorkerStopped)) => {
        let Ok(_stopped) = publish(&self.actor, Request::Failed(ticket));
        Ok(())
      }
    }
  }

  #[doc = "A refused start leaves the slot empty so the next query can try again."]
  fn worker(&self) -> Result<Option<&Latest>, Never> {
    match self.worker.get() {
      Some(worker) => Ok(Some(worker)),
      None => self.start_worker(),
    }
  }

  fn start_worker(&self) -> Result<Option<&Latest>, Never> {
    let actor = self.actor.clone();
    let page = self.page;
    let record = self.record;
    let start = Latest::start("files search".to_owned(), move || run(&actor, page, record));
    let worker = match HostWorkers::run(start) {
      Ok(started) => started,
      Err(fault) => {
        console_core_logging::warn!("files: starting a search: {fault}");
        return Ok(None);
      }
    };

    match self.worker.set(worker) {
      Ok(()) => {}
      Err(spare) => {
        let Ok(()) = close_worker(spare);
      }
    }

    Ok(self.worker.get())
  }

  fn close(&mut self) -> Result<(), Never> {
    match self.worker.take() {
      Some(worker) => {
        let request = Request::Invalidate(self.page);
        let _closed = self.actor.send(Event::Custom(FilesEvent::Search(request)));
        let Ok(()) = close_worker(worker);
      }
      None => {}
    }

    Ok(())
  }
}

fn close_worker(worker: Latest) -> Result<(), Never> {
  match worker.close() {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("files: closing a search: {fault:?}"),
  }

  Ok(())
}

impl Drop for Reader {
  fn drop(&mut self) {
    let Ok(()) = console_core_state_machine::portable::run_on_drop(
      Self::close,
      self,
      "The final page callback owns the search reader and must revoke its work before joining the worker.",
    );
  }
}

fn publish(actor: &Actor<Files>, request: Request) -> Result<Demand, Never> {
  let event = Event::Custom(FilesEvent::Search(request));

  match actor.send(event).as_deref() {
    Ok([Effect::Custom(FilesEffect::RefreshSearch)]) => {
      let Ok(()) = tell(Notice::Rows);
      Ok(Demand::More)
    }
    Ok(_) => Ok(Demand::Stop),
    Err(_closed_or_restarted) => Ok(Demand::Stop),
  }
}

fn run(actor: &Actor<Files>, page: PageId, record: RecordTiming) -> Result<(), Never> {
  match actor.project(move |state| state.work(page)) {
    Ok(Some(work)) => walk(actor, work, record),
    Ok(None) => Ok(()),
    Err(_closed) => Ok(()),
  }
}

fn walk(
  actor: &Actor<Files>,
  Work {
    ticket,
    folder,
    word,
  }: Work,
  record: RecordTiming,
) -> Result<(), Never> {
  let Ok(mut elapsed) = timing("search");
  let search = looking::search(&folder, &word, |offset, rows| match rows.as_slice() {
    [] => current(actor, ticket),
    [_, ..] => publish(
      actor,
      Request::Append {
        ticket,
        offset,
        rows,
      },
    ),
  });
  let Ok(outcome) = LocalFiles::run(search);
  let searched = match outcome {
    Some(searched) => searched,
    None => {
      let Ok(_stopped) = publish(actor, Request::Failed(ticket));
      return Ok(());
    }
  };
  let Ok(()) = console_program_response_times::LocalTiming::run(elapsed.mark("search"));
  let Ok(()) = search_notes(&mut elapsed, &searched);
  let Ok(_done) = publish(actor, Request::Finished(ticket, searched.found));
  record(elapsed)
}

fn current(actor: &Actor<Files>, ticket: Ticket) -> Result<Demand, Never> {
  let active = actor.project(move |state| state.searches.ticket(ticket.tab));

  Ok(match active {
    Ok(pending) => pending
      .reject(|candidate| *candidate != ticket)
      .map_or(Demand::Stop, |_| Demand::More),
    Err(_closed) => Demand::Stop,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::places::Place;
  use crate::standing::{ListingEvent, Standing};
  use console_operating_system_atomic_writes::filesystem;
  use console_operating_system_temporary_directories::{self, LocalTemporaryDirectories};

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn a_reader_drains_the_requested_walk_and_repaints_without_starting_another()
  -> Result<(), Failure> {
    let path = LocalTemporaryDirectories::run(console_operating_system_temporary_directories::private(
      "files-search-reader",
    ))?;
    let Ok(folder) = filesystem::TemporaryPath::directory(path, |_, fault| {
      console_core_logging::warn!("cleaning up search test: {fault}")
    });
    let nested = folder.join("child").join("note-b");
    LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(&nested, b""))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &folder.join("note-a"),
      b"",
    ))?;
    let Ok(place) = Place::new("Test", folder.to_path_buf());
    let Ok(state) = Standing::of(vec![place]);
    let Ok(page) = state.searches.page(0);
    let console_core_concurrency_actors::Booted { actor, scope, .. } =
      HostWorkers::run(console_core_concurrency_actors::boot::<Files, _>(state))?;
    let result = read_and_repaint(actor, page);
    let Ok(()) = HostWorkers::run(scope.close());
    folder.remove()?;
    result
  }

  fn read_and_repaint(actor: Actor<Files>, page: PageId) -> Result<(), Failure> {
    let typed = FilesEvent::Listing(ListingEvent::Typed {
      tab: 0,
      word: "note".to_owned(),
    });
    let _requested = actor.send(Event::Custom(typed))?;
    let Ok(mut reader) = Reader::new(actor, page, |_elapsed| Ok(()));
    let Ok(first) = reader.rows();
    assert!(matches!(
      first,
      Some(Snapshot::Search(_, _, View::Searching(_) | View::Ready(_)))
    ));
    let worker = reader.worker.take().ok_or("missing reader")?;
    assert_eq!(worker.close(), Ok(()));
    let Ok(repainted) = reader.rows();
    let rows = match repainted {
      Some(Snapshot::Search(_, _, View::Ready(rows))) => rows,
      Some(
        Snapshot::Browse(_, _)
        | Snapshot::Search(_, _, View::Searching(_) | View::Idle | View::Unavailable),
      )
      | None => return Err(Failure::from("reader discarded the completed walk")),
    };
    let names: Vec<_> = rows.iter().map(|row| row.thing.name.as_str()).collect();
    assert_eq!(names, ["note-a", "note-b"]);
    assert!(reader.worker.get().is_none());
    Ok(())
  }
}
