//! The boot processor alone requests work. Only the application processor
//! consumes a slice and acknowledges cancellation after reaping the child.
//! Once the UI selects local execution, a delayed processor cannot start a
//! second worker or turn that local session into a failed one.
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum State {
  Offline,
  Local,
  Parked,
  Runnable,
  Reporting,
  Draining,
  Failed,
}

pub(super) enum Event {
  Online,
  StartupExpired,
  Demand(Option<()>),
  Dispatch,
  Progress,
  Reaped,
  Fault,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Work {
  Park,
  Slice,
  Report,
  Stop,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Report => &[Service::Console],
      Self::Slice | Self::Park | Self::Stop => &[Service::Scheduler],
    })
  }
}

#[doc = "Authorize Initialize by boot processor -> none"]
#[doc = "Authorize Online by secondary after private mappings and timer setup -> none"]
#[doc = "Authorize StartupExpired by boot processor at startup deadline -> none"]
#[doc = "Authorize Demand by the desktop queue owner -> Report"]
#[doc = "Authorize Dispatch by the secondary scheduler -> Slice, Stop, Park"]
#[doc = "Authorize Progress by the secondary after a preemption -> none"]
#[doc = "Authorize Reaped by the secondary after releasing the child -> none"]
#[doc = "Authorize Fault by the secondary leaving its dispatch driver -> none"]
#[doc = "Owner = The boot CPU owns the request, the secondary owns its reserved pages and child."]
#[doc = "Lifetime = 1 timer slice per dispatch, with at most 2000000 demand probes before stop fails."]
#[doc = "Cost = 1 worker slot with private task mappings and one pending progress notice."]
#[doc = "Failure = An unavailable processor selects local execution. A live worker fault stops dispatch."]
#[doc = "Recovery = Keep reserved pages isolated and refuse new work after a remote fault."]
#[doc = "Late events = Local ignores late startup. Draining ignores progress until reaping completes."]
impl SingleEffectMachine for State {
  type State = Self;
  type Input = ();
  type Request = Event;
  type Effect = Work;

  fn initialize(_: &(), previous: Option<Self>) -> Result<SingleTransition<Self, Work>, Never> {
    let state = match previous {
      Some(cpu) => cpu,
      None => Self::Offline,
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, event: Event) -> Result<SingleTransition<Self, Work>, Never> {
    use Event::*;
    use State::*;
    let next = match (state, event) {
      (Offline, StartupExpired | Fault) => Local,
      (Local, _) => Local,
      (Offline, Online) => Parked,
      (_, Fault) => Failed,
      (_, request @ (Online | StartupExpired | Demand(_) | Reaped | Dispatch | Progress)) => {
        return state.schedule(request);
      }
    };
    Ok(SingleTransition {
      state: next,
      effect: None,
    })
  }
}

impl State {
  fn schedule(self, event: Event) -> Result<SingleTransition<Self, Work>, Never> {
    let state = match (self, event) {
      (_, Event::Demand(pending)) => return self.demand(pending),
      (_, Event::Dispatch) => return self.dispatch(),
      (Self::Runnable, Event::Progress) => Self::Reporting,
      (Self::Draining, Event::Reaped) => Self::Parked,
      (
        _,
        Event::Online | Event::StartupExpired | Event::Reaped | Event::Progress | Event::Fault,
      ) => self,
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn demand(self, pending: Option<()>) -> Result<SingleTransition<Self, Work>, Never> {
    let (state, effect) = match (self, pending) {
      (Self::Parked, Some(())) => (Self::Runnable, None),
      (Self::Reporting, Some(())) => (Self::Runnable, Some(Work::Report)),
      (Self::Runnable | Self::Reporting, None) => (Self::Draining, None),
      _ => (self, None),
    };
    Ok(SingleTransition { state, effect })
  }

  fn dispatch(self) -> Result<SingleTransition<Self, Work>, Never> {
    let effect = match self {
      Self::Runnable | Self::Reporting => Some(Work::Slice),
      Self::Draining => Some(Work::Stop),
      Self::Parked => Some(Work::Park),
      Self::Offline | Self::Local | Self::Failed => None,
    };
    Ok(SingleTransition {
      state: self,
      effect,
    })
  }
}
