//! A tab owns its result rows. Repainting never restarts a walk. Keep the
//! generation even when a mount disappears and its tab number is reused.
//! A page belongs to one list of mounts. A delayed wake or page teardown
//! cannot start or invalidate work on a page that inherited the same number.

use std::collections::BTreeMap;
use std::path::PathBuf;

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::RejectSome;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_operation_slots::{InsertError, OperationSlot, SlotEntry};
use console_core_state_machine::Transition;
use console_program_contract::Effect;

use super::{Destination, FilesEffect, Standing, here, onto, search_text};
use crate::looking::Found;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
  pub(crate) tab: u32,
  generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageId {
  tab: u32,
  mounts: Option<u64>,
}

impl PageId {
  pub(crate) fn current(self, state: &Standing) -> Result<Option<u32>, Never> {
    Ok(
      self
        .mounts
        .reject(|issued| Some(*issued) != state.searches.mounts)
        .map(|_| self.tab),
    )
  }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Request {
  Read(PageId),
  Append {
    ticket: Ticket,
    offset: u32,
    rows: Vec<Found>,
  },
  Finished(Ticket, Vec<Found>),
  Failed(Ticket),
  Invalidate(PageId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Pending {
  pub(crate) ticket: Ticket,
  found: Vec<Found>,
}

impl Pending {
  fn append(&mut self, offset: u32, rows: Vec<Found>) -> Result<Option<FilesEffect>, Never> {
    let Ok(count) = fitted::<_, u32>(self.found.len());
    let Ok(room) = index(crate::looking::ENOUGH.within_limits_subtract(count));

    match (count.cmp(&offset), rows.as_slice(), room) {
      (core::cmp::Ordering::Equal, [_, ..], 1..) => {
        self.found.extend(rows.into_iter().take(room));
        Ok(Some(FilesEffect::RefreshSearch))
      }
      _ => Ok(None),
    }
  }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum Results {
  #[default]
  Idle,
  Ready(Vec<Found>),
  Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Searches {
  mounts: Option<u64>,
  tabs: BTreeMap<u32, OperationSlot<Pending, Results>>,
}

impl Default for Searches {
  fn default() -> Self {
    Self {
      mounts: Some(0),
      tabs: BTreeMap::new(),
    }
  }
}

pub(crate) struct Work {
  pub(crate) ticket: Ticket,
  pub(crate) folder: PathBuf,
  pub(crate) word: String,
}

pub(crate) enum View {
  Idle,
  Searching(Vec<Found>),
  Ready(Vec<Found>),
  Unavailable,
}

pub(crate) enum Snapshot {
  Browse(PathBuf, Destination),
  Search(PathBuf, String, View),
}

impl Searches {
  pub(crate) fn page(&self, tab: u32) -> Result<PageId, Never> {
    Ok(PageId {
      tab,
      mounts: self.mounts,
    })
  }

  pub(super) fn invalidate(&mut self, tab: u32) -> Result<(), Never> {
    match self.tabs.get_mut(&tab) {
      Some(slot) => {
        let Ok(()) = slot.clear(Results::Idle);
        Ok(())
      }
      None => Ok(()),
    }
  }

  pub(super) fn reset(&mut self) -> Result<(), Never> {
    self.mounts = self.mounts.and_then(|version| version.checked_add(1));

    for slot in self.tabs.values_mut() {
      let Ok(()) = slot.clear(Results::Idle);
    }

    Ok(())
  }

  fn start(&mut self, tab: u32) -> Result<Option<FilesEffect>, Never> {
    let slot = self.tabs.entry(tab).or_insert_with(|| {
      let Ok(empty) = OperationSlot::vacant(Results::Idle, 0);
      empty
    });
    let Ok(entry) = slot.entry();

    match entry {
      SlotEntry::Occupied(_) | SlotEntry::Vacant(Results::Ready(_) | Results::Unavailable) => {
        return Ok(None);
      }
      SlotEntry::Vacant(Results::Idle) => {}
    }

    match slot.insert_with(|generation| Pending {
      ticket: Ticket { tab, generation },
      found: Vec::new(),
    }) {
      Ok(generation) => Ok(Some(FilesEffect::Find(Ticket { tab, generation }))),
      Err(InsertError::Occupied) => Ok(None),
      Err(InsertError::Exhausted) => {
        let Ok(()) = slot.clear(Results::Unavailable);
        Ok(None)
      }
    }
  }

  fn append(
    &mut self,
    ticket: Ticket,
    offset: u32,
    rows: Vec<Found>,
  ) -> Result<Option<FilesEffect>, Never> {
    let slot = match self.tabs.get_mut(&ticket.tab) {
      Some(slot) => slot,
      None => return Ok(None),
    };
    let Ok(active) = slot.get_mut(ticket.generation);

    match active {
      Some(pending) => pending.append(offset, rows),
      None => Ok(None),
    }
  }

  fn finish(&mut self, ticket: Ticket, result: Results) -> Result<Option<FilesEffect>, Never> {
    let slot = match self.tabs.get_mut(&ticket.tab) {
      Some(slot) => slot,
      None => return Ok(None),
    };
    let Ok(removed) = slot.remove(ticket.generation, result);
    Ok(removed.map(|_| FilesEffect::RefreshSearch))
  }

  fn entry(&self, tab: u32) -> Result<Option<SlotEntry<&Pending, &Results>>, Never> {
    let Ok(entry) = self.tabs.get(&tab).map(OperationSlot::entry).transpose();
    Ok(entry)
  }

  pub(crate) fn ticket(&self, tab: u32) -> Result<Option<Ticket>, Never> {
    let Ok(entry) = self.entry(tab);
    Ok(match entry {
      Some(SlotEntry::Occupied(active)) => Some(active.ticket),
      Some(SlotEntry::Vacant(_)) | None => None,
    })
  }

  pub(crate) fn view(&self, tab: u32) -> Result<View, Never> {
    let Ok(entry) = self.entry(tab);
    Ok(match entry {
      Some(SlotEntry::Occupied(active)) => View::Searching(active.found.clone()),
      Some(SlotEntry::Vacant(Results::Ready(rows))) => View::Ready(rows.clone()),
      Some(SlotEntry::Vacant(Results::Idle)) | None => View::Idle,
      Some(SlotEntry::Vacant(Results::Unavailable)) => View::Unavailable,
    })
  }
}

impl Standing {
  pub(crate) fn work(&self, page: PageId) -> Result<Option<Work>, Never> {
    let Ok(owner) = page.current(self);
    let tab = match owner {
      Some(tab) => tab,
      None => return Ok(None),
    };
    let Ok(pending) = self.searches.ticket(tab);
    let ticket = match pending {
      Some(ticket) => ticket,
      None => return Ok(None),
    };
    let Ok(folder) = here(self, tab);
    let Ok(word) = search_text(self, tab);
    Ok(Some(Work {
      ticket,
      folder,
      word,
    }))
  }

  fn browsing(&self, tab: u32) -> Result<Option<Destination>, Never> {
    let Ok(destination) = onto(self, tab);
    let Ok(word) = search_text(self, tab);

    Ok(match (destination, word.trim().as_bytes()) {
      (Destination::Folder, [_, ..]) => None,
      (other, _) => Some(other),
    })
  }

  pub(crate) fn snapshot(&self, page: PageId) -> Result<Option<Snapshot>, Never> {
    let Ok(owner) = page.current(self);
    let tab = match owner {
      Some(tab) => tab,
      None => return Ok(None),
    };
    let Ok(path) = here(self, tab);
    let Ok(destination) = self.browsing(tab);
    Ok(Some(match destination {
      Some(onto) => Snapshot::Browse(path, onto),
      None => {
        let Ok(folder) = super::called(self, tab);
        let Ok(view) = self.searches.view(tab);
        Snapshot::Search(path, folder, view)
      }
    }))
  }

  fn read_search(&mut self, page: PageId) -> Result<Option<FilesEffect>, Never> {
    let Ok(owner) = page.current(self);
    let tab = match owner {
      Some(tab) => tab,
      None => return Ok(None),
    };
    let Ok(destination) = self.browsing(tab);

    match destination {
      Some(
        Destination::Folder
        | Destination::Here { .. }
        | Destination::Ways { .. }
        | Destination::Programs { .. },
      ) => Ok(None),
      None => self.searches.start(tab),
    }
  }

  fn invalidate_page(&mut self, page: PageId) -> Result<Option<FilesEffect>, Never> {
    let Ok(owner) = page.current(self);

    match owner {
      Some(tab) => {
        let Ok(()) = self.searches.invalidate(tab);
      }
      None => {}
    }

    Ok(None)
  }

  pub(super) fn search(
    mut self,
    request: Request,
  ) -> Result<Transition<Self, Effect<FilesEffect>>, Never> {
    let Ok(effect) = match request {
      Request::Read(page) => self.read_search(page),
      Request::Append {
        ticket,
        offset,
        rows,
      } => self.searches.append(ticket, offset, rows),
      Request::Finished(ticket, mut rows) => {
        let Ok(limit) = console_core_number_conversion::index(crate::looking::ENOUGH);
        rows.truncate(limit);
        self.searches.finish(ticket, Results::Ready(rows))
      }
      Request::Failed(ticket) => self.searches.finish(ticket, Results::Unavailable),
      Request::Invalidate(page) => self.invalidate_page(page),
    };
    Transition::new(self, effect.into_iter().map(Effect::Custom).collect())
  }
}
