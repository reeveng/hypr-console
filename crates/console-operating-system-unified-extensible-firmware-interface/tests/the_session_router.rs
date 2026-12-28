#[path = "../src/generation/routing.rs"]
mod routing;

use console_core_state_machine::{Never, portable::Effect};
use routing::{Desktop, Stage, dispatch};

#[derive(Default)]
struct Session {
  owner: Option<Stage>,
  visits: Vec<(Stage, u16)>,
  received: Vec<u16>,
}

impl Desktop for Session {
  type Input = u16;
  type Action = Option<Stage>;

  fn intercept(&mut self, stage: Stage, turn: &u16) -> Result<Option<Self::Action>, Never> {
    self.visits.push((stage, *turn));
    Ok((self.owner == Some(stage)).then_some(Some(stage)))
  }

  fn deliver(&mut self, turn: u16) -> Result<Self::Action, Never> {
    self.received.push(turn);
    Ok(None)
  }
}

#[test]
fn the_first_owner_finishes_the_turn_before_any_later_service_runs() {
  use Stage::{Display, Panels, Playback, Seat, Worker};

  for (owner, expected) in [
    (Display, [Display].as_slice()),
    (Seat, &[Display, Seat]),
    (Playback, &[Display, Seat, Playback]),
    (Panels, &[Display, Seat, Playback, Panels]),
    (Worker, &[Display, Seat, Playback, Panels, Worker]),
  ] {
    let mut session = Session {
      owner: Some(owner),
      ..Session::default()
    };
    let effect = dispatch(0x16);
    assert!(session.visits.is_empty());
    assert_eq!(effect.run(&mut session), Ok(Some(owner)));
    assert!(
      session
        .visits
        .iter()
        .copied()
        .eq(expected.iter().map(|stage| (*stage, 0x16)))
    );
    assert!(session.received.is_empty());
  }
}

#[test]
fn the_focused_application_receives_unclaimed_input_once() {
  use Stage::{Display, Panels, Playback, Seat, Worker};
  let mut session = Session::default();
  assert_eq!(dispatch(0x16).run(&mut session), Ok(None));
  assert_eq!(
    session.visits,
    [Display, Seat, Playback, Panels, Worker].map(|stage| (stage, 0x16))
  );
  assert_eq!(session.received, [0x16]);
}
