//! A temporary keyboard selection for a layer that normally declines focus.

use console_core_time::ElapsedTime;
use console_core_time::{Duration, DurationArithmetic};
use console_operating_system_waiting::clock::Instant;
use std::marker::PhantomData;
use std::ops::ControlFlow;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use super::KeyboardFocus;

const ACQUIRE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection<A> {
  Idle,
  Requested { target: A, started: Instant },
  Selected(A),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
  Previous,
  Next,
  Activate,
  Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
  Release,
  Keep,
}

enum Request<'a, A> {
  Enter(&'a [A], Instant),
  Keep(&'a [A]),
  Focus(KeyboardFocus, Instant),
  Press(Command, &'a [A]),
  Release,
}

#[derive(Debug, PartialEq, Eq)]
enum Work<A> {
  ReleasePeer,
  Activate(A),
}

impl<A> EffectDependencies for Work<A> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::ReleasePeer => &[Service::Channels],
      Self::Activate(_) => &[],
    })
  }
}

type Turn<A> = SingleTransition<Selection<A>, Work<A>>;

struct Focus<'a, A>(PhantomData<&'a A>);

#[doc = "Authorize Initialize by the layer owner -> none"]
#[doc = "Authorize Enter by the layer owner with available actions -> ReleasePeer"]
#[doc = "Authorize Keep by the layer owner after a content change -> none"]
#[doc = "Authorize Focus by the compositor keyboard seat -> none"]
#[doc = "Authorize Press by the focused seat -> Activate"]
#[doc = "Authorize Release by the layer owner -> none"]
#[doc = "Owner = The layer holds a selection drawn from its current action list."]
#[doc = "Lifetime = 2 seconds to acquire focus, then until blur or release."]
#[doc = "Cost = 1 selection and at most one peer release or activation per input."]
#[doc = "Failure = An empty list or expired acquisition clears the pending selection."]
#[doc = "Recovery = Enter can request focus again using current actions."]
#[doc = "Late events = A grant after release cannot activate a target."]
impl<'a, A: Copy + Eq> SingleEffectMachine for Focus<'a, A> {
  type State = Selection<A>;
  type Input = ();
  type Request = Request<'a, A>;
  type Effect = Work<A>;

  fn initialize(_: &(), _: Option<Self::State>) -> Result<Turn<A>, Never> {
    Selection::Idle.silent()
  }

  fn handle(state: Self::State, request: Self::Request) -> Result<Turn<A>, Never> {
    match request {
      Request::Enter(actions, now) => state.acquire(actions, now),
      Request::Keep(actions) => state.retain(actions),
      Request::Focus(focus, now) => state.focused(focus, now),
      Request::Press(key, actions) => state.key(key, actions),
      Request::Release => Selection::Idle.silent(),
    }
  }
}

impl<A> Default for Selection<A> {
  fn default() -> Self {
    Self::Idle
  }
}

impl<A: Copy + Eq> Selection<A> {
  fn silent(self) -> Result<Turn<A>, Never> {
    Ok(Turn {
      state: self,
      effect: None,
    })
  }

  pub fn target(self) -> Result<Option<A>, Never> {
    Ok(match self {
      Self::Idle => None,
      Self::Requested { target, .. } | Self::Selected(target) => Some(target),
    })
  }

  pub fn enter(&mut self, actions: &[A], now: Instant) -> Result<(), Never> {
    let Ok(_) = self.request(actions, now);
    Ok(())
  }

  pub fn request(&mut self, actions: &[A], now: Instant) -> Result<Peer, Never> {
    let Ok(work) = Focus::apply_to(self, Request::Enter(actions, now));
    Ok(match work {
      Some(Work::ReleasePeer) => Peer::Release,
      Some(Work::Activate(_)) | None => Peer::Keep,
    })
  }

  pub fn release(&mut self) -> Result<(), Never> {
    let Ok(_) = Focus::apply_to(self, Request::Release);
    Ok(())
  }

  pub fn keep(&mut self, actions: &[A]) -> Result<(), Never> {
    let Ok(_) = Focus::apply_to(self, Request::Keep(actions));
    Ok(())
  }

  pub fn observe(&mut self, focus: KeyboardFocus, now: Instant) -> Result<(), Never> {
    let Ok(_) = Focus::apply_to(self, Request::Focus(focus, now));
    Ok(())
  }

  pub fn timeout(self, now: Instant) -> Result<Option<Duration>, Never> {
    match self {
      Self::Requested { started, .. } => acquisition_timeout(started, now).map(Some),
      Self::Idle | Self::Selected(_) => Ok(None),
    }
  }

  pub fn pressed(&mut self, key: Command, actions: &[A]) -> Result<Option<A>, Never> {
    let Ok(work) = Focus::apply_to(self, Request::Press(key, actions));
    Ok(match work {
      Some(Work::Activate(target)) => Some(target),
      Some(Work::ReleasePeer) | None => None,
    })
  }

  fn acquire(self, actions: &[A], now: Instant) -> Result<Turn<A>, Never> {
    let state = match (self, actions.first()) {
      (Self::Idle, Some(&target)) => Self::Requested {
        target,
        started: now,
      },
      (Self::Idle, None) => return self.silent(),
      (Self::Requested { .. } | Self::Selected(_), _) => self,
    };
    Ok(Turn {
      state,
      effect: Some(Work::ReleasePeer),
    })
  }

  fn retain(self, actions: &[A]) -> Result<Turn<A>, Never> {
    let Ok(target) = self.target();
    let wanted = match target {
      Some(wanted) => wanted,
      None => return self.silent(),
    };

    match (actions.contains(&wanted), actions.first()) {
      (true, _) => self.silent(),
      (false, Some(&first)) => self.move_to(first),
      (false, None) => Self::Idle.silent(),
    }
  }

  fn focused(self, focus: KeyboardFocus, now: Instant) -> Result<Turn<A>, Never> {
    match (self, focus) {
      (Self::Requested { target, .. }, KeyboardFocus::Here) => Self::Selected(target).silent(),
      (Self::Requested { started, .. }, KeyboardFocus::Elsewhere) => self.expire(started, now),
      (Self::Selected(_), KeyboardFocus::Elsewhere) => Self::Idle.silent(),
      (Self::Idle, _) | (Self::Selected(_), KeyboardFocus::Here) => self.silent(),
    }
  }

  fn expire(self, started: Instant, now: Instant) -> Result<Turn<A>, Never> {
    let Ok(left) = acquisition_timeout(started, now);

    match left {
      Duration::ZERO => Self::Idle.silent(),
      _remaining => self.silent(),
    }
  }

  fn key(self, key: Command, actions: &[A]) -> Result<Turn<A>, Never> {
    let target = match self {
      Self::Selected(target) => target,
      Self::Idle | Self::Requested { .. } => return self.silent(),
    };
    let Ok(neighbors) = neighbors(actions, target);

    match neighbors {
      Some(nearby) => self.navigate(key, target, nearby),
      None => self.silent(),
    }
  }

  fn navigate(self, key: Command, target: A, nearby: Neighbors<A>) -> Result<Turn<A>, Never> {
    match key {
      Command::Previous => self.move_to(nearby.previous),
      Command::Next => self.move_to(nearby.next),
      Command::Activate => Ok(Turn {
        state: self,
        effect: Some(Work::Activate(target)),
      }),
      Command::Cancel => Self::Idle.silent(),
    }
  }

  fn move_to(self, target: A) -> Result<Turn<A>, Never> {
    match self {
      Self::Idle => self.silent(),
      Self::Requested { started, .. } => Self::Requested { target, started }.silent(),
      Self::Selected(_) => Self::Selected(target).silent(),
    }
  }
}

struct Neighbors<A> {
  previous: A,
  next: A,
}

fn neighbors<A: Copy + Eq>(actions: &[A], target: A) -> Result<Option<Neighbors<A>>, Never> {
  let (first, last) = match (actions.first(), actions.last()) {
    (Some(&first), Some(&last)) => (first, last),
    _empty => return Ok(None),
  };
  let mut remaining = actions.iter().copied();
  let before = remaining.try_fold(last, |previous, action| {
    (action == target)
      .then_some(previous)
      .map_or(ControlFlow::Continue(action), ControlFlow::Break)
  });
  let next = match remaining.next() {
    Some(following) => following,
    None => first,
  };
  Ok(
    before
      .break_value()
      .map(|previous| Neighbors { previous, next }),
  )
}

fn acquisition_timeout(started: Instant, now: Instant) -> Result<Duration, Never> {
  Ok(match now.checked_duration_since(started) {
    Some(elapsed) => ACQUIRE.within_limits_subtract(elapsed),
    None => ACQUIRE.within_limits_add(started.time_since_or_zero(now)),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_waiting::clock::SystemMonotonicClock;

  #[test]
  fn retargeting_does_not_restart_the_wait_and_a_late_focus_grant_is_silent()
  -> Result<(), std::io::ErrorKind> {
    let Ok(now) = SystemMonotonicClock::observe();
    let expiry = now
      .checked_add(ACQUIRE)
      .ok_or(std::io::ErrorKind::Unsupported)?;
    let mut selection = Selection::Idle;
    assert_eq!(selection.request(&[], now), Ok(Peer::Keep));
    assert_eq!(selection.request(&[1], now), Ok(Peer::Release));
    let Ok(()) = selection.keep(&[2]);
    assert_eq!(selection.request(&[3], expiry), Ok(Peer::Release));
    assert_eq!(selection.target(), Ok(Some(2)));
    assert_eq!(selection.timeout(expiry), Ok(Some(Duration::ZERO)));
    let Ok(()) = selection.observe(KeyboardFocus::Elsewhere, expiry);
    let Ok(()) = selection.observe(KeyboardFocus::Here, expiry);
    assert_eq!(selection.pressed(Command::Activate, &[2]), Ok(None));
    assert_eq!(selection, Selection::Idle);
    Ok(())
  }

  #[test]
  fn release_revokes_activation_even_when_the_compositor_still_reports_focus() {
    let Ok(now) = SystemMonotonicClock::observe();
    let mut selection = Selection::Selected(5);
    assert_eq!(selection.pressed(Command::Activate, &[6]), Ok(None));
    assert_eq!(selection.pressed(Command::Activate, &[5]), Ok(Some(5)));
    let Ok(()) = selection.release();
    let Ok(()) = selection.observe(KeyboardFocus::Here, now);
    assert_eq!(selection.pressed(Command::Activate, &[5]), Ok(None));
    assert_eq!(selection.timeout(now), Ok(None));
  }

  #[test]
  fn selection_requires_compositor_focus_and_leaves_on_escape_or_blur()
  -> Result<(), std::io::ErrorKind> {
    let Ok(now) = SystemMonotonicClock::observe();
    let mut selection = Selection::Idle;
    let actions = [10, 20, 30];
    let Ok(()) = selection.enter(&actions, now);
    assert_eq!(selection.timeout(now), Ok(Some(ACQUIRE)));
    assert_eq!(selection.pressed(Command::Activate, &actions), Ok(None));
    let Ok(()) = selection.observe(KeyboardFocus::Here, now);
    assert_eq!(selection.pressed(Command::Previous, &actions), Ok(None));
    assert_eq!(selection.pressed(Command::Activate, &actions), Ok(Some(30)));
    assert_eq!(selection.pressed(Command::Next, &actions), Ok(None));
    assert_eq!(selection.target(), Ok(Some(10)));
    assert_eq!(selection.pressed(Command::Previous, &actions), Ok(None));
    let Ok(()) = selection.keep(&[40, 30, 20]);
    assert_eq!(selection.target(), Ok(Some(30)));
    let Ok(()) = selection.keep(&[40, 10]);
    assert_eq!(selection.target(), Ok(Some(40)));
    assert_eq!(selection.pressed(Command::Cancel, &[40, 10]), Ok(None));
    assert_eq!(selection, Selection::Idle);

    let Ok(()) = selection.enter(&actions, now);
    let Ok(()) = selection.observe(KeyboardFocus::Here, now);
    let Ok(()) = selection.observe(KeyboardFocus::Elsewhere, now);
    assert_eq!(selection, Selection::Idle);

    let Ok(()) = selection.enter(&actions, now);
    let expiry = now
      .checked_add(ACQUIRE)
      .ok_or(std::io::ErrorKind::Unsupported)?;
    assert_eq!(selection.timeout(expiry), Ok(Some(Duration::ZERO)));
    let Ok(()) = selection.observe(KeyboardFocus::Elsewhere, expiry);
    assert_eq!(selection, Selection::Idle);

    Ok(())
  }

  #[test]
  fn an_empty_layer_does_not_take_or_hold_focus() {
    let Ok(now) = SystemMonotonicClock::observe();
    let mut selection: Selection<u32> = Selection::Idle;
    let Ok(()) = selection.enter(&[], now);
    assert_eq!(selection, Selection::Idle);
    let Ok(()) = selection.enter(&[1], now);
    let Ok(()) = selection.observe(KeyboardFocus::Here, now);
    let Ok(()) = selection.keep(&[]);
    assert_eq!(selection, Selection::Idle);
  }
}
