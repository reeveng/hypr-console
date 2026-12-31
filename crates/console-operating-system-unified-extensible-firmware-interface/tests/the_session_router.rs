#[path = "../src/generation/routing.rs"]
mod routing;

use console_core_state_machine::{Never, portable::Effect};
use console_operating_system_consoleos::{
  events::KeyEdge,
  input::{BootReport, Turn, tablet::Contact},
};
use routing::{Desktop, Stage, dispatch};

#[derive(Default)]
struct Session {
  owner: Option<Stage>,
  visits: Vec<Stage>,
  received: Vec<Turn>,
}

impl Desktop for Session {
  type Action = Option<Stage>;

  fn intercept(&mut self, stage: Stage, _turn: &Turn) -> Result<Option<Self::Action>, Never> {
    self.visits.push(stage);
    Ok((self.owner == Some(stage)).then_some(Some(stage)))
  }

  fn deliver(&mut self, turn: Turn) -> Result<Self::Action, Never> {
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
    let effect = dispatch(Turn::Idle);
    assert!(session.visits.is_empty());
    assert_eq!(effect.run(&mut session), Ok(Some(owner)));
    assert_eq!(session.visits, expected);
    assert!(session.received.is_empty());
  }
}

#[test]
fn a_pending_worker_never_runs_ahead_of_keys_or_taps() -> Result<(), &'static str> {
  use Stage::{Display, Panels, Playback, Seat, Worker};
  let Ok(contact) = Contact::default().report([1, 0, 0, 0, 0, 0, 0, 0]);
  let tap = contact.ok_or("expected a tablet press")?;

  for event in [
    Turn::Tap(tap),
    Turn::Key {
      code: 0x16,
      edge: KeyEdge::Press,
      report: BootReport::EMPTY,
    },
  ] {
    let mut session = Session {
      owner: Some(Worker),
      ..Session::default()
    };
    assert_eq!(dispatch(event).run(&mut session), Ok(None));
    assert_eq!(session.visits, [Display, Seat, Playback, Panels]);
    assert_eq!(session.received.len(), 1);
    assert_eq!(dispatch(Turn::Idle).run(&mut session), Ok(Some(Worker)));
    assert_eq!(session.received.len(), 1);
  }

  Ok(())
}

#[test]
fn the_focused_application_receives_unclaimed_input_once() {
  let mut session = Session::default();
  let key = Turn::Key {
    code: 0x16,
    edge: KeyEdge::Release,
    report: BootReport::EMPTY,
  };
  assert_eq!(dispatch(key).run(&mut session), Ok(None));
  assert!(matches!(
    session.received.as_slice(),
    [Turn::Key {
      code: 0x16,
      edge: KeyEdge::Release,
      ..
    }]
  ));
}

#[test]
fn continuous_input_preserves_local_progress_and_revocation_resets_the_budget() {
  let mut progress = routing::Progress::default();
  for _ in 0..3 {
    assert_eq!(progress.after_frame(Some(())), Ok(None));
  }
  assert_eq!(progress.after_frame(None), Ok(None));
  for _ in 0..2 {
    for _ in 0..3 {
      assert_eq!(progress.after_frame(Some(())), Ok(None));
    }
    assert_eq!(progress.after_frame(Some(())), Ok(Some(())));
  }
}
