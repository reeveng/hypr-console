//! Prove the publication gate and retry bounds used by compute routing.

use super::super::{Backoff, NonZeroU64};
use super::*;

fn backend(kind: u8) -> Backend {
  match kind {
    0 => Backend::SerialCpu,
    1 => Backend::Cpu,
    _ => Backend::Vulkan,
  }
}

#[kani::proof]
fn only_the_pending_effect_and_backend_can_publish() {
  let id = ComputeId(kani::any());
  let reply_id = if kani::any() {
    id
  } else {
    ComputeId(kani::any())
  };
  let pending = backend(kani::any());
  let reply = backend(kani::any());
  let expected = Attempt {
    id,
    backend: pending,
  };
  let received = Attempt {
    id: reply_id,
    backend: reply,
  };
  let Ok(running) = Profile::default().attempt(Active {
    attempt: expected,
    policy: RoutingPolicy::default(),
    mode: Mode::Automatic {
      preferred: pending,
      device: Device::Vulkan,
    },
  });
  let Ok(mut turn) = measured(running.state, received);
  assert_eq!(
    turn.effect,
    (received == expected).then_some(Effect::Publish(expected))
  );
  if received != expected {
    let Ok(accepted) = measured(turn.state, expected);
    assert_eq!(accepted.effect, Some(Effect::Publish(expected)));
    turn = accepted;
  }
  let Ok(duplicate) = measured(turn.state, expected);
  assert_eq!(duplicate.effect, None);
}

#[kani::proof]
fn fallback_retires_the_vulkan_reply_and_cancellation_retires_both() {
  let id = ComputeId(kani::any());
  let gpu = Attempt {
    id,
    backend: Backend::Vulkan,
  };
  let Ok(running) = Profile::default().attempt(Active {
    attempt: gpu,
    policy: RoutingPolicy::default(),
    mode: Mode::Automatic {
      preferred: Backend::Vulkan,
      device: Device::Vulkan,
    },
  });
  let Ok(fallback) = Route::handle(running.state, Request::Replied(gpu, AttemptResult::Failed));
  let Some(Effect::Attempt(cpu)) = fallback.effect else {
    panic!("a Vulkan failure must request CPU fallback");
  };
  assert_eq!(cpu.id, id);
  assert_ne!(cpu.backend, Backend::Vulkan);
  let Ok(mut stale) = measured(fallback.state, gpu);
  assert_eq!(stale.effect, None);
  if kani::any() {
    let Ok(()) = stale.state.abort();
    let Ok(cancelled) = measured(stale.state, cpu);
    assert_eq!(cancelled.effect, None);
    return;
  }
  let Ok(completed) = measured(stale.state, cpu);
  assert_eq!(completed.effect, Some(Effect::Publish(cpu)));
  let Ok(duplicate) = measured(completed.state, cpu);
  assert_eq!(duplicate.effect, None);
}

fn measured(profile: Profile, attempt: Attempt) -> Result<Turn, Never> {
  Route::handle(
    profile,
    Request::Replied(attempt, AttemptResult::Measured(Duration::ZERO)),
  )
}

#[kani::proof]
fn probe_and_retry_backoff_stays_within_the_cap_without_wrapping() {
  let first: u64 = kani::any();
  let maximum: u64 = kani::any();
  let turn: u64 = kani::any();
  kani::assume(![&first, &maximum].contains(&&0));
  let policy = RoutingPolicy {
    probe_every: NonZeroU64::new(first).unwrap(),
    max_probe_interval: NonZeroU64::new(maximum).unwrap(),
    ..RoutingPolicy::default()
  };
  let mut backoff = Backoff {
    interval: kani::any(),
    due: kani::any(),
  };
  let Ok(()) = backoff.advance(turn, policy);
  assert!(backoff.interval >= first.min(maximum));
  assert!(backoff.interval <= maximum);
  assert!(backoff.due >= turn);
  assert!(backoff.due - turn <= maximum);
}
