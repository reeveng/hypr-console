use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Session {
  Connected,
  Disconnected,
}

pub(super) enum Request {
  Transfers,
  Peers,
  Disconnect,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Transfer,
  HandlePeers,
  Destroy,
}

pub(super) struct Watcher;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Clipboard, Service::Events])
  }
}

#[doc = "Reject unknown services."]
#[doc = "Owner = Wayland clipboard watcher"]
#[doc = "Lifetime = 1 connection through disconnect"]
#[doc = "Cost = 1 dispatch or teardown per turn"]
#[doc = "Failure = Destroy on terminal disconnect"]
#[doc = "Recovery = Open a new connection"]
#[doc = "Late events = Disconnected sessions ignore every request"]
#[doc = "Authorize Initialize by clipboard service -> none"]
#[doc = "Authorize Disconnect by connection owner -> Destroy"]
#[doc = "Authorize Peers by peer poller -> HandlePeers"]
#[doc = "Authorize Transfers by transfer poller -> Transfer"]
impl SingleEffectMachine for Watcher {
  type Input = ();
  type State = Session;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    _: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: Session::Connected,
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let (next_state, effect) = match (state, request) {
      (Session::Disconnected, _) => (state, None),
      (Session::Connected, Request::Transfers) => (state, Some(Work::Transfer)),
      (Session::Connected, Request::Peers) => (state, Some(Work::HandlePeers)),
      (Session::Connected, Request::Disconnect) => (Session::Disconnected, Some(Work::Destroy)),
    };
    Ok(SingleTransition {
      state: next_state,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn disconnect_retires_device_once_and_prevents_peer_work() {
    let Ok(done) = Watcher::handle(Session::Connected, Request::Disconnect);
    assert_eq!(done.effect, Some(Work::Destroy));

    for request in [Request::Disconnect, Request::Peers, Request::Transfers] {
      let Ok(late) = Watcher::handle(done.state, request);
      assert_eq!(late.effect, None);
    }
  }
}
