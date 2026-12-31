#[path = "../src/userspace/scheduled/latency.rs"]
mod latency;

use console_kernel::scheduling::RunnableSlots;
use latency::{InvalidSlot, ROLES, Role, Selector};

#[test]
fn the_reply_boost_expires_with_the_wait_and_never_resurrects_a_parked_task()
-> Result<(), InvalidSlot> {
  let reader = Role::Reader.slot()?;
  let server = Role::Server.slot()?;
  let Ok(mut selector) = Selector::new(reader);
  let Ok(ready) = RunnableSlots::EMPTY.wake(reader);
  let Ok(both) = ready.wake(server);
  assert_eq!(selector.dispatch(both, Some(()))?, Some(server));
  assert_eq!(selector.dispatch(both, None)?, Some(reader));
  assert_eq!(selector.dispatch(ready, Some(()))?, Some(reader));
  assert_eq!(selector.dispatch(RunnableSlots::EMPTY, None)?, None);
  Ok(())
}

#[test]
fn every_continuously_runnable_role_gets_a_turn_within_sixteen_decisions()
-> Result<(), InvalidSlot> {
  let mut ready = RunnableSlots::EMPTY;
  for &role in ROLES {
    let Ok(next) = ready.wake(role.slot()?);
    ready = next;
  }
  let Ok(mut selector) = Selector::new(Role::Server.slot()?);
  let mut unseen = ready;
  for _ in 0..16 {
    let selected = selector.dispatch(ready, None)?.ok_or(InvalidSlot)?;
    let Ok(left) = unseen.park(selected);
    unseen = left;
  }
  assert_eq!(unseen, RunnableSlots::EMPTY);
  let Ok(()) = selector.expired(Role::Worker);
  let first = selector.dispatch(ready, None)?.ok_or(InvalidSlot)?;
  assert_eq!(Role::from_slot(first)?, Role::Client);
  let Ok(()) = selector.expired(Role::Client);
  assert_eq!(selector.dispatch(ready, None)?, Some(Role::Server.slot()?));
  Ok(())
}
