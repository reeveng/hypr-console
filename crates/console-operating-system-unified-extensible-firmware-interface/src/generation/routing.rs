//! Poll hotplug before checking the seat. The first owner to consume an
//! input finishes this turn. Only unclaimed events may advance the worker
//! and reach the focused application. A worker fault also ends dispatch.

use console_core_state_machine::{Never, portable::Effect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
  Display,
  Seat,
  Playback,
  Panels,
  Worker,
}

pub(super) trait Desktop {
  type Input;
  type Action;

  fn intercept(
    &mut self,
    stage: Stage,
    turn: &Self::Input,
  ) -> Result<Option<Self::Action>, Never>;

  fn deliver(&mut self, turn: Self::Input) -> Result<Self::Action, Never>;
}

#[must_use = "run on the session that owns these input handlers"]
pub(super) fn dispatch<Provider: Desktop>(
  turn: Provider::Input,
) -> impl Effect<Provider::Action, Never, Provider> {
  use Stage::{Display, Panels, Playback, Seat, Worker};

  move |session: &mut Provider| {
    for stage in [Display, Seat, Playback, Panels, Worker] {
      let Ok(action) = session.intercept(stage, &turn);

      match action {
        Some(handled) => return Ok(handled),
        None => {}
      }
    }

    session.deliver(turn)
  }
}
