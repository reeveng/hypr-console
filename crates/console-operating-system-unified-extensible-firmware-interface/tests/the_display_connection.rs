#[path = "../src/generation/monitor/connection.rs"]
mod connection;

use connection::{Bars, Change, Connection, Displays, InvalidMapping, Position, Request};
use console_core_state_machine::{Never, portable::Effect};

#[derive(Debug, PartialEq, Eq)]
enum Call {
  Read,
  Swap,
  Release(Option<Position>),
}

struct Bridge {
  active: Option<Position>,
  requests: u32,
  calls: Vec<Call>,
}

impl Displays<Position> for Bridge {
  type Fault = ();

  fn exchange(&mut self, spare: &mut Position) -> Result<(), ()> {
    self.calls.push(Call::Swap);
    let screen = self.active.as_mut().ok_or(())?;
    core::mem::swap(screen, spare);
    Ok(())
  }

  fn requests(&mut self) -> Result<u32, Never> {
    self.calls.push(Call::Read);
    Ok(self.requests)
  }

  fn eject(&mut self) -> Result<(), Never> {
    self.calls.push(Call::Release(self.active));
    Ok(())
  }
}

#[test]
fn a_pair_only_swaps_when_the_requested_position_changes() {
  use Position::{External, Internal};
  use Request::Home;
  let Ok(toggle) = Request::toggle(None);
  let Ok(busy) = Request::toggle(Some(()));

  for (active, spare, request, destination, change) in [
    (Internal, External, toggle, External, Change::Switched),
    (External, Internal, toggle, Internal, Change::Switched),
    (Internal, External, Home, Internal, Change::Unchanged),
    (Internal, External, busy, Internal, Change::Unchanged),
    (External, Internal, busy, External, Change::Unchanged),
    (External, Internal, Home, Internal, Change::Switched),
  ] {
    let mut output = Connection::Paired { active, spare };
    let mut bridge = Bridge {
      active: Some(active),
      requests: 1,
      calls: Vec::new(),
    };
    let effect = output.handle(request);
    assert!(bridge.calls.is_empty());
    assert_eq!(effect.run(&mut bridge), Ok(change));
    assert_eq!(bridge.active, Some(destination));
    assert_eq!(bridge.calls.is_empty(), active == destination);
  }
}

#[test]
fn only_the_downstream_slot_can_retire_the_display_and_only_once() {
  use Call::{Read, Release, Swap};
  use Position::{External, Internal};

  for (active, spare, expected, calls) in [
    (
      Internal,
      External,
      Change::Unchanged,
      [Read, Release(Some(Internal))].as_slice(),
    ),
    (
      External,
      Internal,
      Change::Detached,
      [Read, Swap, Release(Some(Internal))].as_slice(),
    ),
  ] {
    let mut output = Connection::Paired { active, spare };
    let mut bridge = Bridge {
      active: Some(active),
      requests: 2,
      calls: Vec::new(),
    };
    assert_eq!(
      output.handle(Request::Poll).run(&mut bridge),
      Ok(Change::Unchanged)
    );
    assert_eq!(bridge.calls, [Read]);
    bridge.calls.clear();
    bridge.requests = 3;
    assert_eq!(output.handle(Request::Poll).run(&mut bridge), Ok(expected));
    assert!(matches!(output, Connection::Alone));
    assert_eq!(
      output.handle(Request::Poll).run(&mut bridge),
      Ok(Change::Unchanged)
    );
    assert_eq!(
      output.handle(Request::Toggle).run(&mut bridge),
      Ok(Change::Unavailable)
    );
    assert_eq!(bridge.calls, calls);
  }
}

#[test]
fn losing_the_active_screen_defers_ejection_until_restoration_succeeds() {
  use Position::{External, Internal};
  let mut output = Connection::Paired {
    active: External,
    spare: Internal,
  };
  let mut bridge = Bridge {
    active: None,
    requests: 1,
    calls: Vec::new(),
  };
  assert_eq!(
    output.handle(Request::Poll).run(&mut bridge),
    Ok(Change::Unavailable)
  );
  assert_eq!(bridge.calls, [Call::Read, Call::Swap]);
  assert!(matches!(
    output,
    Connection::Paired {
      active: External,
      spare: Internal
    }
  ));
  bridge.active = Some(External);
  assert_eq!(
    output.handle(Request::Poll).run(&mut bridge),
    Ok(Change::Detached)
  );
  assert_eq!(bridge.calls.last(), Some(&Call::Release(Some(Internal))));
}

#[test]
fn the_two_pci_windows_must_be_aligned_disjoint_and_inside_the_aperture() {
  for (base, registers, expected) in [
    (0x8000_0000, 0x8100_0000, Ok(())),
    (0xfe00_0000, 0xffff_f000, Ok(())),
    (0x8200_0000, 0x8100_0000, Ok(())),
    (0x8000_0000, 0x80ff_f000, Err(InvalidMapping)),
    (0x8000_0001, 0x8200_0000, Err(InvalidMapping)),
    (0x8000_0000, 0x8100_0001, Err(InvalidMapping)),
    (0x7f00_0000, 0x8200_0000, Err(InvalidMapping)),
    (0xff00_0000, 0x8200_0000, Err(InvalidMapping)),
    (0x8200_0000, 0x7fff_f000, Err(InvalidMapping)),
    (0x8200_0000, 0x1_0000_0000, Err(InvalidMapping)),
  ] {
    assert_eq!(connection::validate(Bars { base, registers }), expected);
  }
}
