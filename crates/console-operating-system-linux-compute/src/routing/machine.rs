use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::Duration;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use super::{Backend, ComputeId, Device, History, RoutingPolicy};

pub(super) struct Route;

#[derive(Default)]
pub(super) struct Profile {
  pub(super) history: History,
  active: Option<Active>,
}

#[derive(Clone, Copy)]
pub(super) enum Intent {
  Automatic(Device),
  Verify,
}

pub(super) struct Start {
  pub(super) id: ComputeId,
  pub(super) policy: RoutingPolicy,
  pub(super) intent: Intent,
}

struct Active {
  attempt: Attempt,
  policy: RoutingPolicy,
  mode: Mode,
}

#[derive(Clone, Copy)]
enum Mode {
  Automatic { preferred: Backend, device: Device },
  Fallback,
  Verify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Attempt {
  pub(super) id: ComputeId,
  pub(super) backend: Backend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
  Attempt(Attempt),
  Publish(Attempt),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Attempt(_) => &[Service::Compute, Service::Clock],
      Self::Publish(_) => &[],
    })
  }
}

pub(super) enum Request {
  Start(Start),
  Replied(Attempt, AttemptResult),
}

pub(super) enum AttemptResult {
  Measured(Duration),
  Failed,
  Disagreed,
}

type Turn = SingleTransition<Profile, Effect>;

#[doc = "Owner = The compute profile owns the active attempt and backend measurements."]
#[doc = "Lifetime = 1 active request through publication, failure or abort"]
#[doc = "Cost = 3 backends at most in a verification pass and one effect per turn"]
#[doc = "Failure = Disagreement invalidates measurements and failed attempts publish no result."]
#[doc = "Recovery = Automatic Vulkan failure permits a CPU fallback for the same request."]
#[doc = "Late events = Only the active request identifier and backend can consume a reply."]
#[doc = "Authorize Initialize by profile owner -> none"]
#[doc = "Authorize Start by compute caller -> Attempt"]
#[doc = "Authorize Replied by active backend -> Attempt, Publish"]
impl SingleEffectMachine for Route {
  type Input = ();
  type State = Profile;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_input: &(), previous: Option<Profile>) -> Result<Turn, Never> {
    let profile = match previous {
      Some(profile) => profile,
      None => Profile::default(),
    };
    profile.emit(None)
  }

  fn handle(state: Profile, request: Request) -> Result<Turn, Never> {
    match request {
      Request::Start(start) => state.begin(start),
      Request::Replied(attempt, result) => state.replied(attempt, result),
    }
  }
}

impl Profile {
  fn emit(self, effect: Option<Effect>) -> Result<Turn, Never> {
    Ok(SingleTransition {
      state: self,
      effect,
    })
  }

  pub(super) fn abort(&mut self) -> Result<(), Never> {
    self.active = None;
    Ok(())
  }

  fn begin(mut self, start: Start) -> Result<Turn, Never> {
    let request = match self.active.is_none().then_some(start) {
      Some(request) => request,
      None => return self.emit(None),
    };

    self.history.turns = self.history.turns.within_limits_add(1);
    let (backend, mode) = match request.intent {
      Intent::Verify => (Backend::SerialCpu, Mode::Verify),
      Intent::Automatic(device) => {
        let Ok(available) = self.history.available(request.policy, device);
        let Ok(preferred) = self.history.preferred(available);
        let Ok(selected) = self.history.choose(available, preferred);
        (selected, Mode::Automatic { preferred, device })
      }
    };
    self.attempt(Active {
      attempt: Attempt {
        id: request.id,
        backend,
      },
      policy: request.policy,
      mode,
    })
  }

  fn attempt(mut self, active: Active) -> Result<Turn, Never> {
    let attempt = active.attempt;
    self.active = Some(active);
    self.emit(Some(Effect::Attempt(attempt)))
  }

  fn replied(mut self, attempt: Attempt, result: AttemptResult) -> Result<Turn, Never> {
    let active = match self.active.take_if(|pending| pending.attempt == attempt) {
      Some(active) => active,
      None => return self.emit(None),
    };

    match result {
      AttemptResult::Measured(elapsed) => self.measured(active, elapsed),
      AttemptResult::Failed => self.failed(active),
      AttemptResult::Disagreed => self.disagreed(attempt.backend),
    }
  }

  fn measured(mut self, active: Active, elapsed: Duration) -> Result<Turn, Never> {
    let Attempt { id, backend } = active.attempt;
    let Ok(()) = self.history.record(backend, elapsed);
    let policy = active.policy;

    match active.mode {
      Mode::Automatic { preferred, device } => {
        let Ok(available) = self.history.available(policy, device);
        let Ok(next) = self.history.preferred(available);

        match (
          bool::then_some(preferred == next, ()),
          bool::then_some(backend == preferred, ()),
        ) {
          (None, _) => {
            let Ok(()) = self.history.reset_probes(policy);
          }
          (Some(()), None) => {
            let Ok(samples) = self.history.samples.get_mut(backend);
            let Ok(()) = samples.probe.advance(self.history.turns, policy);
          }
          (Some(()), Some(())) => {}
        }

        self.emit(Some(Effect::Publish(active.attempt)))
      }
      Mode::Fallback => self.emit(Some(Effect::Publish(active.attempt))),
      Mode::Verify => {
        let Ok(samples) = self.history.samples.get_mut(backend);
        samples.mismatch = false;
        let next = match backend {
          Backend::SerialCpu => Backend::Cpu,
          Backend::Cpu => Backend::Vulkan,
          Backend::Vulkan => {
            let Ok(()) = self.history.reset_probes(policy);
            return self.emit(Some(Effect::Publish(Attempt {
              id,
              backend: Backend::SerialCpu,
            })));
          }
        };
        self.attempt(Active {
          attempt: Attempt { id, backend: next },
          ..active
        })
      }
    }
  }

  fn failed(mut self, active: Active) -> Result<Turn, Never> {
    let backend = active.attempt.backend;
    let policy = active.policy;

    match (backend, active.mode) {
      (Backend::Vulkan, _) | (_, Mode::Verify) => {
        let Ok(samples) = self.history.samples.get_mut(backend);
        let Ok(()) = samples.retry.advance(self.history.turns, policy);
      }
      (Backend::SerialCpu | Backend::Cpu, Mode::Automatic { .. } | Mode::Fallback) => {}
    }

    match (backend, active.mode) {
      (Backend::Vulkan, Mode::Automatic { .. }) => {
        let Ok(available) = self.history.available(policy, Device::CpuOnly);
        let Ok(cpu) = self.history.preferred(available);
        self.attempt(Active {
          attempt: Attempt {
            backend: cpu,
            ..active.attempt
          },
          mode: Mode::Fallback,
          ..active
        })
      }
      (Backend::SerialCpu | Backend::Cpu, _)
      | (Backend::Vulkan, Mode::Fallback | Mode::Verify) => self.emit(None),
    }
  }

  fn disagreed(mut self, backend: Backend) -> Result<Turn, Never> {
    let Ok(samples) = self.history.samples.get_mut(backend);
    samples.mismatch = true;
    samples.elapsed.clear();
    self.emit(None)
  }
}

#[cfg(kani)]
#[path = "../../../../proofs/compute_completion.rs"]
mod proofs;

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_stale_gpu_reply_and_a_duplicate_cpu_reply_emit_no_effect() {
    let id = ComputeId(16);
    let mut profile = Profile::default();

    for (backend, millis) in [
      (Backend::SerialCpu, 30),
      (Backend::Cpu, 20),
      (Backend::Vulkan, 4),
    ] {
      let Ok(()) = profile
        .history
        .record(backend, Duration::from_millis(millis));
    }

    let policy = RoutingPolicy::default();
    let Ok(()) = profile.history.reset_probes(policy);
    let Ok(started) = Route::handle(
      profile,
      Request::Start(Start {
        id,
        policy,
        intent: Intent::Automatic(Device::Vulkan),
      }),
    );
    let gpu = Attempt {
      id,
      backend: Backend::Vulkan,
    };
    assert_eq!(started.effect, Some(Effect::Attempt(gpu)));
    let Ok(fallback) = Route::handle(started.state, Request::Replied(gpu, AttemptResult::Failed));
    let cpu = Attempt {
      id,
      backend: Backend::Cpu,
    };
    assert_eq!(fallback.effect, Some(Effect::Attempt(cpu)));
    let measured = || AttemptResult::Measured(Duration::from_millis(4));
    let Ok(late) = Route::handle(fallback.state, Request::Replied(gpu, measured()));
    assert_eq!(late.effect, None);
    let Ok(ordinary) = Route::handle(late.state, Request::Replied(cpu, measured()));
    assert_eq!(ordinary.effect, Some(Effect::Publish(cpu)));
    let Ok(duplicate) = Route::handle(ordinary.state, Request::Replied(cpu, measured()));
    assert_eq!(duplicate.effect, None);
  }
}
