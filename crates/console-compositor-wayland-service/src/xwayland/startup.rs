use super::Duration;
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::join::{self, Join};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
  Waiting(Readiness),
  Ready(u16),
  TimedOut,
  UnexpectedClient,
}

#[derive(Clone, Copy)]
pub(super) enum Request {
  Time(Duration),
  Polled(Duration),
  Number(u16),
  ManagerReady,
  Client,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  PollBoth,
  PollManager,
}

pub(super) struct Startup;

#[doc = "Each launch has its own display pipe and manager channel. Neither can"]
#[doc = "deliver a previous launch's observations to this join."]
type Readiness = Join<(), u16, ()>;
type Turn = SingleTransition<State, Work>;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display, Service::Clock, Service::Events])
  }
}

#[doc = "Owner = Xwayland startup driver"]
#[doc = "Lifetime = 3 seconds for both readiness signals"]
#[doc = "Cost = 1 descriptor poll per time observation"]
#[doc = "Failure = Timeout or reject an unexpected client"]
#[doc = "Recovery = Create a fresh readiness join on restart"]
#[doc = "Late events = Terminal failures ignore further signals"]
#[doc = "Authorize Initialize by display owner -> none"]
#[doc = "Authorize Client by startup driver -> none"]
#[doc = "Authorize ManagerReady by startup driver -> none"]
#[doc = "Authorize Number by startup driver -> none"]
#[doc = "Authorize Polled by startup driver -> none"]
#[doc = "Authorize Time by startup clock -> PollBoth, PollManager"]
impl SingleEffectMachine for Startup {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    _: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: State::Waiting(Join::Waiting(())),
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let next = match (state, request) {
      (State::TimedOut | State::UnexpectedClient, _) => state,
      (State::Ready(_), Request::Client) => State::UnexpectedClient,
      (State::Ready(_), _) => state,
      (State::Waiting(pending), event) => return waiting(pending, event),
    };

    Ok(Turn {
      state: next,
      effect: None,
    })
  }
}

fn waiting(mut pending: Readiness, event: Request) -> Result<Turn, Never> {
  let branch = match event {
    Request::Time(elapsed) => {
      let Ok(work) = waiting_for_time(pending);
      return poll(pending, elapsed, work);
    }
    Request::Polled(elapsed) => return poll(pending, elapsed, None),
    Request::Number(number) => join::Request::Left(number),
    Request::ManagerReady => join::Request::Right(()),
    Request::Client => {
      return Ok(Turn {
        state: State::UnexpectedClient,
        effect: None,
      });
    }
  };
  let Ok(joined) = pending.observe(Tagged {
    id: (),
    value: branch,
  });
  let Ok(state) = waiting_joined(pending, joined);

  Ok(Turn {
    state,
    effect: None,
  })
}

fn waiting_for_time(pending: Readiness) -> Result<Option<Work>, Never> {
  Ok(match pending {
    Join::Waiting(()) | Join::HaveRight(_) => Some(Work::PollBoth),
    Join::HaveLeft(_) => Some(Work::PollManager),
    Join::Closed => None,
  })
}

fn waiting_joined(
  pending: Readiness,
  joined: Option<Tagged<(), console_core_state_machine::join::Joined<u16, ()>>>,
) -> Result<State, Never> {
  Ok(match joined {
    Some(pair) => State::Ready(pair.value.left),
    None => State::Waiting(pending),
  })
}

fn poll(pending: Readiness, elapsed: Duration, effect: Option<Work>) -> Result<Turn, Never> {
  Ok(match elapsed.cmp(&Duration::from_secs(3)) {
    std::cmp::Ordering::Less => Turn {
      state: State::Waiting(pending),
      effect,
    },
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Turn {
      state: State::TimedOut,
      effect: None,
    },
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn readiness_requires_both_replies_before_timeout() {
    for sequence in [
      [Request::ManagerReady, Request::Number(7)],
      [Request::Number(7), Request::ManagerReady],
    ] {
      let Ok(start) = Startup::initialize(&(), None);
      let mut state = start.state;

      for reply in sequence {
        let Ok(turn) = Startup::handle(state, reply);
        state = turn.state;
      }

      assert_eq!(state, State::Ready(7));
    }

    let Ok(start) = Startup::initialize(&(), None);
    let Ok(number) = Startup::handle(start.state, Request::Number(7));
    let Ok(expired) = Startup::handle(number.state, Request::Polled(Duration::from_secs(3)));
    let Ok(late) = Startup::handle(expired.state, Request::ManagerReady);
    assert_eq!(late.state, State::TimedOut);
  }

  #[test]
  fn a_duplicate_number_cannot_replace_the_first_or_hide_a_client() {
    let Ok(start) = Startup::initialize(&(), None);
    let Ok(both) = Startup::handle(start.state, Request::Time(Duration::ZERO));
    assert_eq!(both.effect, Some(Work::PollBoth));
    let Ok(number) = Startup::handle(both.state, Request::Number(7));
    let Ok(duplicate) = Startup::handle(number.state, Request::Number(9));
    let Ok(manager) = Startup::handle(duplicate.state, Request::Time(Duration::ZERO));
    assert_eq!(manager.effect, Some(Work::PollManager));
    let Ok(ready) = Startup::handle(manager.state, Request::ManagerReady);
    assert_eq!(ready.state, State::Ready(7));
    let Ok(client) = Startup::handle(ready.state, Request::Client);
    assert_eq!(client.state, State::UnexpectedClient);
  }
}
