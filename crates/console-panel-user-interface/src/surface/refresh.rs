//! One computed listing per page can be in flight. A burst requests one more
//! read and suppresses both the stale rows and their completion callback.
//! Each submission owns a fresh reply channel. Leaving the page drops that
//! receiver, so a late reply cannot be mistaken for the next page's listing.

use super::{Dirty, Page, Reading, RowReader, Stale, State, apply_rows, effects, nth};
use crate::page::{LoadedRows, Rows};
use console_core_state_machine::refresh::{self, Effect, Policy, Publish, Refresh, Request};
use console_core_state_machine::{MultiEffectMachine, Never, Queue, Service};
use console_core_time::{Duration, ElapsedTime};
use console_operating_system_waiting::clock::{Instant, SystemMonotonicClock};
use std::sync::mpsc::TryRecvError;

const POLICY: Policy = Policy {
  publish: Publish::Latest,
  reading: &[Service::WorkQueue, Service::Channels],
  publishing: &[Service::Panels],
};

pub(super) trait Reader {
  fn read(&mut self, page: &Page) -> Result<Reading, Never>;
}

impl Reader for RowReader {
  fn read(&mut self, page: &Page) -> Result<Reading, Never> {
    RowReader::read(self, page)
  }
}

enum Reply {
  Loaded(LoadedRows),
  Disconnected,
}

pub(super) struct RowRefresh {
  state: refresh::State,
  effects: Queue<Effect<Reply>>,
  ids: refresh::ReadIds,
  pending: Option<(refresh::ReadId, Reading)>,
  next_read: Option<Instant>,
}

impl RowRefresh {
  pub(super) fn new() -> Result<Self, Never> {
    let Ok(mut effects) = Queue::unbounded();
    let Ok(state) = Refresh::initialize(&POLICY, None, &mut effects);
    Ok(Self {
      state,
      effects,
      ids: refresh::ReadIds::default(),
      pending: None,
      next_read: None,
    })
  }

  pub(super) fn pending(&self) -> Result<Option<&Reading>, Never> {
    Ok(self.pending.as_ref().map(|(_, reading)| reading))
  }

  pub(super) fn wait(&self) -> Result<Option<Duration>, Never> {
    let Some(deadline) = self.next_read else {
      return Ok(None);
    };
    let Ok(now) = SystemMonotonicClock::observe();
    Ok(Some(deadline.time_since_or_zero(now)))
  }

  pub(super) fn leave(&mut self) -> Result<(), Never> {
    self.next_read = None;
    self.pending = None;
    let Ok(initial) = Refresh::initialize(&POLICY, None, &mut self.effects);
    self.state = initial;
    Ok(())
  }

  #[doc = "Invalidation wins even if a reply was already queued on this wakeup."]
  pub(super) fn update(
    &mut self,
    state: &mut State,
    reader: &mut impl Reader,
    stale: &mut Stale,
    dirty: &mut Dirty,
  ) -> Result<(), Never> {
    let Ok(current) = nth(&state.model.pages, state.model.here);
    let page = match current {
      Some(page) => page,
      None => return Ok(()),
    };

    let Ok(wait) = self.wait();
    if wait == Some(Duration::ZERO) {
      *stale = Stale::Yes;
    }
    let invalidation = std::mem::replace(stale, Stale::No);

    match (invalidation, &page.rows) {
      (Stale::Yes, Rows::Fixed(_) | Rows::Immediate(_)) => {
        let Ok(rows) = page.rows.read();
        let Ok(()) = apply_rows(state, rows);
        *dirty = Dirty::Yes;
        return Ok(());
      }
      (Stale::Yes, Rows::Computed(_)) => {
        let Ok(request) = self.ids.request();
        let Ok(next) = Refresh::handle(self.state, request, &mut self.effects);
        self.state = next;
      }
      (Stale::No, _) => {}
    }

    let Ok(()) = self.receive();
    let Ok(accepted) = self.run_effects(reader, page);
    publish(accepted, state, dirty)
  }

  fn receive(&mut self) -> Result<(), Never> {
    let (id, reading) = match &self.pending {
      Some((id, reading)) => (*id, reading),
      None => return Ok(()),
    };
    let answer = match reading.arrived.try_recv() {
      Ok(rows) => Reply::Loaded(rows),
      Err(TryRecvError::Disconnected) => Reply::Disconnected,
      Err(TryRecvError::Empty) => return Ok(()),
    };
    self.pending = None;
    let Ok(next) = Refresh::handle(
      self.state,
      Request::Completed(id, answer),
      &mut self.effects,
    );
    self.state = next;
    Ok(())
  }

  fn run_effects(
    &mut self,
    reader: &mut impl Reader,
    page: &Page,
  ) -> Result<Option<Reply>, Never> {
    let Ok(effects) = self.effects.drain();
    let mut accepted = None;

    for effect in effects {
      match effect {
        Effect::Read(id, _) => {
          self.next_read = None;
          let Ok(started) = reader.read(page);
          self.pending = Some((id, started));
        }
        Effect::Publish(_, answer) => {
          self.next_read = page.refresh_seconds.and_then(|seconds| {
            let Ok(now) = SystemMonotonicClock::observe();
            now.checked_add(Duration::from_secs(u64::from(seconds.get())))
          });
          accepted = Some(answer);
        }
      }
    }

    Ok(accepted)
  }
}

fn publish(accepted: Option<Reply>, state: &mut State, dirty: &mut Dirty) -> Result<(), Never> {
  match accepted {
    None => return Ok(()),
    Some(Reply::Disconnected) => {}
    Some(Reply::Loaded(loaded)) => {
      let Ok(()) = apply_rows(state, loaded.rows);

      match loaded.after {
        Some(after) => {
          let Ok(()) = effects::dispatch(
            &mut state.model,
            &state.rows,
            effects::Source::Page,
            |showing, _| after(showing),
          );
        }
        None => {}
      }
    }
  }

  *dirty = Dirty::Yes;
  Ok(())
}
