//! One permitted collection, one queued write and one reconnect. The provider
//! is responsible for authenticating the reply and identifying the grant.

use crate::sharing::{Action, App, Collection, Event, Freshness, Gate, Link, Permit, Write};
use console_core_state_machine::SingleEffectMachine;
use console_core_state_machine::identity::{Grant, Operation};

#[kani::proof]
#[kani::unwind(3)]
fn dispatch_requires_a_live_reply_for_the_queued_grant() {
  let permit = Permit {
    app: App(kani::any()),
    collection: Collection(kani::any()),
    grant: Grant(kani::any()),
  };
  let write = Write {
    app: permit.app,
    collection: permit.collection,
    operation: Operation(kani::any()),
  };
  let Ok(start) = Gate::<1>::initialize(&(), None);
  let Ok(discovered) = Gate::<1>::handle(start.state, Event::Discover);
  let Ok(paired) = Gate::<1>::handle(discovered.state, Event::Confirm);
  let Ok(shared) = Gate::<1>::handle(paired.state, Event::Share(permit));
  let Ok(offline) = Gate::<1>::handle(shared.state, Event::Disconnect);
  let Ok(queued) = Gate::<1>::handle(offline.state, Event::Enqueue(write));
  assert!(queued.effect.is_none());
  let Ok(waiting) = queued.state.queued();
  assert_eq!(waiting, Some(write));
  let Ok(checking) = Gate::<1>::handle(queued.state, Event::Reconnect);
  assert!(matches!(checking.effect, Some(Action::Refresh)));

  let grant = Grant(kani::any());
  let live = kani::any();
  let reply = if live {
    Freshness::Live(grant)
  } else {
    Freshness::Revoked(grant)
  };
  let Ok(observed) = Gate::<1>::handle(checking.state, Event::Scope(reply));
  let Ok(dispatch) = Gate::<1>::handle(observed.state, Event::Dispatch);

  let Ok(remaining) = dispatch.state.queued();
  if grant != permit.grant {
    assert!(observed.effect.is_none());
    assert!(dispatch.effect.is_none());
    let Ok(link) = dispatch.state.link();
    assert_eq!(link, Link::Checking);
    assert_eq!(remaining, Some(write));
    kani::cover!(live);
    kani::cover!(!live);
  } else if live {
    assert!(observed.effect.is_none());
    assert!(matches!(dispatch.effect, Some(Action::Release(id)) if id == write.operation));
    assert_eq!(remaining, None);
    kani::cover!(true, "authorized dispatch");
  } else {
    assert!(matches!(observed.effect, Some(Action::Reject(id)) if id == write.operation));
    assert!(dispatch.effect.is_none());
    assert_eq!(remaining, None);
    kani::cover!(true, "revocation");
  }
}
