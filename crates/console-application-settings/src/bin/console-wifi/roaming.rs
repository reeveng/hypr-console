use super::{Left, Receiving, wifi};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Default)]
pub(super) struct State {
  left: Left,
  phase: Phase,
}

#[derive(Default)]
enum Phase {
  #[default]
  Waiting,
  Inspecting,
  Joining(Option<(String, i32)>),
}

pub(super) struct Scan {
  pub networks: Vec<wifi::Network>,
  pub saved: Vec<String>,
  pub link: Receiving,
}

pub(super) enum Request {
  Scanned,
  Observed(Scan),
  Joined,
  Failed,
}

pub(super) enum Work {
  Inspect,
  Join(wifi::Move),
}

pub(super) struct Roaming;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Work::Inspect => &[Service::Process, Service::Network],
      Work::Join(_) => &[Service::Notifications, Service::Process, Service::Network],
    })
  }
}

#[doc = "Owner = Wireless roaming controller"]
#[doc = "Lifetime = 1 network monitor"]
#[doc = "Cost = 1 inspection or join at a time"]
#[doc = "Failure = A failed operation leaves departure history unchanged."]
#[doc = "Recovery = Wait for the next scan to retry."]
#[doc = "Late events = Only the matching phase accepts observations and successful joins."]
#[doc = "Authorize Initialize by wireless monitor -> none"]
#[doc = "Authorize Scanned by scan listener -> Inspect"]
#[doc = "Authorize Observed by network inspector -> Join"]
#[doc = "Authorize Joined by connection driver -> none"]
#[doc = "Authorize Failed by network driver -> none"]
impl SingleEffectMachine for Roaming {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    _: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: State::default(),
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let State { mut left, phase } = state;
    let (next_phase, effect) = match (phase, request) {
      (Phase::Waiting, Request::Scanned) => (Phase::Inspecting, Some(Work::Inspect)),
      (Phase::Inspecting, Request::Observed(scan)) => {
        let Ok(step) = observed(&left, scan);

        step
      }
      (Phase::Joining(remember), Request::Joined) => {
        let Ok(step) = joined(&mut left, remember);

        step
      }
      (_, Request::Failed) => (Phase::Waiting, None),
      (current, _) => (current, None),
    };
    let next_state = State {
      left,
      phase: next_phase,
    };
    Ok(SingleTransition {
      state: next_state,
      effect,
    })
  }
}

fn observed(left: &Left, scan: Scan) -> Result<(Phase, Option<Work>), Never> {
  let Ok(better) = wifi::better(&scan.networks, &scan.saved, scan.link, left);

  Ok(match better {
    Some(chosen) => {
      let Ok(remember) = chosen.departure();

      (Phase::Joining(remember), Some(Work::Join(chosen)))
    }
    None => (Phase::Waiting, None),
  })
}

fn joined(
  left: &mut Left,
  remember: Option<(String, i32)>,
) -> Result<(Phase, Option<Work>), Never> {
  left.extend(remember);
  Ok((Phase::Waiting, None))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn failed_activations_do_not_change_roaming_history() {
    let mut state = State::default();

    for (reply, count) in [(Request::Failed, 0), (Request::Joined, 1)] {
      let Ok(scan) = Roaming::handle(state, Request::Scanned);
      let Ok(networks) = wifi::networks("yes:Here:80:5180 MHz:WPA2\nno:Other:64:2412 MHz:WPA2");
      let Ok(join) = Roaming::handle(
        scan.state,
        Request::Observed(Scan {
          networks,
          saved: vec![String::from("Here"), String::from("Other")],
          link: Receiving::Slowest,
        }),
      );
      assert!(matches!(join.effect, Some(Work::Join(_))));
      let Ok(done) = Roaming::handle(join.state, reply);
      state = done.state;
      assert_eq!(state.left.len(), count);
    }
  }
}
