use super::{BTreeSet, EventGroup, Message};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Default)]
pub(super) enum Connection<S> {
  #[default]
  Dormant,
  Reconnecting,
  Established(S),
  Closed,
}

pub(super) struct State<S> {
  pub groups: BTreeSet<EventGroup>,
  pub connection: Connection<S>,
}

impl<S> Default for State<S> {
  fn default() -> Self {
    Self {
      groups: BTreeSet::new(),
      connection: Connection::Dormant,
    }
  }
}

pub(super) enum Request<S> {
  Subscribe(EventGroup),
  Unsubscribe(EventGroup),
  Started,
  Connected,
  Replayed(S),
  Lost,
  Stop,
}

pub(super) enum Work<S> {
  Start,
  Replay,
  Send(Message),
  Shutdown(S),
}

impl<S> EffectDependencies for Work<S> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Start => &[Service::Process, Service::Clock, Service::Events],
      Self::Replay | Self::Send(_) | Self::Shutdown(_) => &[Service::Events],
    })
  }
}

#[doc = "Owner = The event subscription owns its group set and established writer."]
#[doc = "Lifetime = 1 subscription session through stop"]
#[doc = "Cost = 1 set entry per distinct group and at most one writer action per turn"]
#[doc = "Failure = Connection loss retires the established writer."]
#[doc = "Recovery = Reconnection replays the groups before installing a writer."]
#[doc = "Late events = A replay outside reconnection shuts down the returned writer."]
#[doc = "Authorize Initialize by event client -> none"]
#[doc = "Authorize Subscribe by event client -> Start, Send"]
#[doc = "Authorize Unsubscribe by event client -> Send"]
#[doc = "Authorize Started by connection worker -> none"]
#[doc = "Authorize Connected by connection worker -> Replay"]
#[doc = "Authorize Replayed by connection worker -> Shutdown"]
#[doc = "Authorize Lost by connection monitor -> Shutdown"]
#[doc = "Authorize Stop by event client -> Shutdown"]
impl<S> SingleEffectMachine for State<S> {
  type State = Self;
  type Input = ();
  type Request = Request<S>;
  type Effect = Work<S>;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Work<S>>, Never> {
    Ok(SingleTransition {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(
    mut state: Self,
    request: Request<S>,
  ) -> Result<SingleTransition<Self, Work<S>>, Never> {
    let effect = match request {
      Request::Subscribe(group) => {
        match (&state.connection, state.groups.insert(group.clone())) {
          (Connection::Dormant, _) => Some(Work::Start),
          (Connection::Established(_), true) => Some(Work::Send(Message::Subscribe(group))),
          (Connection::Established(_), false)
          | (Connection::Reconnecting | Connection::Closed, _) => None,
        }
      }
      Request::Unsubscribe(group) => match (state.groups.take(&group), &state.connection) {
        (Some(group_2), Connection::Established(_)) => {
          Some(Work::Send(Message::Unsubscribe(group_2)))
        }
        _ => None,
      },
      Request::Started => {
        let Ok(()) = Self::handle_started(&mut state);

        None
      }
      Request::Connected => {
        let Ok(selected_connection) = Self::handle_connection(&state);
        selected_connection
      }
      Request::Replayed(writer) => match state.connection {
        Connection::Reconnecting => {
          state.connection = Connection::Established(writer);
          None
        }
        Connection::Dormant | Connection::Established(_) | Connection::Closed => {
          Some(Work::Shutdown(writer))
        }
      },
      Request::Lost | Request::Stop => {
        let next = match (&state.connection, request) {
          (Connection::Closed, _) | (_, Request::Stop) => Connection::Closed,
          _ => Connection::Reconnecting,
        };

        match std::mem::replace(&mut state.connection, next) {
          Connection::Established(writer) => Some(Work::Shutdown(writer)),
          Connection::Dormant | Connection::Reconnecting | Connection::Closed => None,
        }
      }
    };
    Ok(SingleTransition { state, effect })
  }
}

impl<S> State<S> {
  fn handle_started(state: &mut Self) -> Result<(), Never> {
    match state.connection {
      Connection::Dormant => state.connection = Connection::Reconnecting,
      Connection::Established(_) | Connection::Reconnecting | Connection::Closed => {}
    }

    Ok(())
  }

  fn handle_connection(state: &Self) -> Result<Option<Work<S>>, Never> {
    Ok(match state.connection {
      Connection::Reconnecting => Some(Work::Replay),
      Connection::Dormant | Connection::Established(_) | Connection::Closed => None,
    })
  }
}

impl<S> State<S> {
  pub fn update(&mut self, request: Request<S>) -> Result<Option<Work<S>>, Never> {
    Self::apply_to(self, request)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reconnect_replays_only_current_groups_and_stop_is_terminal() {
    let mut state = State::<u32>::default();
    assert!(matches!(
      state.update(Request::Subscribe(EventGroup::Wifi)),
      Ok(Some(Work::Start))
    ));
    let Ok(_) = state.update(Request::Started);
    let Ok(_) = state.update(Request::Replayed(1));
    assert!(matches!(
      state.update(Request::Lost),
      Ok(Some(Work::Shutdown(1)))
    ));
    let Ok(_) = state.update(Request::Unsubscribe(EventGroup::Wifi));
    assert!(matches!(
      state.update(Request::Connected),
      Ok(Some(Work::Replay))
    ));
    assert!(state.groups.is_empty());
    let Ok(_) = state.update(Request::Stop);
    assert!(matches!(
      state.update(Request::Replayed(2)),
      Ok(Some(Work::Shutdown(2)))
    ));
    assert!(matches!(state.connection, Connection::Closed));
  }
}
