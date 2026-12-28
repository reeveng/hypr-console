#[path = "../src/generation/access/keyboard.rs"]
mod keyboard;
#[path = "../src/generation/access/logout.rs"]
mod logout;

use console_core_state_machine::{Never, portable::Effect};
use console_operating_system_consoleos::{
  events::KeyEdge::{Press, Release},
  input::BootReport,
  login::seat::{
    State::{Active, Locked, Public, SignedOut},
    User::First,
  },
};
use keyboard::{Credential, Key, Keyboard};
use logout::{Failure, Program, SessionCleanup};

const ESCAPE: u16 = 0x29;
const RETURN: u16 = 0x28;

#[derive(Debug)]
struct InvalidReport;

#[test]
fn the_entire_lock_chord_must_be_released_before_login() -> Result<(), InvalidReport> {
  let mut keys = Keyboard::default();
  let Ok(raw) = BootReport::read([2, 0, 0x42, 0, 0, 0, 0, 0]);
  let chord = raw.ok_or(InvalidReport)?;
  let Ok(()) = keys.observe(chord);
  assert_eq!(keys.route(Active(First), Press, 0x42), Ok(Key::Lock));
  let Ok(()) = keys.cover();
  let Ok(report) = BootReport::read([2, 0, 0, 0, 0, 0, 0, 0]);
  let shift = report.ok_or(InvalidReport)?;
  let Ok(()) = keys.observe(shift);
  assert_eq!(keys.route(Locked(First), Release, 0x42), Ok(Key::Consume));
  let Ok(()) = keys.wake();
  assert_eq!(keys.route(Locked(First), Press, RETURN), Ok(Key::Consume));
  let Ok(()) = keys.observe(BootReport::EMPTY);
  assert_eq!(keys.route(Locked(First), Release, 0xe1), Ok(Key::Consume));
  assert_eq!(
    keys.route(Locked(First), Press, RETURN),
    Ok(Key::Login(Credential::Submit))
  );
  Ok(())
}

#[test]
fn a_release_during_sleep_allows_the_first_fresh_key_after_wake() -> Result<(), InvalidReport> {
  let mut keys = Keyboard::default();
  let Ok(raw) = BootReport::read([0, 0, 0x16, 0, 0, 0, 0, 0]);
  let sleep = raw.ok_or(InvalidReport)?;
  let Ok(()) = keys.observe(sleep);
  let Ok(()) = keys.cover();
  let Ok(()) = keys.observe(BootReport::EMPTY);
  let Ok(()) = keys.wake();
  assert_eq!(
    keys.route(Locked(First), Press, 4),
    Ok(Key::Login(Credential::Edit))
  );
  Ok(())
}

#[test]
fn only_active_seats_intercept_session_shortcuts() {
  let mut keys = Keyboard::default();

  for (code, action) in [(0x42, Key::Lock), (0x45, Key::Logout)] {
    assert_eq!(keys.route(Active(First), Press, code), Ok(action));
    assert_eq!(keys.route(Active(First), Release, code), Ok(Key::Forward));
    assert_eq!(keys.route(Public, Press, code), Ok(Key::Forward));
    assert_eq!(
      keys.route(SignedOut, Press, code),
      Ok(Key::Login(Credential::Edit))
    );
  }

  assert_eq!(
    keys.route(SignedOut, Press, ESCAPE),
    Ok(Key::Login(Credential::Exit))
  );
  assert_eq!(
    keys.route(Locked(First), Press, ESCAPE),
    Ok(Key::Login(Credential::Clear))
  );
  assert_eq!(keys.route(SignedOut, Release, RETURN), Ok(Key::Consume));
  assert_eq!(keys.route(Active(First), Press, ESCAPE), Ok(Key::Forward));
}

#[derive(Debug, PartialEq, Eq)]
enum Call {
  Cover,
  Attempt(Failure),
  Prompt,
}

#[derive(Default)]
struct Session {
  calls: Vec<Call>,
  fail: Option<Failure>,
}

impl Session {
  fn attempt(&mut self, step: Failure) -> Result<(), Failure> {
    self.calls.push(Call::Attempt(step));
    (self.fail != Some(step)).then_some(()).ok_or(step)
  }
}

impl SessionCleanup for Session {
  fn cover(&mut self) -> Result<(), Never> {
    self.calls.push(Call::Cover);
    Ok(())
  }

  fn stop(&mut self, program: Program) -> Result<(), Failure> {
    self.attempt(Failure::Stop(program))
  }

  fn reset_clients(&mut self) -> Result<(), Failure> {
    self.attempt(Failure::Clients)
  }

  fn release_seat(&mut self) -> Result<(), Failure> {
    self.attempt(Failure::Seat)
  }

  fn scrub_browser(&mut self) -> Result<(), Failure> {
    self.attempt(Failure::Browser)
  }

  fn prompt(&mut self) -> Result<(), Never> {
    self.calls.push(Call::Prompt);
    Ok(())
  }
}

#[test]
fn a_cleanup_failure_never_publishes_the_next_login() {
  use Failure::{Browser, Clients, Seat, Stop};
  use Program::{Probe, Terminal, Worker};
  let steps = [
    Stop(Worker),
    Stop(Terminal),
    Stop(Probe),
    Clients,
    Seat,
    Browser,
  ];
  let mut expected = vec![Call::Cover];

  for step in steps {
    expected.push(Call::Attempt(step));
    let mut session = Session {
      fail: Some(step),
      ..Session::default()
    };
    assert_eq!(logout::logout().run(&mut session), Err(step));
    assert_eq!(session.calls, expected);
  }

  let mut session = Session::default();
  let effect = logout::logout();
  assert!(session.calls.is_empty());
  assert_eq!(effect.run(&mut session), Ok(()));
  expected.push(Call::Prompt);
  assert_eq!(session.calls, expected);
}
