use super::*;

#[kani::proof]
fn only_the_current_lock_can_be_confirmed_and_only_once() {
  let old: u8 = kani::any();
  let current: u8 = kani::any();
  kani::assume(old != current);
  let frame = if kani::any() { Some(old) } else { None };
  let Ok((state, confirmation)) = Session::Blanking(current).confirm(frame, |owner| *owner);
  assert!(matches!(state, Session::Blanking(owner) if owner == current));
  assert_eq!(confirmation, None);

  let Ok((state, confirmation)) = state.confirm(Some(current), |owner| *owner);
  assert!(matches!(state, Session::Locked(owner) if owner == current));
  assert_eq!(confirmation, Some(current));

  let Ok((_, duplicate)) = state.confirm(Some(current), |owner| *owner);
  assert_eq!(duplicate, None);
}

#[kani::proof]
fn a_disconnected_owner_cannot_be_confirmed_by_an_in_flight_frame() {
  let owner: u8 = kani::any();
  let session = if kani::any() {
    Session::Blanking(owner)
  } else {
    Session::Locked(owner)
  };
  let Ok(before) = session.protection();
  let Ok((state, effect)) = session.disconnect(Equality::Unequal);
  assert!(matches!(state, Session::Blanking(id) | Session::Locked(id) if id == owner));
  assert!(effect.is_none());
  let Ok((state, effect)) = state.disconnect(Equality::Equal);
  assert!(matches!(effect, Some(LockEffect::RefreshFocus)));
  let Ok((state, confirmation)) = state.confirm(kani::any(), |id| *id);
  assert!(matches!(state, Session::Abandoned(_)));
  assert_eq!(confirmation, None);
  let Ok(after) = state.protection();
  assert_eq!(before, after);
}
