//! A browser scan is an effect, with one in flight for the window at a time.

use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use std::cmp::Ordering;
use std::io;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Instant;

use console_concurrency::HostWorkers;
use console_core_computer_concepts::Equality;
use console_core_parallel_execution::{Worker, Workers};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_panel_user_interface::activity::{BrowserHistory, Coverage, Refresh, Scope};

use super::{Bounds, History, read};
use crate::{Paths, xdg};

const INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
enum State {
  Idle,
  Running(Bounds),
  Current { bounds: Bounds, at: Instant },
}

enum Request {
  Poll {
    bounds: Bounds,
    at: Instant,
  },
  Progress {
    requested: Bounds,
    current: Bounds,
    history: History,
  },
  Finished {
    requested: Bounds,
    current: Bounds,
    at: Instant,
    history: History,
  },
}

enum Effect {
  Scan(Bounds),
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
  fn scan(bounds: Bounds) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Running(bounds),
      effect: Some(Effect::Scan(bounds)),
    })
  }
}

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
      state: State::Idle,
      effect: None,
    })
  }

  fn handle(state: State, request: Request) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(match (state, request) {
      (State::Running(_), Request::Poll { .. }) => SingleTransition {
        state,
        effect: None,
      },
      (
        State::Current { bounds, at },
        Request::Poll {
          bounds: desired,
          at: now,
        },
      ) => {
        let age = now.time_since_or_zero(at);

        match (Equality::from(bounds == desired), age.cmp(&INTERVAL)) {
          (Equality::Equal, Ordering::Less) => SingleTransition {
            state,
            effect: None,
          },
          (Equality::Unequal, _) | (_, Ordering::Equal | Ordering::Greater) => {
            return Self::scan(desired);
          }
        }
      }
      (State::Idle, Request::Poll { bounds, .. }) => return Self::scan(bounds),
      (
        State::Running(bounds),
        Request::Progress {
          requested,
          current,
          history,
        },
      ) => SingleTransition {
        state,
        effect: ((&bounds, &requested) == (&requested, &current))
          .then_some(Effect::Present(history)),
      },
      (
        State::Running(bounds),
        Request::Finished {
          requested,
          current,
          at,
          history,
        },
      ) => match (
        Equality::from(bounds == requested),
        Equality::from(current == requested),
      ) {
        (Equality::Equal, Equality::Equal) => SingleTransition {
          state: State::Current { bounds, at },
          effect: Some(Effect::Present(history)),
        },
        (Equality::Equal, Equality::Unequal) => SingleTransition {
          state: State::Idle,
          effect: None,
        },
        (Equality::Unequal, _) => SingleTransition {
          state,
          effect: None,
        },
      },
      (
        State::Idle | State::Current { .. },
        Request::Finished { .. } | Request::Progress { .. },
      ) => SingleTransition {
        state,
        effect: None,
      },
    })
  }
}

struct Pending {
  bounds: Bounds,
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
  fn start(home: &Path, config: &Path, bounds: Bounds) -> io::Result<Self> {
    let browser_home = home.to_path_buf();
    let browser_config = config.to_path_buf();
    let (send, reply) = mpsc::sync_channel(1);
    let progress = Arc::new(Mutex::new(None));
    let latest = Arc::clone(&progress);
    let worker = HostWorkers::default().start(String::from("habits-browser-history"), move || {
      let Ok(history) = read(&browser_home, &browser_config, bounds, |update| {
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
      bounds,
      worker,
      reply,
      progress,
    })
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
        let Ok(update) = pending.progress();
        let requested = pending.bounds;
        self.pending = Some(pending);

        return match update {
          Some(history) => self.update_pending(requested, bounds, history),
          None => Ok(Refresh::Unchanged),
        };
      }
    };

    let requested = pending.bounds;
    let Ok(()) = pending.join();

    self.finish(requested, bounds, at, history)
  }

  fn update_pending(
    &mut self,
    requested: Bounds,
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
    requested: Bounds,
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
    assert!(matches!(started.effect, Some(Effect::Scan(bounds)) if bounds == first));
    let Ok(pending) = Schedule::handle(started.state, Request::Poll { bounds: second, at });
    assert!(pending.effect.is_none());
    let Ok(stale) = Schedule::handle(
      pending.state,
      Request::Finished {
        requested: first,
        current: second,
        at,
        history: History::NoProfiles,
      },
    );
    assert!(stale.effect.is_none());
    let Ok(retry) = Schedule::handle(stale.state, Request::Poll { bounds: second, at });
    assert!(matches!(retry.effect, Some(Effect::Scan(bounds)) if bounds == second));
    let Ok(finished) = Schedule::handle(
      retry.state,
      Request::Finished {
        requested: second,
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
