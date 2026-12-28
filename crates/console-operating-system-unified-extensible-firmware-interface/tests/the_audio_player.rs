#[path = "../src/generation/audio/playback.rs"]
mod playback;

use console_core_state_machine::{Never, portable::Effect};
use playback::{Level, Output, Playback, Request, Route, Status};

#[derive(Debug, PartialEq, Eq)]
enum Call {
  Start(Level),
  Stop,
  Extend,
  Show(Status),
}

#[derive(Default)]
struct Codec(Vec<Call>);

impl Output for Codec {
  fn stop(&mut self) -> Result<(), Never> {
    self.0.push(Call::Stop);
    Ok(())
  }

  fn start(&mut self, level: Level) -> Result<(), Never> {
    self.0.push(Call::Start(level));
    Ok(())
  }

  fn extend(&mut self) -> Result<(), Never> {
    self.0.push(Call::Extend);
    Ok(())
  }

  fn show(&mut self, status: Status) -> Result<(), Never> {
    self.0.push(Call::Show(status));
    Ok(())
  }
}

use Call::{Extend, Show, Start, Stop};
use Level::{Full, Muted, Quiet};
use Playback::{Closed, Paused, Playing};
use Request::{Close, Escape, Open, Other, Press, Tick};
use Route::{Consumed, Forward, Restore, Suspend};

fn observe(mut state: Playback, request: Request) -> Result<(Playback, Route, Vec<Call>), Never> {
  let mut codec = Codec::default();
  let effect = state.dispatch(request);
  let Ok(route) = effect.run(&mut codec);
  Ok((state, route, codec.0))
}

#[test]
fn the_window_captures_input_only_until_dismissed() {
  assert_eq!(
    observe(Closed, Open),
    Ok((Paused, Consumed, vec![Show(Status::Paused)]))
  );
  assert_eq!(
    observe(Paused, Open),
    Ok((Paused, Consumed, vec![Show(Status::Paused)]))
  );
  assert_eq!(observe(Paused, Escape), Ok((Closed, Restore, vec![])));
  assert_eq!(
    observe(Paused, Press(0x2c)),
    Ok((Playing(Full), Consumed, vec![Start(Full)]))
  );
  assert_eq!(observe(Paused, Press(0x16)), Ok((Paused, Suspend, vec![])));

  for request in [
    Press(0x2c),
    Press(0x16),
    Escape,
    Other,
    Press(0x10),
    Press(0x50),
    Press(0x4f),
  ] {
    assert_eq!(observe(Closed, request), Ok((Closed, Forward, vec![])));
  }

  for request in [Other, Press(0x10), Press(0x50), Press(0x4f), Press(0xff)] {
    assert_eq!(observe(Paused, request), Ok((Paused, Consumed, vec![])));
  }

  for state in [Closed, Paused] {
    assert_eq!(observe(state, Tick), Ok((state, Consumed, vec![])));
    assert_eq!(observe(state, Close), Ok((Closed, Consumed, vec![])));
  }
}

#[test]
fn even_a_silent_loop_needs_service_and_inhibits_idle_sleep() {
  for state in [Playing(Full), Playing(Quiet), Playing(Muted)] {
    assert_eq!(observe(state, Tick), Ok((state, Consumed, vec![Extend])));
    assert_eq!(
      observe(state, Press(0x16)),
      Ok((state, Consumed, vec![Show(Status::Deferred)]))
    );
    assert_eq!(observe(state, Escape), Ok((Closed, Restore, vec![Stop])));
    assert_eq!(observe(state, Close), Ok((Closed, Consumed, vec![Stop])));

    for request in [Other, Press(0xff)] {
      assert_eq!(observe(state, request), Ok((state, Consumed, vec![])));
    }

    for request in [Open, Press(0x2c)] {
      assert_eq!(
        observe(state, request),
        Ok((Paused, Consumed, vec![Stop, Show(Status::Paused)]))
      );
    }
  }
}

#[test]
fn unmuting_always_returns_to_full_volume() {
  for (from, unmuted) in [(Full, Muted), (Quiet, Muted), (Muted, Full)] {
    for (key, to) in [(0x10, unmuted), (0x50, Quiet), (0x4f, Full)] {
      assert_eq!(
        observe(Playing(from), Press(key)),
        Ok((Playing(to), Consumed, vec![Start(to)]))
      );
    }
  }
}
