//! A browser scan is an effect, with one in flight for the window at a time.

use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use console_waiting::clock::Instant;
use std::cmp::Ordering;
use std::io;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, TryLockError};

use console_concurrency::HostWorkers;
use console_core_computer_concepts::Equality;
use console_core_parallel_execution::{Worker, Workers};
use console_core_state_machine::identity::{Generation, Tagged};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_panel_user_interface::activity::{BrowserHistory, Coverage, Refresh, Scope};

use super::{Bounds, History, read};
use crate::{Paths, xdg};

const INTERVAL: Duration = Duration::from_secs(30);

type Scan = Tagged<Generation, Bounds>;

#[derive(Clone, Copy)]
enum State {
  Idle(Generation),
  Running(Scan),
  Current { scan: Scan, at: Instant },
}

enum Request {
  Poll {
    bounds: Bounds,
    at: Instant,
  },
  Progress {
    requested: Scan,
    current: Bounds,
    history: History,
  },
  Finished {
    requested: Scan,
    current: Bounds,
    at: Instant,
    history: History,
  },
}

enum Effect {
  Scan(Scan),
  Present(History),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Scan(_) => &[Service::FileSystem, Service::Process, Service::Compute],
      Self::Present(_) => &[Service::Display],
    })
  }
}

struct Schedule;

impl Schedule {
  fn scan(
    previous: Generation,
    bounds: Bounds,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    let next = match previous.0.checked_add(1) {
      Some(next) => next,
      None => {
        return Ok(SingleTransition {
          state: State::Idle(previous),
          effect: None,
        });
      }
    };
    let scan = Tagged {
      id: Generation(next),
      value: bounds,
    };

    Ok(SingleTransition {
      state: State::Running(scan),
      effect: Some(Effect::Scan(scan)),
    })
  }

  fn poll(
    state: State,
    desired: Bounds,
    now: Instant,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    match state {
      State::Idle(last) => return Self::scan(last, desired),
      State::Running(_) => {}
      State::Current { scan, at } => {
        let age = now.time_since_or_zero(at);

        match (Equality::from(scan.value == desired), age.cmp(&INTERVAL)) {
          (Equality::Equal, Ordering::Less) => {}
          (Equality::Unequal, _) | (_, Ordering::Equal | Ordering::Greater) => {
            return Self::scan(scan.id, desired);
          }
        }
      }
    }

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn finished(
    scan: Scan,
    requested: Scan,
    current: Bounds,
    at: Instant,
    history: History,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(
      match (
        Equality::from(scan == requested),
        Equality::from(current == requested.value),
      ) {
        (Equality::Equal, Equality::Equal) => SingleTransition {
          state: State::Current { scan, at },
          effect: Some(Effect::Present(history)),
        },
        (Equality::Equal, Equality::Unequal) => SingleTransition {
          state: State::Idle(scan.id),
          effect: None,
        },
        (Equality::Unequal, _) => SingleTransition {
          state: State::Running(scan),
          effect: None,
        },
      },
    )
  }
}

#[doc = "Owner = Habits history reader"]
#[doc = "Lifetime = 1 history panel session"]
#[doc = "Cost = 1 scan in flight at a time"]
#[doc = "Failure = A mismatched reporting range cannot replace the requested view."]
#[doc = "Recovery = A poll can restart scanning after a range change or expiry."]
#[doc = "Late events = Progress and completion must match the active scan generation and displayed bounds."]
#[doc = "Authorize Initialize by history reader -> none"]
#[doc = "Authorize Poll by history clock -> Scan"]
#[doc = "Authorize Progress by history worker -> Present"]
#[doc = "Authorize Finished by history worker -> Present"]
impl SingleEffectMachine for Schedule {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Idle(Generation(0)),
      effect: None,
    })
  }

  fn handle(state: State, request: Request) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(match (state, request) {
      (_, Request::Poll { bounds, at }) => return Self::poll(state, bounds, at),
      (
        State::Running(scan),
        Request::Progress {
          requested,
          current,
          history,
        },
      ) => SingleTransition {
        state,
        effect: ((scan, requested.value) == (requested, current))
          .then_some(Effect::Present(history)),
      },
      (
        State::Running(scan),
        Request::Finished {
          requested,
          current,
          at,
          history,
        },
      ) => return Self::finished(scan, requested, current, at, history),
      (
        State::Idle(_) | State::Current { .. },
        Request::Finished { .. } | Request::Progress { .. },
      ) => SingleTransition {
        state,
        effect: None,
      },
    })
  }
}

struct Pending {
  scan: Scan,
  worker: Worker,
  reply: Receiver<History>,
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the worker publishes its latest snapshot and the window polls the slot without waiting"
    )
  )]
  progress: Arc<Mutex<Option<History>>>,
}

impl Pending {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the scan and its window share one latest snapshot, which the window can take without blocking"
    )
  )]
  fn start(home: &Path, config: &Path, scan: Scan) -> io::Result<Self> {
    let browser_home = home.to_path_buf();
    let browser_config = config.to_path_buf();
    let (send, reply) = mpsc::sync_channel(1);
    let progress = Arc::new(Mutex::new(None));
    let latest = Arc::clone(&progress);
    let worker =
      HostWorkers::default().start(String::from("habits-browser-history"), move || {
        let Ok(history) = read(&browser_home, &browser_config, scan.value, |update| {
          Self::publish(&latest, update)
        });

        match send.try_send(history) {
          Ok(()) => {}
          Err(mpsc::TrySendError::Disconnected(_)) => {
            console_core_logging::debug!("Habits closed before the browser scan finished")
          }
          Err(mpsc::TrySendError::Full(_)) => {
            console_core_logging::warn!("Habits history result slot was already occupied")
          }
        }
      })?;

    Ok(Self {
      scan,
      worker,
      reply,
      progress,
    })
  }

  fn publish(latest: &Mutex<Option<History>>, update: History) -> Result<(), Never> {
    #[cfg_attr(
      dylint_lib = "explicit057_no_unbounded_wait",
      expect(
        explicit057_no_unbounded_wait,
        reason = "the window acquires this mutex only to take an owned snapshot before releasing it"
      )
    )]
    match latest.lock() {
      Ok(mut slot) => *slot = Some(update),
      Err(_interrupted) => {
        console_core_logging::warn!("Habits browser history progress was interrupted")
      }
    }

    Ok(())
  }

  fn progress(&self) -> Result<Option<History>, Never> {
    Ok(match self.progress.try_lock() {
      Ok(mut latest) => latest.take(),
      Err(TryLockError::WouldBlock) => None,
      Err(TryLockError::Poisoned(_interrupted)) => {
        console_core_logging::warn!("Habits browser history progress was interrupted");
        None
      }
    })
  }

  fn join(self) -> Result<(), Never> {
    match self.worker.join() {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("Habits browser history worker: {fault:?}"),
    }

    Ok(())
  }
}

pub struct RefreshHistory {
  state: State,
  pending: Option<Pending>,
  shown: Option<(Bounds, History)>,
}

impl RefreshHistory {
  pub fn new() -> Result<Self, Never> {
    let Ok(initial) = Schedule::initialize(&(), None);

    Ok(Self {
      state: initial.state,
      pending: None,
      shown: None,
    })
  }

  pub fn view(&self, scope: Scope, current: Option<Bounds>) -> Result<BrowserHistory<'_>, Never> {
    match self
      .shown
      .as_ref()
      .reject(|(bounds, _)| Some(*bounds) != current)
    {
      Some((_, history)) => history.view(scope),
      None => Ok(BrowserHistory::Loading),
    }
  }

  pub fn receive(&mut self, bounds: Bounds, at: Instant) -> Result<Refresh, Never> {
    let pending = match self.pending.take() {
      Some(pending) => pending,
      None => return Ok(Refresh::Unchanged),
    };
    let history = match pending.reply.try_recv() {
      Ok(history) => history,
      Err(TryRecvError::Disconnected) => History::Invalid,
      Err(TryRecvError::Empty) => {
        return self.receive_progress(pending, bounds);
      }
    };

    let requested = pending.scan;
    let Ok(()) = pending.join();

    self.finish(requested, bounds, at, history)
  }

  fn receive_progress(&mut self, pending: Pending, bounds: Bounds) -> Result<Refresh, Never> {
    let Ok(update) = pending.progress();
    let requested = pending.scan;
    self.pending = Some(pending);

    match update {
      Some(history) => self.update_pending(requested, bounds, history),
      None => Ok(Refresh::Unchanged),
    }
  }

  fn update_pending(
    &mut self,
    requested: Scan,
    current: Bounds,
    history: History,
  ) -> Result<Refresh, Never> {
    let shown = self.shown.as_ref().reject(|(bounds, _)| *bounds != current);

    match shown {
      Some((
        _,
        History::Read {
          coverage: Coverage::Complete | Coverage::Incomplete,
          ..
        },
      )) => {
        return Ok(Refresh::Unchanged);
      }
      Some((
        _,
        History::Read {
          coverage: Coverage::Loading,
          ..
        }
        | History::Invalid
        | History::NoReader
        | History::NoProfiles,
      ))
      | None => {}
    }

    let Ok(turn) = Schedule::handle(
      self.state,
      Request::Progress {
        requested,
        current,
        history,
      },
    );
    self.state = turn.state;
    self.paint_report(current, turn.effect)
  }

  pub fn poll(&mut self, paths: &Paths, bounds: Bounds, at: Instant) -> Result<Refresh, Never> {
    let Ok(turn) = Schedule::handle(self.state, Request::Poll { bounds, at });
    self.state = turn.state;

    match turn.effect {
      None => Ok(Refresh::Unchanged),
      Some(Effect::Scan(requested)) => {
        let Ok(config) = xdg(console_core_places::Base::Configuration, &paths.home);

        match Pending::start(&paths.home, &config, requested) {
          Ok(pending) => {
            self.pending = Some(pending);
            Ok(Refresh::Unchanged)
          }
          Err(fault) => {
            console_core_logging::warn!("Habits could not start a browser history scan: {fault}");
            self.finish(requested, bounds, at, History::Invalid)
          }
        }
      }
      Some(Effect::Present(history)) => self.present(bounds, history),
    }
  }

  fn finish(
    &mut self,
    requested: Scan,
    current: Bounds,
    at: Instant,
    history: History,
  ) -> Result<Refresh, Never> {
    let Ok(turn) = Schedule::handle(
      self.state,
      Request::Finished {
        requested,
        current,
        at,
        history,
      },
    );
    self.state = turn.state;
    self.paint_report(current, turn.effect)
  }

  fn paint_report(&mut self, bounds: Bounds, effect: Option<Effect>) -> Result<Refresh, Never> {
    match effect {
      Some(Effect::Present(result)) => self.present(bounds, result),
      Some(Effect::Scan(_)) | None => Ok(Refresh::Unchanged),
    }
  }

  fn present(&mut self, bounds: Bounds, history: History) -> Result<Refresh, Never> {
    self.shown = Some((bounds, history));

    Ok(Refresh::Modified)
  }
}

impl Drop for RefreshHistory {
  fn drop(&mut self) {
    match self.pending.take() {
      Some(pending) => {
        let Ok(()) = pending.join();
      }
      None => {}
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_late_scan_cannot_replace_a_newer_scan_of_the_same_days() {
    let Ok(at) = console_operating_system::unix_stream::SystemMonotonicClock::run(
      console_core_time::monotonic_time(),
    );
    let current = Bounds {
      month: 1,
      week: 2,
      today: 3,
      end: 4,
    };
    let requested = Tagged {
      id: Generation(1),
      value: current,
    };
    let Ok(latest) = Schedule::scan(requested.id, current);
    let Ok(progress) = Schedule::handle(
      latest.state,
      Request::Progress {
        requested,
        current,
        history: History::NoProfiles,
      },
    );
    let Ok(stale) = Schedule::handle(
      progress.state,
      Request::Finished {
        requested,
        current,
        at,
        history: History::Invalid,
      },
    );
    assert!(progress.effect.is_none());
    assert!(stale.effect.is_none());
    assert!(matches!(
      stale.state,
      State::Running(Tagged {
        id: Generation(2),
        ..
      })
    ));
  }

  #[test]
  fn refresh_coalesces_and_discards_results_for_yesterday() {
    let Ok(at) = console_operating_system::unix_stream::SystemMonotonicClock::run(
      console_core_time::monotonic_time(),
    );
    let first = Bounds {
      month: 1,
      week: 2,
      today: 3,
      end: 4,
    };
    let second = Bounds {
      month: 2,
      week: 3,
      today: 4,
      end: 5,
    };
    let Ok(initial) = Schedule::initialize(&(), None);
    let Ok(started) = Schedule::handle(initial.state, Request::Poll { bounds: first, at });
    assert!(matches!(started.effect, Some(Effect::Scan(scan)) if scan.value == first));
    let Ok(pending) = Schedule::handle(started.state, Request::Poll { bounds: second, at });
    assert!(pending.effect.is_none());
    let Ok(stale) = Schedule::handle(
      pending.state,
      Request::Finished {
        requested: Tagged {
          id: Generation(1),
          value: first,
        },
        current: second,
        at,
        history: History::NoProfiles,
      },
    );
    assert!(stale.effect.is_none());
    let Ok(retry) = Schedule::handle(stale.state, Request::Poll { bounds: second, at });
    assert!(matches!(retry.effect, Some(Effect::Scan(scan)) if scan.value == second));
    let Ok(late) = Schedule::handle(
      retry.state,
      Request::Finished {
        requested: Tagged {
          id: Generation(1),
          value: first,
        },
        current: second,
        at,
        history: History::Invalid,
      },
    );
    assert!(matches!(late.state, State::Running(scan) if scan.value == second));
    assert!(late.effect.is_none());
    let Ok(finished) = Schedule::handle(
      late.state,
      Request::Finished {
        requested: Tagged {
          id: Generation(2),
          value: second,
        },
        current: second,
        at,
        history: History::NoProfiles,
      },
    );
    assert!(matches!(
      finished.effect,
      Some(Effect::Present(History::NoProfiles))
    ));
    let Ok(unchanged) = Schedule::handle(finished.state, Request::Poll { bounds: second, at });
    assert!(unchanged.effect.is_none());
  }
}
