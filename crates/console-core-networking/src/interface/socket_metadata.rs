use console_core_effect::portable::Effect;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use core::cmp::Ordering;

use super::SocketHandle;
use crate::explicit_answers::{Egress, Presence};
use crate::socket::PollAt;
use crate::time::{Duration, Instant};
use crate::wire::InternetAddress;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum NeighborState {
  #[default]
  Active,
  Waiting {
    neighbor: InternetAddress,
    silent_until: Instant,
  },
}

struct Discovery;

struct Lookup(InternetAddress);

enum Request {
  Absent {
    neighbor: InternetAddress,
    now: Instant,
  },
  Observed {
    neighbor: InternetAddress,
    presence: Presence,
  },
}

impl EffectDependencies for Lookup {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Network])
  }
}

impl Lookup {
  #[must_use = "this effect does nothing until it is run"]
  fn query<F: Fn(InternetAddress) -> Presence>(self) -> impl Effect<Request, Never, F> {
    move |cache: &mut F| {
      Ok(Request::Observed {
        neighbor: self.0,
        presence: cache(self.0),
      })
    }
  }
}

#[doc = "Owner = The socket owns one neighbor discovery wait."]
#[doc = "Lifetime = 1 second of silence after a missing neighbor"]
#[doc = "Cost = 1 cache lookup at most when resuming the wait"]
#[doc = "Failure = An absent entry keeps the socket waiting until expiry."]
#[doc = "Recovery = Resume by checking the live cache or return to active after expiry."]
#[doc = "Late events = Only a present observation for the waiting address can resume early."]
#[doc = "Authorize Initialize by socket poller -> Lookup"]
#[doc = "Authorize Absent by neighbor resolver -> none"]
#[doc = "Authorize Observed by neighbor cache -> none"]
impl SingleEffectMachine for Discovery {
  type Input = Instant;
  type State = NeighborState;
  type Request = Request;
  type Effect = Lookup;

  fn initialize(
    now: &Instant,
    previous: Option<NeighborState>,
  ) -> Result<SingleTransition<NeighborState, Lookup>, Never> {
    let (state, effect) = match previous {
      None | Some(NeighborState::Active) => (NeighborState::Active, None),
      Some(
        waiting @ NeighborState::Waiting {
          neighbor,
          silent_until,
        },
      ) => match now.cmp(&silent_until) {
        Ordering::Less => (waiting, Some(Lookup(neighbor))),
        Ordering::Equal | Ordering::Greater => (NeighborState::Active, None),
      },
    };
    Ok(SingleTransition { state, effect })
  }

  fn handle(
    state: NeighborState,
    request: Request,
  ) -> Result<SingleTransition<NeighborState, Lookup>, Never> {
    let next = match (state, request) {
      (_, Request::Absent { neighbor, now }) => {
        let Ok(silent_until) = now.within_limits_add(Metadata::DISCOVERY_SILENT_TIME);
        NeighborState::Waiting {
          neighbor,
          silent_until,
        }
      }
      (
        NeighborState::Waiting { neighbor, .. },
        Request::Observed {
          neighbor: address,
          presence: Presence::Present,
        },
      ) => match address.cmp(&neighbor) {
        Ordering::Equal => NeighborState::Active,
        Ordering::Less | Ordering::Greater => state,
      },
      (NeighborState::Active, Request::Observed { .. })
      | (
        NeighborState::Waiting { .. },
        Request::Observed {
          presence: Presence::Absent,
          ..
        },
      ) => state,
    };
    Ok(SingleTransition {
      state: next,
      effect: None,
    })
  }
}

#[derive(Debug, Default)]
pub(crate) struct Metadata {
  pub(crate) handle: SocketHandle,
  neighbor_state: NeighborState,
}

impl Metadata {
  pub(crate) const DISCOVERY_SILENT_TIME: Duration = {
    let Ok(delay) = Duration::from_millis(1000);
    delay
  };

  fn probe<F: Fn(InternetAddress) -> Presence>(
    &self,
    timestamp: Instant,
    mut has_neighbor: F,
  ) -> Result<NeighborState, Never> {
    let lookup = Discovery::program(timestamp, Some(self.neighbor_state), 1, Lookup::query);

    match lookup.run(&mut has_neighbor) {
      Ok(state) => Ok(state),
      Err(pending) => Ok(pending.state),
    }
  }

  pub(crate) fn poll_at<F: Fn(InternetAddress) -> Presence>(
    &self,
    socket_poll_at: PollAt,
    has_neighbor: F,
    timestamp: Instant,
  ) -> Result<PollAt, Never> {
    let Ok(state) = self.probe(timestamp, has_neighbor);
    Ok(match state {
      NeighborState::Active => socket_poll_at,
      NeighborState::Waiting { silent_until, .. } => PollAt::Time(silent_until),
    })
  }

  pub(crate) fn egress_permitted<F: Fn(InternetAddress) -> Presence>(
    &mut self,
    timestamp: Instant,
    has_neighbor: F,
  ) -> Result<Egress, Never> {
    let Ok(state) = self.probe(timestamp, has_neighbor);
    self.neighbor_state = state;
    Ok(match state {
      NeighborState::Active => Egress::Permitted,
      NeighborState::Waiting { .. } => Egress::Denied,
    })
  }

  pub(crate) fn neighbor_missing(
    &mut self,
    now: Instant,
    neighbor: InternetAddress,
  ) -> Result<(), Never> {
    let Ok(turn) = Discovery::handle(self.neighbor_state, Request::Absent { neighbor, now });
    self.neighbor_state = turn.state;
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const NEIGHBOR: InternetAddress = {
    let Ok(explicit_value) = InternetAddress::v4([192, 168, 1, 1]);
    explicit_value
  };

  fn meta() -> core::result::Result<Metadata, console_core_never::Never> {
    Ok(Metadata {
      handle: SocketHandle::default(),
      neighbor_state: NeighborState::Active,
    })
  }

  #[test]
  fn poll_at_active_passes_through() {
    let Ok(m) = meta();
    let Ok(t) = Instant::from_millis(1000);

    let Ok(poll_at) = m.poll_at(
      PollAt::Ingress,
      |_| crate::explicit_answers::Presence::Absent,
      t,
    );
    assert_eq!(poll_at, PollAt::Ingress);
    let Ok(m_poll_at) = m.poll_at(
      PollAt::Now,
      |_| crate::explicit_answers::Presence::Absent,
      t,
    );
    assert_eq!(m_poll_at, PollAt::Now);
    let Ok(future) = Instant::from_millis(2000);
    assert_eq!(
      {
        let Ok(explicit_value) = m.poll_at(
          PollAt::Time(future),
          |_| crate::explicit_answers::Presence::Absent,
          t,
        );
        explicit_value
      },
      PollAt::Time(future),
    );
  }

  #[test]
  fn poll_at_waiting_neighbor_found() {
    let Ok(mut m) = meta();
    let Ok(instant) = Instant::from_millis(1000);
    let Ok(()) = m.neighbor_missing(instant, NEIGHBOR);

    let Ok(poll_at) = m.poll_at(
      PollAt::Now,
      |_| crate::explicit_answers::Presence::Present,
      {
        let Ok(explicit_value) = Instant::from_millis(1000);
        explicit_value
      },
    );
    assert_eq!(poll_at, PollAt::Now,);
    let Ok(m_poll_at) = m.poll_at(
      PollAt::Ingress,
      |_| crate::explicit_answers::Presence::Present,
      {
        let Ok(explicit_value) = Instant::from_millis(1000);
        explicit_value
      },
    );
    assert_eq!(m_poll_at, PollAt::Ingress,);
  }

  #[test]
  fn poll_at_waiting_before_silent_until() {
    let Ok(mut m) = meta();
    let Ok(t0) = Instant::from_millis(1000);
    let Ok(()) = m.neighbor_missing(t0, NEIGHBOR);
    let silent_until = {
      let Ok(deadline) = t0.within_limits_add(Metadata::DISCOVERY_SILENT_TIME);
      deadline
    };

    let Ok(t_before) = Instant::from_millis(1500);
    assert!(t_before < silent_until);

    let Ok(poll_at) = m.poll_at(
      PollAt::Ingress,
      |_| crate::explicit_answers::Presence::Absent,
      t_before,
    );
    assert_eq!(poll_at, PollAt::Time(silent_until),);
    let Ok(m_poll_at) = m.poll_at(
      PollAt::Now,
      |_| crate::explicit_answers::Presence::Absent,
      t_before,
    );
    assert_eq!(m_poll_at, PollAt::Time(silent_until),);
  }

  #[test]
  fn poll_at_waiting_after_silent_until_returns_socket_poll_at() {
    let Ok(mut m) = meta();
    let Ok(t0) = Instant::from_millis(1000);
    let Ok(()) = m.neighbor_missing(t0, NEIGHBOR);
    let silent_until = {
      let Ok(deadline) = t0.within_limits_add(Metadata::DISCOVERY_SILENT_TIME);
      deadline
    };

    let Ok(t_after) = Instant::from_millis(2500);
    assert!(t_after >= silent_until);

    let Ok(poll_at) = m.poll_at(
      PollAt::Ingress,
      |_| crate::explicit_answers::Presence::Absent,
      t_after,
    );
    assert_eq!(poll_at, PollAt::Ingress,);
    let Ok(m_poll_at) = m.poll_at(
      PollAt::Now,
      |_| crate::explicit_answers::Presence::Absent,
      t_after,
    );
    assert_eq!(m_poll_at, PollAt::Now);
    let Ok(future) = Instant::from_millis(5000);
    assert_eq!(
      {
        let Ok(explicit_value) = m.poll_at(
          PollAt::Time(future),
          |_| crate::explicit_answers::Presence::Absent,
          t_after,
        );
        explicit_value
      },
      PollAt::Time(future),
    );
  }

  #[test]
  fn poll_at_waiting_at_exact_silent_until() {
    let Ok(mut m) = meta();
    let Ok(t0) = Instant::from_millis(1000);
    let Ok(()) = m.neighbor_missing(t0, NEIGHBOR);
    let silent_until = {
      let Ok(deadline) = t0.within_limits_add(Metadata::DISCOVERY_SILENT_TIME);
      deadline
    };

    let Ok(poll_at) = m.poll_at(
      PollAt::Ingress,
      |_| crate::explicit_answers::Presence::Absent,
      silent_until,
    );
    assert_eq!(poll_at, PollAt::Ingress,);
  }

  #[test]
  fn egress_permitted_consistent_with_poll_at() {
    let Ok(mut m) = meta();
    let Ok(t0) = Instant::from_millis(1000);
    let Ok(()) = m.neighbor_missing(t0, NEIGHBOR);
    let silent_until = {
      let Ok(deadline) = t0.within_limits_add(Metadata::DISCOVERY_SILENT_TIME);
      deadline
    };

    let Ok(t_before) = Instant::from_millis(1500);
    let Ok(egress_permitted) =
      m.egress_permitted(t_before, |_| crate::explicit_answers::Presence::Absent);
    assert!(!matches!(
      egress_permitted,
      crate::explicit_answers::Egress::Permitted
    ));
    let Ok(poll_at) = m.poll_at(
      PollAt::Ingress,
      |_| crate::explicit_answers::Presence::Absent,
      t_before,
    );
    assert_eq!(poll_at, PollAt::Time(silent_until),);

    let Ok(t_after) = Instant::from_millis(2500);
    let Ok(m_egress_permitted) =
      m.egress_permitted(t_after, |_| crate::explicit_answers::Presence::Absent);
    assert!(matches!(
      m_egress_permitted,
      crate::explicit_answers::Egress::Permitted
    ));
  }

  #[test]
  fn discovery_ignores_a_reply_for_the_previous_neighbor() {
    let Ok(first) = Discovery::handle(
      NeighborState::Active,
      Request::Absent {
        neighbor: NEIGHBOR,
        now: Instant::ZERO,
      },
    );
    let Ok(other) = InternetAddress::v4([192, 168, 1, 2]);
    let Ok(second) = Discovery::handle(
      first.state,
      Request::Absent {
        neighbor: other,
        now: Instant::ZERO,
      },
    );
    let Ok(late) = Discovery::handle(
      second.state,
      Request::Observed {
        neighbor: NEIGHBOR,
        presence: Presence::Present,
      },
    );
    assert_eq!(late.state, second.state);
    let Ok(found) = Discovery::handle(
      late.state,
      Request::Observed {
        neighbor: other,
        presence: Presence::Present,
      },
    );
    assert_eq!(found.state, NeighborState::Active);
  }
}
