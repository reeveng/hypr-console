//! Check the effect against the change in ownership for every phase and request.

use crate::input::pointer::constraint::{Constraint, Effect, Lifetime, Phase, Request};
use console_core_state_machine::{EffectDependencies, Service};

#[kani::proof]
fn activation_and_deactivation_exactly_track_the_active_phase() {
  let lifetime = if kani::any() {
    Lifetime::Oneshot
  } else {
    Lifetime::Persistent
  };
  let mut constraint = match kani::any::<u8>() {
    0 => Constraint::Waiting(lifetime),
    1 => Constraint::Active(lifetime),
    2 => Constraint::Released,
    _ => Constraint::Finished,
  };
  let request = match kani::any::<u8>() {
    0 => Request::Inside,
    1 => Request::Outside,
    _ => Request::Release,
  };
  let Ok(before) = constraint.phase();
  let Ok(effect) = constraint.request(request);
  let Ok(after) = constraint.phase();
  assert_eq!(
    matches!(effect, Some(Effect::Activate)),
    before != Phase::Active && after == Phase::Active
  );
  assert_eq!(
    matches!(effect, Some(Effect::Deactivate)),
    before == Phase::Active && after != Phase::Active
  );
  if before == Phase::Finished {
    assert!(after == Phase::Finished);
  }
  if let Some(change) = effect {
    let Ok(services) = change.services();
    assert_eq!(services, &[Service::Input]);
  }
  kani::cover!(matches!((before, after), (Phase::Active, Phase::Released)));
  kani::cover!(matches!((before, after), (Phase::Active, Phase::Finished)));
  kani::cover!(matches!((before, after), (Phase::Waiting, Phase::Active)));
}
