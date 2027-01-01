//! Watch the current page and submit its row reads.

use super::Stale;
use crate::page::{Page, Row};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_device_events_client::again::Worth;
use console_device_events_client::subscription;
use console_device_events_client::subscription::{Delivery, Endpoint, Received, Subscriptions};
use console_program_contract::EventGroup;
use std::collections::BTreeSet;
use std::sync::mpsc;

const FRONT_EVENTS: u16 = 32;

pub(super) struct InFront {
  pub(super) watching: crate::watch::Watches,
  subscriptions: Subscriptions,
  now: BTreeSet<EventGroup>,
  events: mpsc::Receiver<Received>,
}

impl InFront {
  pub(super) fn none() -> Result<Self, Never> {
    Self::on(Endpoint::Default)
  }

  pub(super) fn on(endpoint: Endpoint<'_>) -> Result<Self, Never> {
    let Ok(capacity) = index(FRONT_EVENTS);
    let (tell, events) = mpsc::sync_channel(capacity);
    let Ok(subscriptions) = subscription::LocalSubscriptions::run(subscription::connect_with(
      endpoint,
      &[],
      move |event| match tell.try_send(event) {
        Ok(()) | Err(mpsc::TrySendError::Full(_)) => {
          let Ok(()) = crate::frames::subscription_ready();
          Delivery::Sent
        }
        Err(mpsc::TrySendError::Disconnected(_)) => Delivery::Closed,
      },
    ));

    Ok(InFront {
      watching: crate::watch::Watches::default(),
      subscriptions,
      now: BTreeSet::new(),
      events,
    })
  }

  pub(super) fn listen(&mut self, page: Option<&Page>) -> Result<(), Never> {
    self.now.retain(|group| {
      page
        .and_then(|current| current.listens.get(group))
        .map_or_else(
          || {
            let Ok(()) = self.subscriptions.unsubscribe(group);

            false
          },
          |_| true,
        )
    });

    for group in page.into_iter().flat_map(|current| current.listens.keys()) {
      let new_group = (!self.now.contains(group)).then_some(group);

      match new_group {
        Some(add) => {
          let Ok(()) = self.subscriptions.subscribe(add);
          let _ = self.now.insert(add.clone());
        }
        None => {}
      }
    }

    Ok(())
  }

  pub(super) fn observe(&mut self, page: Option<&Page>, stale: &mut Stale) -> Result<(), Never> {
    let Ok(()) = self.listen(page);
    let Ok(changed) = self.changed(page);

    match changed {
      Worth::Querying => {
        match page.and_then(|shown| shown.subscription_refresh.as_ref()) {
          Some(refresh) => refresh(),
          None => {}
        }

        *stale = Stale::Yes;
      }
      Worth::Ignoring => {}
    }

    Ok(())
  }

  pub(super) fn changed(&self, page: Option<&Page>) -> Result<Worth, Never> {
    let Ok(batch) = index(FRONT_EVENTS);
    let mut count = 0u16;
    let mut changed = Worth::Ignoring;

    for event in self.events.try_iter().take(batch) {
      count = count.within_limits_add(1);
      let Ok(wanted) = Self::changed_for_try_iter(page, &event);

      match wanted {
        Worth::Querying => changed = Worth::Querying,
        Worth::Ignoring => {}
      }
    }

    Ok(match (count, self.now.is_empty(), page) {
      (FRONT_EVENTS, false, Some(shown)) => {
        let Ok(()) = shown.subscription_gap();
        Worth::Querying
      }
      _ => changed,
    })
  }

  fn changed_for_try_iter(page: Option<&Page>, event: &Received) -> Result<Worth, Never> {
    match page {
      Some(current) => worth(event, current),
      None => Ok(Worth::Ignoring),
    }
  }
}

pub(super) fn worth(event: &Received, page: &Page) -> Result<Worth, Never> {
  match event {
    Received::Connected => worth_for_connected(page),
    Received::Event(change) => match page.listens.get(&change.event_group) {
      Some(interest) => interest(&change.text),
      None => Ok(Worth::Ignoring),
    },
  }
}

fn worth_for_connected(page: &Page) -> Result<Worth, Never> {
  let Ok(()) = page.subscription_gap();
  Ok(match page.listens.is_empty().then_some(Worth::Ignoring) {
    Some(ignoring) => ignoring,
    None => Worth::Querying,
  })
}

pub(super) struct Reading {
  pub(super) arrived: mpsc::Receiver<crate::page::LoadedRows>,
}

#[derive(Default)]
pub(super) struct RowReader {
  worker: Option<console_operating_system_workers::LatestValue<RowRead>>,
}

struct RowRead {
  rows: crate::page::Rows,
  send: mpsc::SyncSender<crate::page::LoadedRows>,
}

impl RowReader {
  pub(super) fn read(&mut self, page: &Page) -> Result<Reading, Never> {
    let (send, arrived) = mpsc::sync_channel(1);
    let request = RowRead {
      rows: page.rows.clone(),
      send,
    };

    match self.submit(request) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-panel: could not submit row read: {fault}");
        let Ok(()) = crate::frames::tell(crate::frames::Notice::Card);
      }
    }

    Ok(Reading { arrived })
  }

  fn submit(&mut self, request: RowRead) -> std::io::Result<()> {
    use console_operating_system_workers::{LatestValue, WorkerStopped};

    let worker = match &mut self.worker {
      Some(worker) => worker,
      empty @ None => {
        let started = crate::background_work::PROCESS_JOBS.run(LatestValue::start(
          String::from("panel row reader"),
          RowRead::fetch,
        ))?;

        empty.insert(started)
      }
    };

    match worker.submit(request) {
      Ok(()) => Ok(()),
      Err(WorkerStopped) => {
        self.worker = None;
        Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
      }
    }
  }
}

impl Drop for RowReader {
  fn drop(&mut self) {
    match self.worker.as_mut() {
      Some(worker) => {
        let Ok(()) = worker.clear_pending();
      }
      None => {}
    }
  }
}

impl RowRead {
  fn fetch(self) -> Result<(), Never> {
    let Self { rows, send } = self;
    let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rows.fetch()));

    match loaded {
      Ok(Ok(loaded_2)) => match send.send(loaded_2) {
        Ok(()) => {}
        Err(_panel_closed_or_changed_page) => return Ok(()),
      },
      Err(panic) => {
        let fault = console_program_lifetime::Defect::Panic(panic);
        console_core_logging::error!("console-panel: row reader {fault}");
      }
    }

    drop(send);

    crate::frames::tell(crate::frames::Notice::Card)
  }
}

pub(super) fn meanwhile(page: Option<&Page>) -> Result<Vec<Row>, Never> {
  Ok(match page.and_then(|page_2| page_2.meanwhile.clone()) {
    Some(at_once) => at_once(),
    None => Vec::new(),
  })
}
