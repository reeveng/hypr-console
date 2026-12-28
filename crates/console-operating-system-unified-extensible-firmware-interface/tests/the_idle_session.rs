#[path = "../src/generation/power/idle.rs"]
mod idle;

use console_core_state_machine::{Never, portable::Effect};
use console_operating_system_consoleos::login::seat::{
  State::{self, Active, Locked, Public, SignedOut},
  User::{First, Second},
};
use idle::{
  Event::{self, Button, Idle, Input, Sleep},
  Host,
  Power::{self, Awake, Suspended, Unavailable},
  Route::{self, Consumed, Exit, Forward},
};

#[derive(Debug, PartialEq, Eq)]
enum Call {
  Lock,
  Cover,
  Deny,
  Wait,
  Wake,
}

use Call::{Cover, Deny, Lock, Wait, Wake};

struct Seat {
  lock: Result<(), ()>,
  calls: Vec<Call>,
}

impl Host for Seat {
  type Failure = ();

  fn lock_seat(&mut self) -> Result<(), ()> {
    self.calls.push(Lock);
    self.lock
  }

  fn cover(&mut self) -> Result<(), Never> {
    self.calls.push(Cover);
    Ok(())
  }

  fn denied(&mut self) -> Result<(), Never> {
    self.calls.push(Deny);
    Ok(())
  }

  fn wait(&mut self) -> Result<(), Never> {
    self.calls.push(Wait);
    Ok(())
  }

  fn wake(&mut self) -> Result<(), Never> {
    self.calls.push(Wake);
    Ok(())
  }
}

fn observe(power: Power, seat: State, event: Event) -> Result<(Power, Route, Vec<Call>), Never> {
  let mut host = Seat {
    lock: Ok(()),
    calls: Vec::new(),
  };
  let effect = power.dispatch(seat, event);
  let Ok((next, route)) = effect.run(&mut host);
  Ok((next, route, host.calls))
}

#[test]
fn the_button_and_the_keyboard_require_the_same_successful_lock() {
  for event in [Button, Sleep] {
    for user in [First, Second] {
      let seat = Active(user);
      assert_eq!(
        observe(Awake, seat, event),
        Ok((Suspended, Consumed, vec![Lock, Cover]))
      );
      let mut host = Seat {
        lock: Err(()),
        calls: Vec::new(),
      };
      assert_eq!(
        Awake.dispatch(seat, event).run(&mut host),
        Ok((Awake, Exit))
      );
      assert_eq!(host.calls, [Lock]);
    }
  }
}

#[test]
fn only_an_explicit_sleep_request_reports_unavailability() {
  for seat in [Public, SignedOut, Locked(First), Locked(Second)] {
    assert_eq!(
      observe(Awake, seat, Sleep),
      Ok((Awake, Consumed, vec![Deny]))
    );
    assert_eq!(observe(Awake, seat, Button), Ok((Awake, Forward, vec![])));
  }

  for seat in [
    Public,
    SignedOut,
    Active(First),
    Active(Second),
    Locked(First),
    Locked(Second),
  ] {
    assert_eq!(
      observe(Unavailable, seat, Sleep),
      Ok((Unavailable, Consumed, vec![Deny]))
    );
    assert_eq!(
      observe(Unavailable, seat, Button),
      Ok((Unavailable, Forward, vec![]))
    );

    for event in [Input, Idle] {
      assert_eq!(observe(Awake, seat, event), Ok((Awake, Forward, vec![])));
      assert_eq!(
        observe(Unavailable, seat, event),
        Ok((Unavailable, Forward, vec![]))
      );
    }
  }
}

#[test]
fn suspended_input_never_reaches_a_workspace_or_unlock_prompt() {
  for seat in [Locked(First), Locked(Second)] {
    assert_eq!(
      observe(Suspended, seat, Button),
      Ok((Awake, Consumed, vec![Wake]))
    );
    assert_eq!(
      observe(Suspended, seat, Idle),
      Ok((Suspended, Consumed, vec![Wait]))
    );
    assert_eq!(
      observe(Suspended, seat, Input),
      Ok((Suspended, Consumed, vec![]))
    );
    assert_eq!(
      observe(Suspended, seat, Sleep),
      Ok((Suspended, Consumed, vec![]))
    );
  }

  for seat in [Public, SignedOut, Active(First), Active(Second)] {
    for event in [Button, Sleep, Idle, Input] {
      assert_eq!(
        observe(Suspended, seat, event),
        Ok((Suspended, Exit, vec![]))
      );
    }
  }
}
